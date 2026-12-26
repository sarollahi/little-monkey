//! Native in-app browser pane (Claude-Desktop-style tabbed browser).
//!
//! Each tab is a real child webview (`tauri` `unstable` multiwebview API)
//! added on top of the main app webview and clipped to the bounds of the
//! pane's content area, which the frontend reports via
//! `browser_pane_set_bounds`. The frontend owns tab order/selection UI;
//! this module owns webview lifecycle, geometry, and page metadata events.
//!
//! Security posture: tab webviews are plain `WebviewBuilder`s with no
//! capabilities attached, so remote pages get no Tauri IPC surface. Only
//! `http:`/`https:`/`about:` URLs are accepted, `window.open` requests are
//! denied and surfaced to the frontend as a "new tab" event instead.
//!
//! What websites store here is kept apart from what the app's own window stores,
//! so that the user can clear the one without the other.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime, State, Url, Webview,
    WebviewUrl, Window,
};

/// Label prefix for every webview this module creates. Doubles as the guard
/// that keeps the commands from ever touching the main app webview.
pub(crate) const LABEL_PREFIX: &str = "browser-pane-";

/// Event carrying per-tab page metadata updates to the frontend.
const TAB_EVENT: &str = "browser-pane://tab";
/// Event asking the frontend to open a `window.open`/`target=_blank` URL as
/// a new tab (the popup itself is denied).
const NEW_WINDOW_EVENT: &str = "browser-pane://new-window";

/// Below the profile's data directory: what websites in this panel store.
#[cfg(not(target_os = "macos"))]
const STORE: &str = "browser-panel-data";
/// Between the steps of [`browser_pane_clear_data`], whose ends no system tells.
const CLEAR_STEP: Duration = Duration::from_millis(700);

/// Favicon fetches are capped so a hostile server can't feed us gigabytes.
const MAX_FAVICON_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Default)]
struct PaneInner {
    next_id: u64,
    /// Labels of live tab webviews, in creation order.
    tabs: Vec<String>,
    /// Label of the tab currently shown (frontend keeps the same notion).
    active: Option<String>,
    /// Last content-area rect reported by the frontend, in logical px.
    bounds: Option<PaneBounds>,
    /// Whether the pane region is currently visible (pane open, no overlay).
    visible: bool,
    /// host -> data URL (or None for a confirmed miss), so tab switches and
    /// re-navigations don't refetch.
    favicons: HashMap<String, Option<String>>,
}

#[derive(Default)]
pub struct BrowserPaneState {
    inner: Mutex<PaneInner>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TabEventPayload {
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    loading: Option<bool>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NewWindowPayload {
    url: String,
}

fn parse_pane_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw.trim()).map_err(|err| format!("invalid URL: {err}"))?;
    match url.scheme() {
        "http" | "https" | "about" => Ok(url),
        other => Err(format!("unsupported URL scheme: {other}:")),
    }
}

fn require_pane_label(label: &str) -> Result<(), String> {
    if label.starts_with(LABEL_PREFIX) {
        Ok(())
    } else {
        Err("not a browser pane webview".into())
    }
}

fn main_window<R: Runtime>(app: &AppHandle<R>) -> Result<Window<R>, String> {
    app.get_window("main")
        .ok_or_else(|| "main window not found".to_string())
}

fn pane_webviews<R: Runtime>(window: &Window<R>) -> Vec<Webview<R>> {
    window
        .webviews()
        .into_iter()
        .filter(|webview| webview.label().starts_with(LABEL_PREFIX))
        .collect()
}

fn find_pane_webview<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<Webview<R>, String> {
    require_pane_label(label)?;
    let window = main_window(app)?;
    pane_webviews(&window)
        .into_iter()
        .find(|webview| webview.label() == label)
        .ok_or_else(|| format!("browser tab {label} not found"))
}

/// The labels of all tabs, for [`crate::agent_browser`].
pub(crate) fn tabs<R: Runtime>(app: &AppHandle<R>) -> Vec<String> {
    app.state::<BrowserPaneState>()
        .inner
        .lock()
        .map(|inner| inner.tabs.clone())
        .unwrap_or_default()
}

/// The tab in front, for [`crate::agent_browser`].
pub(crate) fn active_webview<R: Runtime>(app: &AppHandle<R>) -> Option<Webview<R>> {
    let label = app
        .state::<BrowserPaneState>()
        .inner
        .lock()
        .ok()?
        .active
        .clone()?;
    find_pane_webview(app, &label).ok()
}

