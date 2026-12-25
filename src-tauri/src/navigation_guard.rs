//! Keeps the app's windows on the app.
//!
//! A frame in a window can send the whole window somewhere else. The viewer for
//! PDFs that WebKitGTK brings along does so with every link in a document, and
//! no content security policy stops that. A website in the app's window would
//! look like the app, so such a navigation is refused, and the window is told
//! where it would have gone. The browser pane has its own rules.

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Emitter, Manager, Runtime, Url};

use crate::browser_pane::LABEL_PREFIX;

const REFUSED_EVENT: &str = "navigation-refused";

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("navigation-guard")
        .on_navigation(|webview, url| {
            let dev_url = webview.config().build.dev_url.as_ref();
            if webview.label().starts_with(LABEL_PREFIX) || is_part_of_app(url, dev_url) {
                return true;
            }
            let (webview, url) = (webview.clone(), url.to_string());
            tauri::async_runtime::spawn(async move {
                let _ = webview.emit_to(webview.label(), REFUSED_EVENT, url);
            });
            false
        })
        .build()
}

fn is_part_of_app(url: &Url, dev_url: Option<&Url>) -> bool {
    match url.scheme() {
        // The app itself, empty frames and `srcdoc`, and frames with content
        // that the app has made. The last one is the viewer for PDFs.
        "tauri" | "about" | "blob" | "artifact" | "webkit-pdfjs-viewer" => true,
        // Windows and Android serve the app from this address.
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || dev_url.is_some_and(|dev| dev.origin() == url.origin())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_app_may_be_shown_in_its_windows() {
        let dev: Url = "http://127.0.0.1:1420".parse().unwrap();
        for (url, allowed) in [
            ("tauri://localhost/index.html?session=1", true),
            ("http://tauri.localhost/index.html", true),
            ("http://127.0.0.1:1420/", true),
            ("about:srcdoc", true),
            ("blob:tauri://localhost/5f0c", true),
            ("http://127.0.0.1:8080/", false),
            ("https://example.com/", false),
            ("https://tauri.localhost.example.com/", false),
            ("http://tauri.localhost@example.com/", false),
            ("file:///etc/passwd", false),
            ("data:text/html,hello", false),
            ("mailto:a@example.com", false),
        ] {
            assert_eq!(
                is_part_of_app(&url.parse().unwrap(), Some(&dev)),
                allowed,
                "{url}"
            );
        }
        assert!(!is_part_of_app(&dev, None));
    }
}
