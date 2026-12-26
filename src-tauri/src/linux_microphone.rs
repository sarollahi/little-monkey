//! Lets the app's own windows use the microphone on Linux.
//!
//! WebKitGTK gives a page no microphone unless the app turns that on and answers
//! the page's request; without both, `navigator.mediaDevices` is missing or every
//! request is refused. macOS and Windows ask the user themselves.
//!
//! Only for the app's own pages. A web page in the browser panel never gets here.

/// Call once for each window of the app that records.
#[cfg(target_os = "linux")]
pub fn allow<R: tauri::Runtime>(webview: &tauri::Webview<R>) {
    use webkit2gtk::glib::prelude::*;
    use webkit2gtk::{
        PermissionRequestExt, SettingsExt, UserMediaPermissionRequest,
        UserMediaPermissionRequestExt, WebViewExt,
    };

    let result = webview.with_webview(|platform| {
        let page = platform.inner();
        if let Some(settings) = WebViewExt::settings(&page) {
            settings.set_enable_media_stream(true);
        }
        page.connect_permission_request(|_, request| {
            let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() else {
                return false;
            };
            if media.is_for_audio_device() && !media.is_for_video_device() {
                request.allow();
            } else {
                request.deny();
            }
            true
        });
    });
    if let Err(error) = result {
        eprintln!(
            "the microphone is not available to {}: {error}",
            webview.label()
        );
    }
}

#[cfg(not(target_os = "linux"))]
pub fn allow<R: tauri::Runtime>(_webview: &tauri::Webview<R>) {}
