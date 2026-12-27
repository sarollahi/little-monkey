//! What every HTTP listener of the app owes to the connections it has, before
//! any of them has said who it is.
//!
//! Everything behind a listener is decided per request: tokens, signatures,
//! body limits, active-request quotas. A peer that never finishes a request
//! never gets that far, and still holds a socket and a task. So a listener needs
//! three things that no route can give it: an end to waiting, a bound on how many
//! connections wait at once, and an accept loop that outlives a failed accept.
//!
//! `scripts/attack-release.mjs` holds connections open against the built program
//! and asks as a rightful user at the same time.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::body::{Body, Bytes};
use hyper::server::conn::http1;
use hyper::{header, HeaderMap};
use hyper_util::rt::TokioTimer;
use tokio::net::{TcpListener, TcpStream};

/// How long a peer may take to agree on encryption.
pub const TLS_HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

/// How long a peer may take to send the head of a request. An idle connection
/// that is kept for the next request ends after the same time.
pub const REQUEST_HEAD_LIMIT: Duration = Duration::from_secs(15);

/// How long a peer may take to send the body of a request whose sender is only
/// known once the body is there. One mebibyte arrives in that time on a line of
/// 300 kbit/s.
pub const REQUEST_BODY_LIMIT: Duration = Duration::from_secs(30);

/// A failed accept is almost always "too many open files". Trying again at once
/// would burn a core until one is closed.
const PAUSE_AFTER_FAILED_ACCEPT: Duration = Duration::from_millis(200);

/// The builder for every connection: like hyper's own, with an end to waiting for
/// the head of a request. hyper has a limit by default, but without a timer it
/// does nothing.
pub fn http1_builder() -> http1::Builder {
    builder_with(REQUEST_HEAD_LIMIT)
}

fn builder_with(head_limit: Duration) -> http1::Builder {
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(head_limit);
    builder
}

/// The next connection. It has no error to return on purpose: a listener that
/// ends because one accept failed stays gone until somebody restarts the program,
/// and a stranger can make an accept fail.
///
/// Dropping the future loses no connection, so it may stand in a `select!`.
pub async fn accept(listener: &TcpListener) -> (TcpStream, SocketAddr) {
    loop {
        match listener.accept().await {
            Ok(connection) => return connection,
            Err(_) => tokio::time::sleep(PAUSE_AFTER_FAILED_ACCEPT).await,
        }
    }
}

/// Why a body did not arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyRefusal {
    TooLarge,
    TooSlow,
    Broken,
}

impl BodyRefusal {
    pub fn status(self) -> hyper::StatusCode {
        match self {
            Self::TooLarge => hyper::StatusCode::PAYLOAD_TOO_LARGE,
            Self::TooSlow => hyper::StatusCode::REQUEST_TIMEOUT,
            Self::Broken => hyper::StatusCode::BAD_REQUEST,
        }
    }
}

/// Reads a body of at most `limit` bytes within [`REQUEST_BODY_LIMIT`].
pub async fn read_body<B>(body: B, limit: usize) -> Result<Bytes, BodyRefusal>
where
    B: Body,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    read_body_within(REQUEST_BODY_LIMIT, body, limit).await
}

async fn read_body_within<B>(time: Duration, body: B, limit: usize) -> Result<Bytes, BodyRefusal>
where
    B: Body,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    match tokio::time::timeout(time, Limited::new(body, limit).collect()).await {
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(error)) if error.is::<LengthLimitError>() => Err(BodyRefusal::TooLarge),
        Ok(Err(_)) => Err(BodyRefusal::Broken),
        Err(_) => Err(BodyRefusal::TooSlow),
    }
}