#[cfg(not(target_os = "linux"))]
fn apply_bounds<R: Runtime>(webview: &Webview<R>, bounds: PaneBounds) {
    let _ = webview.set_position(LogicalPosition::new(bounds.x, bounds.y));
    let _ = webview.set_size(LogicalSize::new(
        bounds.width.max(1.0),
        bounds.height.max(1.0),
    ));
}

/// Tauri puts all pages of a window into one column on Linux, one below the other,
/// and ignores where they should be. So the pages of the pane are laid over the
/// app's own page here, which fills the window.
#[cfg(target_os = "linux")]
fn apply_bounds<R: Runtime>(webview: &Webview<R>, bounds: PaneBounds) {
    use gtk::prelude::*;

    let _ = webview.with_webview(move |webview| {
        let page = webview.inner().upcast::<gtk::Widget>();
        if let Some(column) = page
            .parent()
            .and_then(|parent| parent.downcast::<gtk::Box>().ok())
        {
            let Some(layers) = layers_over_the_app(&column, &page) else {
                return;
            };
            column.remove(&page);
            page.set_halign(gtk::Align::Start);
            page.set_valign(gtk::Align::Start);
            layers.add_overlay(&page);
        }
        page.set_margin_start(bounds.x.round().max(0.0) as i32);
        page.set_margin_top(bounds.y.round().max(0.0) as i32);
        page.set_size_request(
            bounds.width.round().max(1.0) as i32,
            bounds.height.round().max(1.0) as i32,
        );
    });
}

/// The container that shows the app's own page with others over it. The first page
/// of the pane puts it into the window.
#[cfg(target_os = "linux")]
fn layers_over_the_app(column: &gtk::Box, page: &gtk::Widget) -> Option<gtk::Overlay> {
    use gtk::prelude::*;

    let children = column.children();
    if let Some(layers) = children
        .iter()
        .find_map(|child| child.downcast_ref::<gtk::Overlay>())
    {
        return Some(layers.clone());
    }
    let app = children
        .iter()
        .find(|child| *child != page && child.type_().name() == "WebKitWebView")?;
    let layers = gtk::Overlay::new();
    column.remove(app);
    layers.add(app);
    column.pack_start(&layers, true, true, 0);
    layers.show();
    Some(layers)
}

fn emit_tab_event<R: Runtime>(app: &AppHandle<R>, payload: TabEventPayload) {
    let _ = app.emit(TAB_EVENT, payload);
}

/// Has a tab keep its cookies and storage in the panel's own place, one for each
/// profile.
fn with_own_store<R: Runtime>(builder: WebviewBuilder<R>) -> Result<WebviewBuilder<R>, String> {
    let data_dir = crate::app_paths::data_dir()
        .ok_or_else(|| "Could not resolve the app data directory".to_string())?;
    #[cfg(target_os = "macos")]
    return Ok(builder.data_store_identifier(store_identifier(&data_dir)));
    #[cfg(not(target_os = "macos"))]
    {
        let store = data_dir.join(STORE);
        create_private_dir(&store)
            .map_err(|error| format!("Could not create {}: {error}", store.display()))?;
        Ok(builder.data_directory(store))
    }
}

/// Whoever can read the cookies in there is signed in as the user.
#[cfg(not(target_os = "macos"))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// On a Mac, WebKit keeps the places itself and knows them by a number.
#[cfg(any(target_os = "macos", test))]
fn store_identifier(data_dir: &Path) -> [u8; 16] {
    use sha2::{Digest, Sha256};

    let digest = Sha256::new()
        .chain_update(b"browser panel\0")
        .chain_update(data_dir.to_string_lossy().as_bytes())
        .finalize();
    let mut identifier = [0; 16];
    identifier.copy_from_slice(&digest[..16]);
    identifier
}

/// Whether [`with_own_store`] had an effect. Before macOS 14, WebKit has one
/// place for everything, and clearing that would take the app's own settings.
fn has_own_store() -> bool {
    #[cfg(target_os = "macos")]
    return macos_version().is_some_and(|version| major(&version) >= Some(14));
    #[cfg(not(target_os = "macos"))]
    true
}

