//! The agent looks at a page in the browser panel and uses it.
//!
//! The panel belongs to the desktop app, and a chat turn runs in the resident
//! runner, a different process. They meet in a private directory below the
//! profile's data directory: the runner writes a request, the app carries it out
//! in the panel the user sees, and writes the answer; see
//! [`crate::helper_requests`]. Without the app the tool is not offered.
//!
//! Pages that this computer serves, such as a dev server, are always reachable.
//! The panel keeps the user's own logins on other sites, and an agent that reads
//! untrusted text all day must not act with those by itself. So the app asks the
//! user about each other site, in the panel, and remembers a yes for the one chat
//! until it closes. Files and addresses of the local network are never reachable.
//! The app checks the address the tab really shows before each step, because a
//! page can lead elsewhere.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Runtime, Url, Webview};

use crate::helper_requests;

const DIRECTORY: &str = "browser-panel";
/// Asks the window to show a page in the panel.
const SHOW_EVENT: &str = "browser-pane://show";
/// Asks the user, in the panel, whether a chat may use a site.
const ASK_EVENT: &str = "browser-pane://ask";
/// Takes such a question away again.
const ASKED_EVENT: &str = "browser-pane://asked";

const LOAD_TIMEOUT: Duration = Duration::from_secs(15);
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a page gets to react to a click before it is read again.
const SETTLE: Duration = Duration::from_millis(600);
/// How long a page that was just loaded may take to go wrong.
const LATE_PROBLEMS: Duration = Duration::from_millis(1_500);
/// How long the user has to answer for a site.
const SITE_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a page may stay after a click that leads to another one.
const LEAVE_TIMEOUT: Duration = Duration::from_secs(6);
/// Longer than everything the app may wait for together, without the user.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);

/// What a chat asks the app for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    chat: String,
    /// The address of the page that the chat saw last.
    seen: Option<String>,
    action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Open {
        url: String,
    },
    Read,
    /// [`Action::Read`], with a picture of what is in view.
    Look,
    /// Loads a page of this computer anew: the one that the panel shows of this
    /// site, or else `url`. No model asks for this: see `page_check` in the runner.
    Check {
        url: String,
        picture: bool,
    },
    Click {
        element: u32,
    },
    Type {
        element: u32,
        text: String,
        #[serde(default)]
        submit: bool,
    },
}

// ------------------------------------------------------------- the addresses

/// Whether `address` is a page of this computer.
pub fn is_local_page(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| is_local(&url))
}