/// How many connections a listener has at once, in all and from one address.
///
/// The bound for one address keeps a single stranger from taking every place. It
/// does not count this computer: a tunnel or a reverse proxy that runs here
/// brings everybody in under the same address.
#[derive(Clone)]
pub struct ConnectionLimit {
    in_all: usize,
    from_one_address: usize,
    open: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

/// One place in a [`ConnectionLimit`], free again when it is dropped.
pub struct ConnectionPlace {
    address: IpAddr,
    open: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl ConnectionLimit {
    pub fn new(in_all: usize, from_one_address: usize) -> Self {
        Self {
            in_all,
            from_one_address,
            open: Arc::default(),
        }
    }

    /// `None` when there is no place; the caller then drops the connection, which
    /// tells the peer sooner than letting it wait.
    pub fn try_admit(&self, peer: IpAddr) -> Option<ConnectionPlace> {
        let address = network_of(peer);
        let mut open = self.open.lock().unwrap_or_else(|error| error.into_inner());
        if open.values().sum::<usize>() >= self.in_all {
            return None;
        }
        let from_here = open.get(&address).copied().unwrap_or(0);
        if !address.is_loopback() && from_here >= self.from_one_address {
            return None;
        }
        open.insert(address, from_here + 1);
        Some(ConnectionPlace {
            address,
            open: self.open.clone(),
        })
    }
}

impl Drop for ConnectionPlace {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(count) = open.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.address);
            }
        }
    }
}

/// One IPv6 subscriber has at least 2^64 addresses, so those count as one.
fn network_of(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) if !v6.is_loopback() => {
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        other => other,
    }
}

/// The names under which containers reach the computer they run on. `.internal`
/// is reserved, so nobody can own them on the internet.
const CONTAINER_HOST_NAMES: [&str; 3] = [
    "host.docker.internal",
    "gateway.docker.internal",
    "host.containers.internal",
];

/// Is this request addressed to this computer, and not to a name that somebody
/// else could own?
///
/// The owner of a website can make its name lead to 127.0.0.1 after the page has
/// loaded. For the browser that is still the same site: it sends no `Origin` with
/// a GET and lets the page read the answer. The one thing the page cannot change
/// is the name in `Host`. An address in place of a name belongs to nobody, and a
/// request without `Host` does not come from a browser.
pub fn is_addressed_to_this_computer(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::HOST)
        .iter()
        .all(|host| host.to_str().is_ok_and(is_name_of_this_computer))
}

