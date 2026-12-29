//! Shows a notification through the operating system and reports a click on it.
//!
//! - **Linux:** `org.freedesktop.Notifications` over D-Bus.
//! - **Windows:** a toast under the app's own identity, which the installer
//!   registers. A build that was never installed has none, and shows nothing.
//! - **macOS:** `osascript`, like the background service. macOS lists these
//!   under Script Editor, and a click on one is not reported to this app.
//!
//! Deliberately free of Tauri and of this app's state, so it can be compiled
//! and run by itself. [`crate::turn_notifications`] is the part that knows
//! about chats and windows.

/// One notification. `key` says what it is about: a newer notice with the same
/// key takes the place of the older one, where the system supports that.
pub struct Notice {
    // Not supported on macOS.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub key: String,
    pub title: String,
    /// Fixed text only. Some Linux desktops read markup in it.
    pub body: String,
}

/// What a click hands over: on Linux the token that lets the app bring its own
/// window to the front, which Wayland otherwise refuses.
pub type ActivationToken = Option<String>;

#[derive(Default)]
pub struct Notifier {
    inner: platform::Notifier,
}

impl Notifier {
    pub async fn show(
        &self,
        notice: Notice,
        on_click: impl Fn(ActivationToken) + Send + Sync + 'static,
    ) -> Result<(), String> {
        self.inner.show(notice, Box::new(on_click)).await
    }
}