fn is_local(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

const NOT_REACHABLE: &str = "Only websites and pages that this computer serves can be used. Files and addresses of the local network cannot.";

/// The site of `address`, as the user is asked about it, if it is one on the
/// internet. `www.` is the same site to everybody, any other subdomain may be
/// somebody else's.
pub fn outside_site(address: &str) -> Result<String, String> {
    let url = Url::parse(address).map_err(|_| NOT_REACHABLE.to_string())?;
    site_of(&url)
}

fn site_of(url: &Url) -> Result<String, String> {
    let refused = || NOT_REACHABLE.to_string();
    if !matches!(url.scheme(), "http" | "https") || is_on_the_local_network(url) {
        return Err(refused());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("An address with a name or a password in it cannot be opened".to_string());
    }
    let host = url.host_str().ok_or_else(refused)?.trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    Ok(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

/// Whether the address by itself says that it is no place on the internet. A name
/// can still turn out to be one: see [`require_public`].
fn is_on_the_local_network(url: &Url) -> bool {
    /// Names for networks at home and at work, which no public server has.
    const LOCAL_ENDINGS: [&str; 9] = [
        "local",
        "localhost",
        "localdomain",
        "lan",
        "home",
        "internal",
        "intranet",
        "corp",
        "home.arpa",
    ];
    match url.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.')
                || LOCAL_ENDINGS.iter().any(|ending| {
                    name.strip_suffix(ending)
                        .is_some_and(|rest| rest.ends_with('.'))
                })
        }
        Some(url::Host::Ipv4(ip)) => is_no_public_address(ip.into()),
        Some(url::Host::Ipv6(ip)) => is_no_public_address(ip.into()),
        None => true,
    }
}

fn is_no_public_address(ip: IpAddr) -> bool {
    crate::egress::non_public_download_ip_rule(ip).is_some()
}

/// Looks the name up, because anybody can have a public name point into the
/// user's own network. Blocks, so not for the main thread.
fn require_public(url: &Url) -> Result<(), String> {
    let host = url.host_str().ok_or(NOT_REACHABLE)?;
    let port = url.port_or_known_default().unwrap_or(443);
    let mut found = (host.trim_matches(['[', ']']), port)
        .to_socket_addrs()
        .map_err(|_| format!("{host} could not be found"))?
        .peekable();
    if found.peek().is_none() {
        return Err(format!("{host} could not be found"));
    }
    if found.any(|address| is_no_public_address(address.ip())) {
        return Err(NOT_REACHABLE.to_string());
    }
    Ok(())
}

/// How long a server that has only just been started may take to listen.
const STARTS_WITHIN: Duration = Duration::from_secs(2);

/// Fails when nothing listens at `address`, a page of this computer. The panel
/// would show the system's own page about that, which reads like any other page.
/// Blocks, so not for the main thread.
pub fn require_server(address: &str) -> Result<(), String> {
    let url = Url::parse(address).map_err(|error| error.to_string())?;
    let host = url.host_str().unwrap_or_default();
    let port = url.port_or_known_default().unwrap_or(80);
    // Not every system knows the names below `localhost`, which browsers do.
    let name = if host.ends_with("localhost") {
        "localhost"
    } else {
        host.trim_matches(['[', ']'])
    };
    let deadline = Instant::now() + STARTS_WITHIN;
    loop {
        let mut places = (name, port).to_socket_addrs().into_iter().flatten();
        if places.any(|place| TcpStream::connect_timeout(&place, Duration::from_secs(1)).is_ok()) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Nothing answers at {host}:{port}: no server runs there. Do not try other addresses. Ask the user for the right one, or start the project's own server first."
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

// --------------------------------------------------------------- the user's yes

/// What the user allowed, and what they are being asked. In memory only, so the
/// next start of the app asks again.
#[derive(Default)]
struct Sites {
    /// The sites of each chat.
    allowed: HashMap<String, HashSet<String>>,
    asked: HashMap<String, mpsc::Sender<bool>>,
}

static SITES: Mutex<Option<Sites>> = Mutex::new(None);

fn with_sites<T>(work: impl FnOnce(&mut Sites) -> T) -> T {
    let mut sites = SITES.lock().unwrap_or_else(PoisonError::into_inner);
    work(sites.get_or_insert_with(Sites::default))
}

fn is_allowed(chat: &str, site: &str) -> bool {
    with_sites(|sites| {
        sites
            .allowed
            .get(chat)
            .is_some_and(|allowed| allowed.contains(site))
    })
}

#[derive(Clone, Serialize)]
struct SiteQuestion<'a> {
    id: &'a str,
    chat: &'a str,
    site: &'a str,
    url: &'a str,
}

/// Returns once the user has allowed the site for this chat, and fails when they
/// do not.
fn ask_for_site<R: Runtime>(
    app: &tauri::AppHandle<R>,
    chat: &str,
    site: &str,
    url: &str,
) -> Result<(), String> {
    if is_allowed(chat, site) {
        return Ok(());
    }
    let (sender, answer) = mpsc::channel();
    let id = uuid::Uuid::new_v4().to_string();
    with_sites(|sites| sites.asked.insert(id.clone(), sender));
    let question = SiteQuestion {
        id: &id,
        chat,
        site,
        url,
    };
    let answered = app
        .emit(ASK_EVENT, question)
        .map_err(|error| error.to_string())
        .and_then(|()| {
            answer.recv_timeout(SITE_TIMEOUT).map_err(|_| {
                format!(
                    "The user has not answered yet whether you may use {site} in the browser panel"
                )
            })
        });
    with_sites(|sites| sites.asked.remove(&id));
    let _ = app.emit(ASKED_EVENT, &id);
    if answered? {
        with_sites(|sites| {
            sites
                .allowed
                .entry(chat.to_string())
                .or_default()
                .insert(site.to_string())
        });
        Ok(())
    } else {
        Err(format!(
            "The user does not allow {site} in the browser panel. Do without it, and do not ask again."
        ))
    }
}

/// The user's answer to a question of [`ask_for_site`].
#[tauri::command]
pub async fn browser_pane_answer_site(id: String, allow: bool) -> Result<(), String> {
    // Nobody waits for it any more after the time is over.
    if let Some(asked) = with_sites(|sites| sites.asked.remove(&id)) {
        let _ = asked.send(allow);
    }
    Ok(())
}

// ---------------------------------------------------------------- the runner

/// Whether the desktop app is there to answer.
pub fn is_available(data_dir: &Path) -> bool {
    helper_requests::helper_since(&data_dir.join(DIRECTORY)).is_some()
}

/// Has the app carry out `action` for `chat`, which saw the page `seen` last, and
/// returns the page as it is afterwards. Blocks until then, which can take as long
/// as the user needs to answer for a site.
pub fn request(
    data_dir: &Path,
    chat: &str,
    seen: Option<&str>,
    action: &Action,
) -> Result<serde_json::Value, String> {
    let mut timeout = ANSWER_TIMEOUT;
    require_local_check(action)?;
    if let Action::Open { url } = action {
        if !is_local_page(url) {
            outside_site(url)?;
            require_in_allowlist(url)?;
            timeout += SITE_TIMEOUT;
        }
    }
    if !is_available(data_dir) {
        return Err("The Little Monkey window is closed, so there is no browser panel".to_string());
    }
    let page = helper_requests::request(
        &data_dir.join(DIRECTORY),
        &Request {
            chat: chat.to_string(),
            seen: seen.map(str::to_string),
            action: action.clone(),
        },
        timeout,
        "The browser panel",
    )?;
    if let Some(address) = page["url"].as_str().filter(|url| !is_local_page(url)) {
        require_in_allowlist(address)?;
    }
    Ok(page)
}

/// Nobody is asked about a check, so it is for the user's own pages alone.
fn require_local_check(action: &Action) -> Result<(), String> {
    match action {
        Action::Check { url, .. } if !is_local_page(url) => Err(NOT_REACHABLE.to_string()),
        _ => Ok(()),
    }
}

/// The sites this run may reach at all, if its user set any.
fn require_in_allowlist(address: &str) -> Result<(), String> {
    let url = Url::parse(address).map_err(|error| error.to_string())?;
    crate::egress::check_run_allowlist(&url).map_err(|denial| denial.to_string())
}

// ------------------------------------------------------------------- the app

/// Held during a step: there is one panel, and two steps at once would mix up
/// the numbers of its elements.
static STEP: Mutex<()> = Mutex::new(());
static STEPPING: AtomicBool = AtomicBool::new(false);
/// Whether something in the panel went to another address since the last step.
static LED_AWAY: AtomicBool = AtomicBool::new(false);

struct Step(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Step {
    fn begin() -> Self {
        let step = Step(STEP.lock().unwrap_or_else(PoisonError::into_inner));
        STEPPING.store(true, Ordering::Release);
        step
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        STEPPING.store(false, Ordering::Release);
    }
}

/// Hears of every address the panel goes to. Returns whether it must not, because
/// it is the agent that is led there, by a page it opened or a link it clicked.
/// The user may go where they want.
pub(crate) fn refuses(url: &Url) -> bool {
    LED_AWAY.store(true, Ordering::Release);
    STEPPING.load(Ordering::Acquire)
        && matches!(url.scheme(), "http" | "https")
        && !is_local(url)
        && is_on_the_local_network(url)
}

/// Answers requests for as long as the app runs.
pub(crate) fn serve<R: Runtime>(app: tauri::AppHandle<R>) {
    std::thread::spawn(move || {
        let Some(data_dir) = crate::app_paths::data_dir() else {
            return;
        };
        let directory = data_dir.join(DIRECTORY);
        if let Err(error) = helper_requests::open(&directory) {
            eprintln!("agent browser: the panel is not available to chats: {error}");
            return;
        }
        loop {
            // Each by itself, so that a question the user has not answered yet
            // does not hold up the other chats.
            for (id, request) in helper_requests::take::<Request>(&directory) {
                let (app, directory) = (app.clone(), directory.clone());
                std::thread::spawn(move || {
                    let answer = carry_out(&app, &request);
                    let _ = helper_requests::answer(&directory, &id, &answer);
                });
            }
            std::thread::sleep(helper_requests::POLL_INTERVAL);
        }
    });
}

fn carry_out<R: Runtime>(
    app: &tauri::AppHandle<R>,
    request: &Request,
) -> Result<serde_json::Value, String> {
    let Request { chat, seen, action } = request;
    require_local_check(action)?;
    if let Action::Open { url } = action {
        if !is_local_page(url) {
            let site = outside_site(url)?;
            require_public(&Url::parse(url).map_err(|error| error.to_string())?)?;
            ask_for_site(app, chat, &site, url)?;
        }
    }
    let _step = Step::begin();
    match action {
        Action::Open { url } => open(app, url)?,
        Action::Read => {}
        Action::Look => bring_into_view(app, chat)?,
        Action::Check { url, .. } => load_anew(app, url)?,
        Action::Click { element } => {
            let webview = as_seen(ready(app, chat)?, seen.as_deref())?;
            step(&webview, &format!("({CLICK})({element})"))?;
        }
        Action::Type {
            element,
            text,
            submit,
        } => {
            let webview = as_seen(ready(app, chat)?, seen.as_deref())?;
            let outside = webview.url().map_or(true, |url| !is_local(&url));
            let text = serde_json::to_string(text).map_err(|error| error.to_string())?;
            step(
                &webview,
                &format!("({TYPE})({element},{text},{submit},{outside})"),
            )?;
        }
    }
    let mut webview = loaded(app, chat)?;
    if matches!(action, Action::Check { .. }) {
        // Much of what goes wrong does so once the page is there.
        std::thread::sleep(LATE_PROBLEMS);
        webview = loaded(app, chat)?;
    }
    let mut page = own_account(read(&webview)?)?;
    if matches!(action, Action::Look | Action::Check { picture: true, .. }) {
        match crate::page_picture::take(&webview) {
            Ok(png) => {
                let png = base64::engine::general_purpose::STANDARD.encode(png);
                page.insert("picture".to_string(), png.into());
            }
            Err(reason) => {
                page.insert("no_picture".to_string(), reason.into());
            }
        }
    }
    // What was read is only handed over if it was of a page this chat may see.
    // The address decides what the user is asked next, so it comes from the panel.
    let address = self::page(app, chat)?
        .url()
        .map_err(|error| error.to_string())?;
    page.insert("url".to_string(), address.as_str().into());
    Ok(page.into())
}

/// What a page says about itself. It can have replaced the functions that
/// [`READ`] uses, so it may only speak for what is its own.
fn own_account(
    page: serde_json::Value,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let serde_json::Value::Object(mut page) = page else {
        return Err("The page's answer could not be read".to_string());
    };
    for ours in ["url", "picture", "no_picture"] {
        page.remove(ours);
    }
    Ok(page)
}

fn open<R: Runtime>(app: &tauri::AppHandle<R>, address: &str) -> Result<(), String> {
    match show(app, address)? {
        Shown::OnItsWay => Ok(()),
        Shown::WasThere(webview, url) => {
            let wanted = Url::parse(address).map_err(|error| error.to_string())?;
            if url == wanted {
                Ok(())
            } else {
                go(&webview, &url, wanted)
            }
        }
    }
}

/// See [`Action::Check`].
fn load_anew<R: Runtime>(app: &tauri::AppHandle<R>, address: &str) -> Result<(), String> {
    match show(app, address)? {
        Shown::OnItsWay => Ok(()),
        Shown::WasThere(webview, url) => {
            mark(&webview);
            webview.reload().map_err(|error| error.to_string())?;
            if has_left(&webview, LOAD_TIMEOUT) {
                Ok(())
            } else {
                Err(format!("{url} did not load again"))
            }
        }
    }
}

enum Shown<R: Runtime> {
    /// In a new tab.
    OnItsWay,
    /// A tab with a page of this site, wherever in the site that is.
    WasThere(Webview<R>, Url),
}

fn show<R: Runtime>(app: &tauri::AppHandle<R>, address: &str) -> Result<Shown<R>, String> {
    let wanted = Url::parse(address).map_err(|error| error.to_string())?;
    let before: HashSet<String> = crate::browser_pane::tabs(app).into_iter().collect();
    app.emit(SHOW_EVENT, address)
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + LOAD_TIMEOUT;
    loop {
        let shown = crate::browser_pane::active_webview(app)
            .and_then(|webview| webview.url().ok().map(|url| (webview, url)));
        if let Some((webview, url)) = shown {
            let is_new = !before.contains(webview.label());
            // A new tab is on its way there by itself, perhaps through a redirect.
            if is_new && matches!(url.scheme(), "http" | "https") {
                return Ok(Shown::OnItsWay);
            }
            if !is_new && url.origin() == wanted.origin() {
                return Ok(Shown::WasThere(webview, url));
            }
        }
        if Instant::now() >= deadline {
            return Err("The browser panel did not show the page".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Takes a tab from one page to another, and returns once the first is gone.
fn go<R: Runtime>(webview: &Webview<R>, from: &Url, to: Url) -> Result<(), String> {
    let mut same = from.clone();
    same.set_fragment(to.fragment());
    let stays = same == to;
    mark(webview);
    webview
        .navigate(to.clone())
        .map_err(|error| error.to_string())?;
    if stays {
        std::thread::sleep(SETTLE);
        Ok(())
    } else if has_left(webview, LOAD_TIMEOUT) {
        Ok(())
    } else {
        Err(format!("{to} did not load"))
    }
}

/// Leaves something in the page that only a new page is without.
fn mark<R: Runtime>(webview: &Webview<R>) {
    let _ = run_script(webview, "(window.__littleMonkeyStep = 1)");
}

/// Waits until the page with the [`mark`] is gone.
fn has_left<R: Runtime>(webview: &Webview<R>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(150));
        let marked = run_script(webview, "window.__littleMonkeyStep === 1");
        if marked.is_ok_and(|marked| marked == false) {
            return true;
        }
    }
    false
}

/// Brings the page to the front, because only what is in view can be drawn.
fn bring_into_view<R: Runtime>(app: &tauri::AppHandle<R>, chat: &str) -> Result<(), String> {
    let address = page(app, chat)?.url().map_err(|error| error.to_string())?;
    app.emit(SHOW_EVENT, address.as_str())
        .map_err(|error| error.to_string())?;
    std::thread::sleep(SETTLE);
    Ok(())
}

/// The tab in front, if it shows a page that `chat` may use.
fn page<R: Runtime>(app: &tauri::AppHandle<R>, chat: &str) -> Result<Webview<R>, String> {
    let webview = crate::browser_pane::active_webview(app)
        .ok_or("No page is open in the browser panel. Open one first.")?;
    let address = webview.url().map_err(|error| error.to_string())?;
    require_usable(chat, &address)?;
    Ok(webview)
}

fn require_usable(chat: &str, address: &Url) -> Result<(), String> {
    if is_local(address) {
        return Ok(());
    }
    let site = site_of(address)
        .map_err(|_| format!("The browser panel shows something else now. {NOT_REACHABLE}"))?;
    if is_allowed(chat, &site) {
        Ok(())
    } else {
        Err(format!(
            "The browser panel shows {site} now, which the user has not allowed in this chat. If you need it, open a page of it, which asks them."
        ))
    }
}

/// The user, or another chat, may have gone elsewhere in the meantime. The step
/// was allowed for the site this chat saw, and its numbers are from there.
fn as_seen<R: Runtime>(webview: Webview<R>, seen: Option<&str>) -> Result<Webview<R>, String> {
    let address = webview.url().map_err(|error| error.to_string())?;
    if is_same_origin(seen, &address) {
        Ok(webview)
    } else {
        Err("The browser panel shows another website than before. Read it first.".to_string())
    }
}

fn is_same_origin(seen: Option<&str>, address: &Url) -> bool {
    seen.and_then(|seen| Url::parse(seen).ok())
        .is_some_and(|seen| seen.origin() == address.origin())
}

/// [`page`], once its name has been looked up again.
fn ready<R: Runtime>(app: &tauri::AppHandle<R>, chat: &str) -> Result<Webview<R>, String> {
    let webview = page(app, chat)?;
    let address = webview.url().map_err(|error| error.to_string())?;
    if !is_local(&address) {
        require_public(&address)?;
    }
    Ok(webview)
}

/// [`page`], once it has finished loading or has had enough time to.
fn loaded<R: Runtime>(app: &tauri::AppHandle<R>, chat: &str) -> Result<Webview<R>, String> {
    let deadline = Instant::now() + LOAD_TIMEOUT;
    loop {
        let webview = page(app, chat)?;
        // A new tab starts out empty, with the address already set.
        let done = run_script(
            &webview,
            r#"document.readyState === "complete" && location.href !== "about:blank""#,
        );
        if done.is_ok_and(|done| done == true) || Instant::now() >= deadline {
            return ready(app, chat);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn read<R: Runtime>(webview: &Webview<R>) -> Result<serde_json::Value, String> {
    run_script(webview, &format!("({READ})()"))
}

fn step<R: Runtime>(webview: &Webview<R>, script: &str) -> Result<(), String> {
    mark(webview);
    LED_AWAY.store(false, Ordering::Release);
    if let Some(problem) = run_script(webview, script)?
        .as_str()
        .filter(|problem| !problem.is_empty())
    {
        return Err(problem.to_string());
    }
    std::thread::sleep(SETTLE);
    if LED_AWAY.load(Ordering::Acquire) {
        // It can also have been a frame in the page, which then stays.
        has_left(webview, LEAVE_TIMEOUT);
    }
    Ok(())
}

/// Runs an expression in the page and returns its value.
fn run_script<R: Runtime>(
    webview: &Webview<R>,
    expression: &str,
) -> Result<serde_json::Value, String> {
    let (sender, receiver) = mpsc::channel();
    // As text, because the systems differ in how they hand over anything else. An
    // exception would be lost on Windows, so it is caught here.
    let script = format!(
        "(()=>{{try{{return JSON.stringify({{ok:{expression}}})}}catch(e){{return JSON.stringify({{error:String(e)}})}}}})()"
    );
    webview
        .eval_with_callback(script, move |result| {
            let _ = sender.send(result);
        })
        .map_err(|error| error.to_string())?;
    let result = receiver
        .recv_timeout(SCRIPT_TIMEOUT)
        .map_err(|_| "The page did not respond".to_string())?;
    parse_result(&result)
}

fn parse_result(result: &str) -> Result<serde_json::Value, String> {
    let unreadable = |_| "The page's answer could not be read".to_string();
    let mut value: serde_json::Value = serde_json::from_str(result).map_err(unreadable)?;
    if let serde_json::Value::String(text) = &value {
        value = serde_json::from_str(text).map_err(unreadable)?;
    }
    // Asked for, never indexed: the page may have replaced `JSON.stringify`.
    if let Some(error) = value.get("error").and_then(serde_json::Value::as_str) {
        return Err(format!("The page reported an error: {error}"));
    }
    Ok(value
        .get_mut("ok")
        .map(serde_json::Value::take)
        .unwrap_or_default())
}

/// Keeps the page's own error messages for [`READ`]. Runs before the page does,
/// and does nothing on other people's sites, whose errors are not ours to mend.
pub(crate) const COLLECT_PROBLEMS: &str = r#"
(() => {
  if (!/^(localhost|.+\.localhost|127\.\d+\.\d+\.\d+|\[::1\])$/.test(location.hostname)) return;
  const problems = [];
  Object.defineProperty(window, "__littleMonkeyProblems", { value: problems });
  const keep = (text) => { problems.push(String(text).slice(0, 500)); if (problems.length > 20) problems.shift(); };
  addEventListener("error", (event) => keep(event.message || "Failed to load " + (event.target?.src || event.target?.href || "a resource")), true);
  addEventListener("unhandledrejection", (event) => keep("Unhandled rejection: " + (event.reason?.message ?? event.reason)));
  const original = console.error;
  console.error = (...args) => { keep(args.map((arg) => arg?.message ?? (typeof arg === "object" ? "[object]" : arg)).join(" ")); original.apply(console, args); };
})();
"#;

/// The page as the agent sees it: its text, and what can be used, numbered.
const READ: &str = r#"() => {
  const TEXT = 12000, ELEMENTS = 150;
  const visible = (element) => {
    const box = element.getBoundingClientRect(), style = getComputedStyle(element);
    return box.width > 0 && box.height > 0 && style.visibility !== "hidden" && style.display !== "none";
  };
  const secret = (element) => element.type === "password" || /\bcc-|one-time-code/.test(element.autocomplete || "");
  const tidy = (text) => (text || "").replace(/\s+/g, " ").trim().slice(0, 100);
  const name = (element) => tidy(element.getAttribute("aria-label")) || tidy(element.labels?.[0]?.innerText)
    || tidy(element.innerText) || tidy(element.placeholder) || tidy(element.title) || tidy(element.name)
    || tidy(element.querySelector("img[alt]")?.alt);
  document.querySelectorAll("[data-little-monkey]").forEach((element) => element.removeAttribute("data-little-monkey"));
  const usable = [...document.querySelectorAll('a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=tab],[role=checkbox],[role=switch],[role=menuitem],[role=option],[contenteditable=""],[contenteditable=true]')].filter(visible);
  const elements = usable.slice(0, ELEMENTS).map((element, index) => {
    element.setAttribute("data-little-monkey", index + 1);
    const tag = element.tagName.toLowerCase();
    const entry = { element: index + 1, kind: element.getAttribute("role") || (tag === "input" ? element.type : tag === "a" ? "link" : tag), name: name(element) };
    if (element.disabled) entry.disabled = true;
    if (element.type === "checkbox" || element.type === "radio") entry.checked = element.checked;
    else if (!secret(element) && ["input", "select", "textarea"].includes(tag) && element.value) entry.value = tidy(element.value);
    return entry;
  });
  const text = (document.body?.innerText || "").replace(/\n{3,}/g, "\n\n").trim();
  const page = { url: location.href, title: document.title, text: text.slice(0, TEXT), elements };
  if (text.length > TEXT) page.text_truncated = true;
  if (usable.length > ELEMENTS) page.elements_not_listed = usable.length - ELEMENTS;
  const problems = window.__littleMonkeyProblems;
  if (Array.isArray(problems) && problems.length) page.problems = problems.slice();
  return page;
}"#;

/// Returns what is wrong, or an empty text.
const CLICK: &str = r#"(number) => {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  if (element.disabled) return `Element ${number} is disabled.`;
  element.scrollIntoView({ block: "center" });
  element.focus?.();
  element.click();
  return "";
}"#;

/// `outside`: the page is not one of this computer, so a password would be a real
/// one.
const TYPE: &str = r#"(number, text, submit, outside) => {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  if (element.disabled || element.readOnly) return `Element ${number} cannot be changed.`;
  if (outside && (element.type === "password" || /\bcc-|one-time-code/.test(element.autocomplete || ""))) return `Element ${number} is for a password, a code or a payment card. Ask the user to fill it in.`;
  element.scrollIntoView({ block: "center" });
  element.focus();
  if (element instanceof HTMLSelectElement) {
    const option = [...element.options].find((option) => option.text.trim() === text.trim() || option.value === text);
    if (!option) return `Element ${number} has no option "${text}". It has: ${[...element.options].map((option) => option.text.trim()).join(", ")}`;
    element.value = option.value;
  } else if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
    if (["checkbox", "radio", "file", "button", "submit"].includes(element.type)) return `Element ${number} does not take text.`;
    // Past the page's own setter, or a framework would not notice the change.
    const base = element instanceof HTMLInputElement ? HTMLInputElement : HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(base.prototype, "value").set.call(element, text);
  } else if (element.isContentEditable) {
    element.textContent = text;
  } else return `Element ${number} does not take text.`;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  if (submit) {
    const enter = { key: "Enter", code: "Enter", keyCode: 13, bubbles: true, cancelable: true };
    const go = element.dispatchEvent(new KeyboardEvent("keydown", enter));
    element.dispatchEvent(new KeyboardEvent("keyup", enter));
    if (go) element.form?.requestSubmit();
  }
  return "";
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computers_pages_are_local() {
        for local in [
            "http://localhost:5173/",
            "https://LOCALHOST/a",
            "http://app.localhost:3000",
            "http://127.0.0.1:8080/x?y",
            "http://127.9.9.9",
            "http://[::1]:3000/",
        ] {
            assert!(is_local_page(local), "{local}");
        }
        for other in [
            "https://example.com",
            "http://localhost.example.com",
            "http://notlocalhost",
            "http://localhost@example.com/",
            "http://192.168.1.1",
            "http://0.0.0.0:3000",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "about:blank",
            "localhost:3000",
            "",
        ] {
            assert!(!is_local_page(other), "{other}");
        }
    }

    #[test]
    fn a_page_that_nobody_serves_is_an_error_and_not_a_page() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        for host in ["127.0.0.1", "localhost", "shop.localhost"] {
            assert_eq!(
                require_server(&format!("http://{host}:{port}/cart")),
                Ok(())
            );
        }
        drop(server);
        let error = require_server(&format!("https://localhost:{port}/cart")).unwrap_err();
        assert!(error.contains(&format!("localhost:{port}")), "{error}");
    }

    #[test]
    fn a_site_on_the_internet_has_a_name_the_user_can_judge() {
        for (address, site) in [
            ("https://example.com/a?b#c", "example.com"),
            ("http://www.Example.com", "example.com"),
            ("https://docs.example.com./x", "docs.example.com"),
            ("https://example.com:8443/", "example.com:8443"),
            ("https://93.184.216.34/", "93.184.216.34"),
            ("https://bücher.example/", "xn--bcher-kva.example"),
            ("https://home.example.org", "home.example.org"),
            ("https://thelocal.se", "thelocal.se"),
        ] {
            assert_eq!(outside_site(address).as_deref(), Ok(site), "{address}");
        }
        for refused in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "about:blank",
            "data:text/html,x",
            "ftp://example.com",
            "http://localhost:3000",
            "http://127.0.0.1",
            "http://0.0.0.0:3000",
            "http://10.0.0.1",
            "http://192.168.1.1/admin",
            "http://172.16.3.4",
            "http://169.254.169.254/latest/meta-data",
            "http://100.100.1.1",
            "http://[::1]:3000",
            "http://[fd00::1]",
            "http://[fe80::1]",
            "http://[::ffff:192.168.1.1]",
            "http://3232235777/",
            "http://router",
            "http://printer.local",
            "http://nas.lan",
            "http://fritz.box.home.arpa",
            "http://wiki.corp.",
            "https://user:secret@example.com",
            "https://localhost@example.com",
            "",
        ] {
            assert!(outside_site(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_yes_is_for_one_site_in_one_chat() {
        let (chat, other) = (uuid::Uuid::new_v4().to_string(), "another chat");
        let url = |address: &str| Url::parse(address).unwrap();
        let page = url("https://example.com/cart");
        assert!(require_usable(&chat, &page)
            .unwrap_err()
            .contains("example.com"));
        with_sites(|sites| {
            sites
                .allowed
                .entry(chat.clone())
                .or_default()
                .insert("example.com".to_string())
        });
        assert!(require_usable(&chat, &page).is_ok());
        assert!(require_usable(&chat, &url("http://www.example.com")).is_ok());
        assert!(require_usable(other, &page).is_err());
        for elsewhere in [
            "https://evil.example",
            "https://shop.example.com",
            "https://example.com:8443",
            "https://example.com.evil.example",
            "http://192.168.1.1",
            "file:///etc/passwd",
        ] {
            assert!(
                require_usable(&chat, &url(elsewhere)).is_err(),
                "{elsewhere}"
            );
        }
        assert!(require_usable(&chat, &url("http://localhost:5173/")).is_ok());
    }

    #[test]
    fn a_page_cannot_speak_for_the_app() {
        let page = serde_json::json!({
            "url": "http://localhost:3000/", "picture": "x", "no_picture": "y", "title": "Shop"
        });
        let kept = own_account(page).unwrap();
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["title"]);
        assert!(own_account("anything".into()).is_err());
    }

    #[test]
    fn a_step_belongs_to_the_site_the_chat_saw() {
        let shown = Url::parse("https://example.com/cart?step=2").unwrap();
        assert!(is_same_origin(Some("https://example.com/"), &shown));
        for other in [
            None,
            Some("http://localhost:3000/"),
            Some("https://www.example.com/cart"),
            Some("not an address"),
        ] {
            assert!(!is_same_origin(other, &shown), "{other:?}");
        }
    }

    #[test]
    fn a_public_name_must_not_lead_into_the_local_network() {
        // What the lookup would find for such a name is what counts.
        for local in ["https://127.0.0.1", "https://192.168.0.1", "https://[::1]"] {
            let url = Url::parse(local).unwrap();
            assert_eq!(require_public(&url).unwrap_err(), NOT_REACHABLE, "{local}");
        }
        assert!(require_public(&Url::parse("https://93.184.216.34").unwrap()).is_ok());
    }

    #[test]
    fn only_the_agent_is_kept_out_of_the_local_network() {
        let router = Url::parse("http://192.168.1.1/").unwrap();
        assert!(!refuses(&router));
        let step = Step::begin();
        assert!(refuses(&router));
        assert!(!refuses(&Url::parse("http://localhost:3000").unwrap()));
        assert!(!refuses(&Url::parse("https://example.com").unwrap()));
        assert!(!refuses(&Url::parse("about:blank").unwrap()));
        drop(step);
        assert!(!refuses(&router));
    }

    #[test]
    fn a_page_answers_as_text_or_as_a_value() {
        let as_text = serde_json::to_string(r#"{"ok":{"title":"A"}}"#).unwrap();
        assert_eq!(parse_result(&as_text).unwrap()["title"], "A");
        assert_eq!(parse_result(r#"{"ok":""}"#).unwrap(), "");
        assert!(parse_result(r#"{"error":"TypeError: x"}"#)
            .unwrap_err()
            .contains("TypeError"));
        assert!(["null", "5", "[]"]
            .iter()
            .all(|odd| parse_result(odd).is_ok_and(|value| value.is_null())));
        assert!(parse_result("").is_err());
    }

    #[test]
    fn only_a_page_of_this_computer_is_checked() {
        let check = |url: &str| {
            require_local_check(&Action::Check {
                url: url.to_string(),
                picture: false,
            })
        };
        assert!(check("http://localhost:5173/cart").is_ok());
        for outside in [
            "https://shop.example/",
            "http://192.168.1.1/",
            "file:///etc/passwd",
            "http://localhost.shop.example/",
        ] {
            assert!(check(outside).is_err(), "{outside}");
        }
        // The others have their own rules, and their own question.
        assert!(require_local_check(&Action::Read).is_ok());
    }

    #[test]
    fn a_request_waits_for_an_app_that_is_there() {
        let data = std::env::temp_dir().join(format!("lm-agent-browser-{}", uuid::Uuid::new_v4()));
        let directory = data.join(DIRECTORY);
        assert!(request(&data, "chat", None, &Action::Read)
            .unwrap_err()
            .contains("window is closed"));

        helper_requests::open(&directory).unwrap();
        let router = Action::Open {
            url: "http://192.168.1.1".to_string(),
        };
        assert_eq!(
            request(&data, "chat", None, &router).unwrap_err(),
            NOT_REACHABLE
        );

        let served = directory.clone();
        let panel = std::thread::spawn(move || loop {
            if let Some((id, request)) = helper_requests::take::<Request>(&served).pop() {
                let page = serde_json::json!({ "title": "Shop" });
                helper_requests::answer(&served, &id, &Ok(page)).unwrap();
                return request;
            }
            std::thread::sleep(Duration::from_millis(10));
        });
        let action = Action::Type {
            element: 3,
            text: "a \"b\"".to_string(),
            submit: true,
        };
        assert_eq!(
            request(&data, "chat", None, &action).unwrap()["title"],
            "Shop"
        );
        let chat = "chat".to_string();
        assert_eq!(
            panel.join().unwrap(),
            Request {
                chat,
                seen: None,
                action
            }
        );
        let _ = std::fs::remove_dir_all(&data);
    }
}