#[cfg(target_os = "macos")]
fn macos_version() -> Option<String> {
    let mut version = [0u8; 32];
    let mut length = version.len();
    // SAFETY: the pointers are to `version` and to its length, both of which
    // outlive the call, and the name ends with a zero.
    let failed = unsafe {
        libc::sysctlbyname(
            c"kern.osproductversion".as_ptr(),
            version.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    } != 0;
    if failed {
        return None;
    }
    Some(String::from_utf8_lossy(&version[..length.min(32)]).into_owned())
}

#[cfg(any(target_os = "macos", test))]
fn major(version: &str) -> Option<u32> {
    let number = version.split('.').next()?;
    number.trim_matches(['\0', ' ']).parse().ok()
}

/// Create a new tab webview at `url`, make it the active (visible) tab and
/// hide the previously active one. Returns the new tab's label.
#[tauri::command]
pub async fn browser_pane_open_tab(
    app: AppHandle,
    state: State<'_, BrowserPaneState>,
    url: String,
) -> Result<String, String> {
    let parsed = parse_pane_url(&url)?;
    let window = main_window(&app)?;

    let (label, bounds, previous) = {
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "browser pane state poisoned")?;
        inner.next_id += 1;
        let label = format!("{LABEL_PREFIX}{}", inner.next_id);
        (
            label,
            inner.bounds.unwrap_or_default(),
            inner.active.clone(),
        )
    };

    let nav_app = app.clone();
    let nav_label = label.clone();
    let load_app = app.clone();
    let load_label = label.clone();
    let title_app = app.clone();
    let title_label = label.clone();
    let popup_app = app.clone();

    let builder = with_own_store(WebviewBuilder::new(&label, WebviewUrl::External(parsed)))?
        .initialization_script(crate::agent_browser::COLLECT_PROBLEMS)
        .on_navigation(move |url| {
            let allowed = matches!(url.scheme(), "http" | "https" | "about")
                && !crate::agent_browser::refuses(url);
            if allowed {
                emit_tab_event(
                    &nav_app,
                    TabEventPayload {
                        label: nav_label.clone(),
                        url: Some(url.to_string()),
                        title: None,
                        loading: None,
                    },
                );
            }
            allowed
        })
        .on_page_load(move |_, payload| {
            emit_tab_event(
                &load_app,
                TabEventPayload {
                    label: load_label.clone(),
                    url: Some(payload.url().to_string()),
                    title: None,
                    loading: Some(matches!(payload.event(), PageLoadEvent::Started)),
                },
            );
        })
        .on_document_title_changed(move |_, title| {
            emit_tab_event(
                &title_app,
                TabEventPayload {
                    label: title_label.clone(),
                    url: None,
                    title: Some(title),
                    loading: None,
                },
            );
        })
        .on_new_window(move |url, _| {
            if matches!(url.scheme(), "http" | "https") {
                let _ = popup_app.emit(
                    NEW_WINDOW_EVENT,
                    NewWindowPayload {
                        url: url.to_string(),
                    },
                );
            }
            NewWindowResponse::Deny
        });

    let webview = window
        .add_child(
            builder,
            LogicalPosition::new(bounds.x, bounds.y),
            LogicalSize::new(bounds.width.max(1.0), bounds.height.max(1.0)),
        )
        .map_err(|err| format!("failed to create browser tab: {err}"))?;
    #[cfg(target_os = "linux")]
    apply_bounds(&webview, bounds);
    let _ = webview.set_focus();

    if let Some(previous) = previous {
        if let Ok(prev_webview) = find_pane_webview(&app, &previous) {
            let _ = prev_webview.hide();
        }
    }

    {
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "browser pane state poisoned")?;
        inner.tabs.push(label.clone());
        inner.active = Some(label.clone());
        inner.visible = true;
    }

    Ok(label)
}

#[tauri::command]
pub async fn browser_pane_close_tab(
    app: AppHandle,
    state: State<'_, BrowserPaneState>,
    label: String,
) -> Result<(), String> {
    let webview = find_pane_webview(&app, &label)?;
    webview
        .close()
        .map_err(|err| format!("failed to close browser tab: {err}"))?;
    let mut inner = state
        .inner
        .lock()
        .map_err(|_| "browser pane state poisoned")?;
    inner.tabs.retain(|tab| tab != &label);
    if inner.active.as_deref() == Some(label.as_str()) {
        inner.active = None;
    }
    Ok(())
}

