//! A message with something in its header that zbus does not know must not cut the app off from
//! D-Bus (RUSTSEC-2026-0724). The specification asks for the unknown part to be ignored.
//!
//! The app's own code and the opener and single-instance plugins share one zbus, which
//! `vendor/zbus` corrects.
//!
//! The test itself plays the bus, on a socket of its own. A current `dbus-daemon` does not pass on
//! unknown fields, and `dbus-broker`, which does, is not on every computer.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

const BODY: (u32, u64) = (7, 0x0102_0304_0506_0708);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Order {
    Little,
    Big,
}

impl Order {
    fn u32(self, value: u32) -> [u8; 4] {
        match self {
            Order::Little => value.to_le_bytes(),
            Order::Big => value.to_be_bytes(),
        }
    }

    fn u64(self, value: u64) -> [u8; 8] {
        match self {
            Order::Little => value.to_le_bytes(),
            Order::Big => value.to_be_bytes(),
        }
    }
}

/// What is unusual about the header of one answer.
#[derive(Clone, Debug)]
struct Unusual {
    /// Only read by a failing test, through `Debug`.
    #[allow(dead_code)]
    what: &'static str,
    order: Order,
    flags: u8,
    /// Sent before the known fields and once more after them.
    fields: Vec<Vec<u8>>,
}

/// A header field: its code, the signature of its value, then the bytes of the value, with the
/// padding that comes before it.
fn field(code: u8, signature: &str, value: &[u8]) -> Vec<u8> {
    let mut field = vec![code, signature.len() as u8];
    field.extend(signature.as_bytes());
    field.push(0);
    field.extend(value);
    field
}

/// Fields of codes that no version of the specification has, one for each way in which a value can
/// be laid out.
fn unknown_fields(order: Order) -> Vec<(&'static str, Vec<u8>)> {
    let u32 = |value| order.u32(value);
    vec![
        ("a byte", field(10, "y", &[7])),
        ("the highest code", field(255, "u", &u32(7))),
        ("a string", field(10, "s", &[&u32(2)[..], b"hi\0"].concat())),
        ("a signature", field(10, "g", b"\x02ay\0")),
        (
            "an array with padding before its first element",
            field(
                10,
                "at",
                &[&[0; 3][..], &u32(8), &[0; 4], &order.u64(9)].concat(),
            ),
        ),
        (
            "an empty dictionary",
            field(10, "a{sv}", &[&u32(0)[..], &[0; 4]].concat()),
        ),
        (
            "a structure",
            field(10, "(yu)", &[&[0, 7, 0, 0, 0][..], &u32(9)].concat()),
        ),
        // Decoding this one would fail for a reason of its own.
        (
            "a handle without its file descriptor",
            field(10, "h", &u32(7)),
        ),
        (
            "variants in each other",
            field(
                10,
                "v",
                &[&b"\x01v\0".repeat(58)[..], b"\x01y\0\x07"].concat(),
            ),
        ),
    ]
}

fn unusual_headers() -> Vec<Unusual> {
    let mut all = Vec::new();
    for order in [Order::Little, Order::Big] {
        let mut add = |what, flags, fields| {
            all.push(Unusual {
                what,
                order,
                flags,
                fields,
            })
        };
        add("nothing", 0, vec![]);
        add("every flag that has no meaning yet", 0xf8, vec![]);
        for (what, field) in unknown_fields(order) {
            add(what, 0, vec![field]);
        }
        let fields = unknown_fields(order).into_iter().map(|(_, field)| field);
        add("all of it", 0xf8, fields.collect());
    }
    all
}

/// An answer to the call `serial`, with `body` of the type `signature`.
fn answer(serial: u32, unusual: &Unusual, signature: &str, body: &[u8]) -> Vec<u8> {
    let order = unusual.order;
    let known = [
        field(5, "u", &order.u32(serial)),
        field(
            8,
            "g",
            &[&[signature.len() as u8], signature.as_bytes(), &[0]].concat(),
        ),
    ];
    let mut fields = Vec::new();
    for field in unusual.fields.iter().chain(&known).chain(&unusual.fields) {
        fields.resize(fields.len().next_multiple_of(8), 0);
        fields.extend(field);
    }

    let letter = if order == Order::Little { b'l' } else { b'B' };
    let mut message = vec![letter, 2, unusual.flags, 1];
    message.extend(order.u32(body.len() as u32));
    message.extend(order.u32(1));
    message.extend(order.u32(fields.len() as u32));
    message.extend(fields);
    message.resize(message.len().next_multiple_of(8), 0);
    message.extend(body);
    message
}

/// Plays the bus for one connection: the handshake, the call of `Hello` that every connection
/// starts with, then one answer for each of `headers`.
fn play_bus(stream: UnixStream, headers: Vec<Unusual>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut stream = BufReader::new(stream);
    stream.read_exact(&mut [0])?;
    loop {
        let mut line = String::new();
        stream.read_line(&mut line)?;
        let answer = match line.trim_end() {
            "BEGIN" => break,
            "NEGOTIATE_UNIX_FD" => "AGREE_UNIX_FD",
            line if line.starts_with("AUTH EXTERNAL") => "OK 0123456789abcdef0123456789abcdef",
            "" => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            _ => "ERROR",
        };
        write!(stream.get_mut(), "{answer}\r\n")?;
    }

    let usual = Unusual {
        what: "nothing",
        order: Order::Little,
        flags: 0,
        fields: vec![],
    };
    let serial = next_call(&mut stream)?;
    let hello = answer(serial, &usual, "s", b"\x04\0\0\0:1.1\0");
    stream.get_mut().write_all(&hello)?;
    for unusual in headers {
        let serial = next_call(&mut stream)?;
        let order = unusual.order;
        let body = [&order.u32(BODY.0)[..], &[0; 4], &order.u64(BODY.1)].concat();
        let answer = answer(serial, &unusual, "ut", &body);
        stream.get_mut().write_all(&answer)?;
    }
    Ok(())
}

/// Reads one message and gives its serial.
fn next_call(stream: &mut impl Read) -> std::io::Result<u32> {
    let mut start = [0; 16];
    stream.read_exact(&mut start)?;
    let number = |at: usize| u32::from_ne_bytes(start[at..at + 4].try_into().unwrap());
    let rest = number(12).next_multiple_of(8) + number(4);
    std::io::copy(&mut stream.take(rest.into()), &mut std::io::sink())?;
    Ok(number(8))
}

/// The address of a new bus that answers the calls of one connection.
fn bus(headers: Vec<Unusual>) -> String {
    let socket = std::env::temp_dir().join(format!("lm-bus-{}", uuid::Uuid::new_v4().simple()));
    let listener = UnixListener::bind(&socket).unwrap();
    let address = format!("unix:path={}", socket.display());
    std::thread::spawn(move || {
        let stream = listener.accept().unwrap().0;
        let _ = std::fs::remove_file(&socket);
        // An error here is the connection's end, which the calls report better.
        let _ = play_bus(stream, headers);
    });
    address
}

#[tokio::test]
async fn an_unusual_header_does_not_end_the_connection() {
    let address = bus(unusual_headers());
    let connection = zbus::connection::Builder::address(address.as_str())
        .unwrap()
        .build()
        .await
        .unwrap();
    for unusual in unusual_headers() {
        let answer = connection
            .call_method(None::<&str>, "/", None::<&str>, "Anything", &())
            .await
            .unwrap_or_else(|error| panic!("{unusual:?}: {error}"));
        let body: (u32, u64) = answer.body().deserialize().unwrap();
        assert_eq!(body, BODY, "{unusual:?}");
    }
}