fn is_name_of_this_computer(host: &str) -> bool {
    let Ok(authority) = host.parse::<hyper::http::uri::Authority>() else {
        return false;
    };
    let name = authority.host().to_ascii_lowercase();
    if name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return true;
    }
    let name = name.strip_suffix('.').unwrap_or(&name);
    name == "localhost" || name.ends_with(".localhost") || CONTAINER_HOST_NAMES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    use http_body_util::Full;
    use hyper::service::service_fn;
    use hyper::{Request, Response};
    use hyper_util::rt::TokioIo;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn addressed(host: &str) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        is_addressed_to_this_computer(&headers)
    }

    #[test]
    fn a_name_that_somebody_else_could_own_is_not_this_computer() {
        for own in [
            "localhost",
            "LOCALHOST:1234",
            "localhost.:1234",
            "app.localhost:1234",
            "127.0.0.1:1234",
            "[::1]:1234",
            "192.168.1.20:1234",
            "host.docker.internal:1234",
        ] {
            assert!(addressed(own), "{own}");
        }
        for foreign in [
            "attacker.example",
            "attacker.example:1234",
            "localhost.attacker.example",
            "127.0.0.1.attacker.example:1234",
            "notlocalhost",
            "docker.internal.attacker.example",
            "",
            "localhost@attacker.example",
        ] {
            assert!(!addressed(foreign), "{foreign}");
        }
        assert!(is_addressed_to_this_computer(&HeaderMap::new()));

        let mut two = HeaderMap::new();
        two.append(header::HOST, "localhost".parse().unwrap());
        two.append(header::HOST, "attacker.example".parse().unwrap());
        assert!(!is_addressed_to_this_computer(&two));
    }

    #[test]
    fn one_address_cannot_take_every_place() {
        let limit = ConnectionLimit::new(4, 2);
        let stranger: IpAddr = "203.0.113.5".parse().unwrap();
        let mut held: Vec<_> = (0..2).map(|_| limit.try_admit(stranger).unwrap()).collect();
        assert!(limit.try_admit(stranger).is_none());
        // The same stranger as an IPv4 address written as IPv6.
        assert!(limit
            .try_admit("::ffff:203.0.113.5".parse().unwrap())
            .is_none());

        let friend: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        held.push(limit.try_admit(friend).unwrap());
        held.push(
            limit
                .try_admit("2001:db8:1:2:ffff::9".parse().unwrap())
                .unwrap(),
        );
        assert!(
            limit.try_admit("198.51.100.1".parse().unwrap()).is_none(),
            "all places are taken"
        );

        held.remove(0);
        assert!(limit.try_admit(stranger).is_some(), "a place is free again");
    }

    #[test]
    fn this_computer_is_only_bound_by_the_whole() {
        let limit = ConnectionLimit::new(3, 1);
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        let held: Vec<_> = (0..3).map(|_| limit.try_admit(here).unwrap()).collect();
        assert!(limit.try_admit(here).is_none());
        drop(held);
        assert!(limit.open.lock().unwrap().is_empty());
    }

    /// Short, so that the tests wait for them, and long enough for a busy runner.
    const HEAD: Duration = Duration::from_millis(600);
    const BODY: Duration = Duration::from_millis(1_500);

    async fn answer_after_body(request: Request<hyper::body::Incoming>) -> Response<Full<Bytes>> {
        let status = match read_body_within(BODY, request.into_body(), 16).await {
            Ok(_) => hyper::StatusCode::OK,
            Err(refusal) => refusal.status(),
        };
        Response::builder()
            .status(status)
            .body(Full::new(Bytes::new()))
            .unwrap()
    }

    /// Sends `bytes`, then nothing more, and returns what the server says until it
    /// ends the connection. A server that never does fails the test.
    async fn say_and_wait(bytes: &'static [u8]) -> String {
        let (mut client, server) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let _ = builder_with(HEAD)
                .keep_alive(true)
                .serve_connection(
                    TokioIo::new(server),
                    service_fn(|request| async move {
                        Ok::<_, Infallible>(answer_after_body(request).await)
                    }),
                )
                .await;
        });
        client.write_all(bytes).await.unwrap();
        let mut said = String::new();
        tokio::time::timeout(Duration::from_secs(20), client.read_to_string(&mut said))
            .await
            .expect("the server ends the connection")
            .unwrap();
        said
    }

    #[tokio::test]
    async fn a_peer_that_never_finishes_a_request_is_let_go() {
        for unfinished in [&b""[..], b"GET / HTTP/1.1\r\nX-Slow: "] {
            let said = say_and_wait(unfinished).await;
            assert!(!said.starts_with("HTTP/1.1 2"), "{said}");
        }
    }

    #[tokio::test]
    async fn a_body_that_never_ends_or_is_too_large_is_refused() {
        let said =
            say_and_wait(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 9\r\n\r\nabc").await;
        assert!(said.starts_with("HTTP/1.1 408"), "{said}");

        let said = say_and_wait(
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 17\r\n\r\n01234567890123456",
        )
        .await;
        assert!(said.starts_with("HTTP/1.1 413"), "{said}");
    }

    #[tokio::test]
    async fn a_finished_request_is_answered_and_the_idle_connection_ends() {
        let said = say_and_wait(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(said.starts_with("HTTP/1.1 200"), "{said}");
    }

    /// The limits do nothing if the builder that the servers use has none.
    #[tokio::test]
    async fn the_servers_builder_has_the_limit_and_its_timer() {
        let (_client, server) = tokio::io::duplex(64);
        let service =
            service_fn(
                |request| async move { Ok::<_, Infallible>(answer_after_body(request).await) },
            );
        // hyper panics here when there is a limit without a timer.
        let connection = http1_builder().serve_connection(TokioIo::new(server), service);
        assert!(tokio::time::timeout(Duration::from_millis(50), connection)
            .await
            .is_err());
    }
}