/// Show `label`, hide every other tab webview. Also re-applies the last
/// known bounds so a tab that was created/hidden while the pane resized
/// comes back at the right rect.
#[tauri::command]
pub async fn browser_pane_select_tab(
    app: AppHandle,
    state: State<'_, BrowserPaneState>,
    label: String,
) -> Result<(), String> {
    require_pane_label(&label)?;
    let window = main_window(&app)?;
    let (bounds, visible) = {
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "browser pane state poisoned")?;
        inner.active = Some(label.clone());
        (inner.bounds.unwrap_or_default(), inner.visible)
    };
    let mut found = false;
    for webview in pane_webviews(&window) {
        if webview.label() == label {
            found = true;
            apply_bounds(&webview, bounds);
            if visible {
                let _ = webview.show();
                let _ = webview.set_focus();
            }
        } else {
            let _ = webview.hide();
        }
    }
    if found {
        Ok(())
    } else {
        Err(format!("browser tab {label} not found"))
    }
}

/// Frontend reports the pane content-area rect (logical px, window-relative).
#[tauri::command]
pub async fn browser_pane_set_bounds(
    app: AppHandle,
    state: State<'_, BrowserPaneState>,
    bounds: PaneBounds,
) -> Result<(), String> {
    {
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "browser pane state poisoned")?;
        inner.bounds = Some(bounds);
    }
    let window = main_window(&app)?;
    for webview in pane_webviews(&window) {
        apply_bounds(&webview, bounds);
    }
    Ok(())
}