type OnClick = Box<dyn Fn(ActivationToken) + Send + Sync>;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use unsupported as platform;
#[cfg(windows)]
use windows_toast as platform;

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use futures_util::StreamExt;
    use tokio::sync::OnceCell;
    use zbus::zvariant::Value;
    use zbus::{Connection, Proxy};

    use super::{Notice, OnClick};

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    const APP_NAME: &str = "Little Monkey";
    /// The names under which the Linux packages install the icon and the
    /// `.desktop` file.
    const ICON: &str = "little-monkey";
    const DESKTOP_ENTRY: &str = "Little Monkey";

    /// The action the specification reserves for a click on the notification
    /// itself.
    const DEFAULT_ACTION: &str = "default";

    /// How many notices stay clickable. Desktops keep old ones in a history,
    /// and not all of them say when one is gone for good.
    const REMEMBERED: usize = 50;

    struct Shown {
        key: String,
        on_click: OnClick,
    }

    #[derive(Default)]
    struct Book {
        /// By the desktop's own number, which only grows.
        shown: BTreeMap<u32, Shown>,
        /// Sent just before the click it belongs to.
        token: Option<(u32, String)>,
    }

    impl Book {
        fn number_of(&self, key: &str) -> Option<u32> {
            self.shown
                .iter()
                .find_map(|(id, shown)| (shown.key == key).then_some(*id))
        }

        fn insert(&mut self, id: u32, shown: Shown) {
            if let Some(old) = self.number_of(&shown.key) {
                self.shown.remove(&old);
            }
            self.shown.insert(id, shown);
            while self.shown.len() > REMEMBERED {
                self.shown.pop_first();
            }
        }
    }

    #[derive(Default)]
    pub struct Notifier {
        /// Clicks are reported to the connection that asked, so one is kept.
        connection: OnceCell<Connection>,
        book: Arc<Mutex<Book>>,
    }

    fn lock(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
        book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn proxy(connection: &Connection) -> zbus::Result<Proxy<'static>> {
        Proxy::new(connection, SERVICE, PATH, SERVICE).await
    }

    /// Connects, and from then on passes clicks on to the notices they belong
    /// to. Listening starts before the first notice is shown.
    async fn connect(book: Arc<Mutex<Book>>) -> zbus::Result<Connection> {
        let connection = Connection::session().await?;
        let mut signals = proxy(&connection).await?.receive_all_signals().await?;
        tokio::spawn(async move {
            while let Some(signal) = signals.next().await {
                let member = signal
                    .header()
                    .member()
                    .map(|member| member.to_string())
                    .unwrap_or_default();
                match member.as_str() {
                    "ActivationToken" => {
                        lock(&book).token = signal.body().deserialize::<(u32, String)>().ok();
                    }
                    "ActionInvoked" => {
                        if let Ok((id, action)) = signal.body().deserialize::<(u32, String)>() {
                            if action == DEFAULT_ACTION {
                                clicked(&book, id);
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
        Ok(connection)
    }

    fn clicked(book: &Mutex<Book>, id: u32) {
        let (shown, token) = {
            let mut book = lock(book);
            let token = book.token.take_if(|(owner, _)| *owner == id);
            (book.shown.remove(&id), token.map(|(_, token)| token))
        };
        // Every app on the desktop hears about every click.
        if let Some(shown) = shown {
            (shown.on_click)(token);
        }
    }

    impl Notifier {
        pub async fn show(&self, notice: Notice, on_click: OnClick) -> Result<(), String> {
            let failed = |error: zbus::Error| format!("Could not show a notification: {error}");
            let connection = self
                .connection
                .get_or_try_init(|| connect(self.book.clone()))
                .await
                .map_err(failed)?;
            let replaces = lock(&self.book).number_of(&notice.key).unwrap_or(0);
            let hints = HashMap::from([("desktop-entry", Value::from(DESKTOP_ENTRY))]);
            let id: u32 = proxy(connection)
                .await
                .map_err(failed)?
                .call(
                    "Notify",
                    &(
                        APP_NAME,
                        replaces,
                        ICON,
                        notice.title.as_str(),
                        notice.body.as_str(),
                        // The second one is a label, which desktops do not show
                        // for this action.
                        [DEFAULT_ACTION, "Open"].as_slice(),
                        hints,
                        // How long it stays on screen is the desktop's choice.
                        -1_i32,
                    ),
                )
                .await
                .map_err(failed)?;
            lock(&self.book).insert(
                id,
                Shown {
                    key: notice.key,
                    on_click,
                },
            );
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicU32, Ordering};

        use super::*;

        fn shown(key: &str, on_click: impl Fn(Option<String>) + Send + Sync + 'static) -> Shown {
            Shown {
                key: key.to_string(),
                on_click: Box::new(on_click),
            }
        }

        #[test]
        fn a_click_reaches_only_its_own_notice_and_only_once() {
            let clicks = Arc::new(AtomicU32::new(0));
            let book = Mutex::new(Book::default());
            let counted = clicks.clone();
            lock(&book).insert(
                7,
                shown("chat", move |token| {
                    assert_eq!(token.as_deref(), Some("token-7"));
                    counted.fetch_add(1, Ordering::SeqCst);
                }),
            );

            // Another app's notification.
            clicked(&book, 6);
            assert_eq!(clicks.load(Ordering::SeqCst), 0);

            lock(&book).token = Some((7, "token-7".to_string()));
            clicked(&book, 7);
            clicked(&book, 7);
            assert_eq!(clicks.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn a_token_for_another_notice_is_not_used() {
            let book = Mutex::new(Book::default());
            lock(&book).insert(7, shown("chat", |token| assert_eq!(token, None)));
            lock(&book).token = Some((6, "token-6".to_string()));
            clicked(&book, 7);
        }

        #[test]
        fn a_newer_notice_replaces_the_one_about_the_same_chat() {
            let mut book = Book::default();
            book.insert(1, shown("a", |_| ()));
            book.insert(2, shown("b", |_| ()));
            book.insert(3, shown("a", |_| ()));
            assert_eq!(book.number_of("a"), Some(3));
            assert_eq!(book.shown.len(), 2);
        }

        #[test]
        fn old_notices_are_forgotten() {
            let mut book = Book::default();
            for id in 1..=60 {
                book.insert(id, shown(&id.to_string(), |_| ()));
            }
            assert_eq!(book.shown.len(), REMEMBERED);
            assert_eq!(book.number_of("10"), None);
            assert_eq!(book.number_of("60"), Some(60));
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::process::Stdio;

    use super::{Notice, OnClick};

    #[derive(Default)]
    pub struct Notifier;

    /// Quoted for AppleScript, where only these two characters are special.
    fn quoted(value: &str) -> String {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    }

    impl Notifier {
        pub async fn show(&self, notice: Notice, _on_click: OnClick) -> Result<(), String> {
            let script = format!(
                "display notification {} with title {}",
                quoted(&notice.body),
                quoted(&notice.title)
            );
            let status = tokio::process::Command::new("/usr/bin/osascript")
                .args(["-e", &script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map_err(|error| format!("Could not show a notification: {error}"))?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("Could not show a notification: {status}"))
            }
        }
    }
}

#[cfg(windows)]
mod windows_toast {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, PoisonError};

    use windows::core::{Error, IInspectable, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    use super::{Notice, OnClick};

    /// `identifier` in `tauri.conf.json`, which the installer puts on the Start
    /// menu entry.
    const APP_ID: &str = "com.littlemonkey.app";

    /// The longest tag Windows accepts.
    const MAX_TAG_CHARS: usize = 64;

    #[derive(Default)]
    pub struct Notifier {
        /// Kept because the click handler goes away with its toast. One per
        /// key, so this grows no further than the number of chats.
        shown: Arc<Mutex<HashMap<String, ToastNotification>>>,
    }

    fn toast(notice: &Notice, on_click: OnClick) -> Result<ToastNotification, Error> {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(
            "<toast><visual><binding template=\"ToastGeneric\"><text/><text/></binding></visual></toast>",
        ))?;
        let lines = document.GetElementsByTagName(&HSTRING::from("text"))?;
        for (index, text) in [(0, &notice.title), (1, &notice.body)] {
            // Added as text nodes, so nothing in them is read as markup.
            lines
                .Item(index)?
                .AppendChild(&document.CreateTextNode(&HSTRING::from(text.as_str()))?)?;
        }
        let toast = ToastNotification::CreateToastNotification(&document)?;
        let tag: String = notice.key.chars().take(MAX_TAG_CHARS).collect();
        toast.SetTag(&HSTRING::from(tag))?;
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, _| {
                on_click(None);
                Ok(())
            },
        ))?;
        Ok(toast)
    }

    impl Notifier {
        pub async fn show(&self, notice: Notice, on_click: OnClick) -> Result<(), String> {
            let shown = self.shown.clone();
            tokio::task::spawn_blocking(move || {
                let toast = toast(&notice, on_click)?;
                ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?
                    .Show(&toast)?;
                shown
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(notice.key, toast);
                Ok(())
            })
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error: Error| format!("Could not show a notification: {error}"))
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported {
    use super::{Notice, OnClick};

    #[derive(Default)]
    pub struct Notifier;

    impl Notifier {
        pub async fn show(&self, _notice: Notice, _on_click: OnClick) -> Result<(), String> {
            Err("Notifications are not supported on this system".to_string())
        }
    }
}