/// Hide all tab webviews (pane closed / a modal is over it) or re-show the
/// active one. Native webviews always paint above the app's DOM, so the
/// frontend must call this whenever anything should render over the pane.
#[tauri::command]
pub async fn browser_pane_set_visible(
    app: AppHandle,
    state: State<'_, BrowserPaneState>,
    visible: bool,
) -> Result<(), String> {
    let active = {
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "browser pane state poisoned")?;
        inner.visible = visible;
        inner.active.clone()
    };
    let window = main_window(&app)?;
    for webview in pane_webviews(&window) {
        if visible && Some(webview.label()) == active.as_deref() {
            let _ = webview.show();
        } else {
            let _ = webview.hide();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn browser_pane_navigate(
    app: AppHandle,
    label: String,
    url: String,
) -> Result<(), String> {
    let parsed = parse_pane_url(&url)?;
    let webview = find_pane_webview(&app, &label)?;
    webview
        .navigate(parsed)
        .map_err(|err| format!("navigation failed: {err}"))
}

#[tauri::command]
pub async fn browser_pane_go_back(app: AppHandle, label: String) -> Result<(), String> {
    let webview = find_pane_webview(&app, &label)?;
    webview
        .eval("history.back()")
        .map_err(|err| format!("history.back failed: {err}"))
}

#[tauri::command]
pub async fn browser_pane_go_forward(app: AppHandle, label: String) -> Result<(), String> {
    let webview = find_pane_webview(&app, &label)?;
    webview
        .eval("history.forward()")
        .map_err(|err| format!("history.forward failed: {err}"))
}

#[tauri::command]
pub async fn browser_pane_reload(app: AppHandle, label: String) -> Result<(), String> {
    let webview = find_pane_webview(&app, &label)?;
    webview
        .reload()
        .map_err(|err| format!("reload failed: {err}"))
}

/// Forgets everything that websites stored in this panel, and closes its tabs,
/// which are its only history. Nothing outside the panel changes.
#[tauri::command]
pub async fn browser_pane_clear_data(
    app: AppHandle,
    state: State<'_, BrowserPaneState>,
) -> Result<(), String> {
    if !has_own_store() {
        return Err("Clearing the browser panel needs macOS 14 or later".to_string());
    }
    let window = main_window(&app)?;
    let blank = parse_pane_url("about:blank")?;
    let mut tabs = pane_webviews(&window);
    if tabs.is_empty() {
        // Only a web view can clear what web views stored.
        let label = {
            let mut inner = state
                .inner
                .lock()
                .map_err(|_| "browser pane state poisoned")?;
            inner.next_id += 1;
            format!("{LABEL_PREFIX}{}", inner.next_id)
        };
        let tab = window
            .add_child(
                with_own_store(WebviewBuilder::new(&label, WebviewUrl::External(blank)))?,
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(1.0, 1.0),
            )
            .map_err(|err| format!("failed to create browser tab: {err}"))?;
        let _ = tab.hide();
        tabs.push(tab);
    } else {
        // A page that is still open would store its things again.
        for tab in &tabs {
            tab.navigate(blank.clone())
                .map_err(|err| format!("failed to leave a page: {err}"))?;
        }
    }
    tokio::time::sleep(CLEAR_STEP).await;
    tabs[0]
        .clear_all_browsing_data()
        .map_err(|err| format!("failed to clear the browser panel: {err}"))?;
    forget_older_sign_ins(&app);
    tokio::time::sleep(CLEAR_STEP).await;

    for tab in pane_webviews(&window) {
        let _ = tab.close();
    }
    let mut inner = state
        .inner
        .lock()
        .map_err(|_| "browser pane state poisoned")?;
    inner.tabs.clear();
    inner.active = None;
    inner.favicons.clear();
    Ok(())
}

/// Up to version 1.13 the panel's cookies were in the same place as the app's own
/// data. The app itself has none, so all of them are from websites.
fn forget_older_sign_ins<R: Runtime>(app: &AppHandle<R>) {
    let Some(main) = app.get_webview("main") else {
        return;
    };
    match main.cookies() {
        Ok(cookies) => {
            for cookie in cookies {
                let _ = main.delete_cookie(cookie);
            }
        }
        Err(error) => eprintln!("browser pane: could not read older cookies: {error}"),
    }
}

/// Fetch a small favicon for the page's host and return it as a `data:` URL
/// (the app webview's CSP allows `data:` images but no remote hosts).
/// Cached per host; `Ok(None)` is a cached "this host has no favicon".
#[tauri::command]
pub async fn browser_pane_favicon(
    state: State<'_, BrowserPaneState>,
    page_url: String,
) -> Result<Option<String>, String> {
    let parsed = parse_pane_url(&page_url)?;
    let Some(host) = parsed.host_str().map(str::to_string) else {
        return Ok(None);
    };
    {
        let inner = state
            .inner
            .lock()
            .map_err(|_| "browser pane state poisoned")?;
        if let Some(cached) = inner.favicons.get(&host) {
            return Ok(cached.clone());
        }
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|err| err.to_string())?;
    let candidates = [
        format!("https://{host}/favicon.ico"),
        // Public favicon service fallback for hosts that keep the icon
        // somewhere the /favicon.ico convention doesn't cover.
        format!("https://icons.duckduckgo.com/ip3/{host}.ico"),
    ];

    let mut favicon: Option<String> = None;
    for candidate in candidates {
        let Ok(response) = crate::egress::send(client.get(&candidate)).await else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("image/x-icon")
            .split(';')
            .next()
            .unwrap_or("image/x-icon")
            .trim()
            .to_string();
        if content_type.starts_with("text/") {
            // Typically an HTML 404/consent page served with status 200.
            continue;
        }
        let Ok(bytes) = response.bytes().await else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > MAX_FAVICON_BYTES {
            continue;
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        favicon = Some(format!("data:{content_type};base64,{encoded}"));
        break;
    }

    let mut inner = state
        .inner
        .lock()
        .map_err(|_| "browser pane state poisoned")?;
    inner.favicons.insert(host, favicon.clone());
    Ok(favicon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pane_url_accepts_http_https_about() {
        assert!(parse_pane_url("https://example.com").is_ok());
        assert!(parse_pane_url("http://127.0.0.1:1420/").is_ok());
        assert!(parse_pane_url("about:blank").is_ok());
    }

    #[test]
    fn parse_pane_url_rejects_other_schemes() {
        assert!(parse_pane_url("file:///etc/passwd").is_err());
        assert!(parse_pane_url("javascript:alert(1)").is_err());
        assert!(parse_pane_url("data:text/html,<b>x</b>").is_err());
        assert!(parse_pane_url("not a url").is_err());
    }

    #[test]
    fn each_profile_has_a_store_of_its_own() {
        let first = store_identifier(Path::new("/data/com.littlemonkey.app"));
        assert_eq!(
            first,
            store_identifier(Path::new("/data/com.littlemonkey.app"))
        );
        assert_ne!(
            first,
            store_identifier(Path::new("/data/com.littlemonkey.app/profiles/work"))
        );
        assert_ne!(first, [0; 16]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_user_can_read_what_websites_stored() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("lm-pane-{}", uuid::Uuid::new_v4()));
        let store = base.join(STORE);
        create_private_dir(&store).unwrap();
        // Every tab asks for it.
        create_private_dir(&store).unwrap();
        let mode = std::fs::metadata(&store).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_macos_version_is_compared_by_its_first_number() {
        assert_eq!(major("14.5\0"), Some(14));
        assert_eq!(major("26\0"), Some(26));
        assert_eq!(major("9.3"), Some(9));
        assert_eq!(major(""), None);
        assert!(major("13.6.1") < Some(14));
        assert!(major("") < Some(14));
    }

    #[test]
    fn require_pane_label_guards_prefix() {
        assert!(require_pane_label("browser-pane-3").is_ok());
        assert!(require_pane_label("main").is_err());
    }
}
