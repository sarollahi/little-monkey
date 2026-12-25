//! Asks the operating system not to put an idle computer to sleep.
//!
//! One [`SleepBlocker`] is one request. It lasts until it is released, and on
//! every platform the system drops it by itself when this process ends, so a
//! crash can never leave a computer that no longer sleeps:
//!
//! - **Linux:** the desktop's own D-Bus service, which ties the request to the
//!   connection it was made on. See [`linux`] for the order services are tried.
//! - **macOS:** `caffeinate -w <our pid>`, which exits when that pid does.
//! - **Windows:** `SetThreadExecutionState`, which ends with its thread.
//!
//! Only sleep caused by *inactivity* is held off. The display may still turn
//! off, and closing the lid or choosing Sleep works as before: someone who asks
//! the computer to sleep must not be overruled by an app in the background.
//!
//! Deliberately free of Tauri and of this app's state, so it can be compiled
//! and run by itself. [`crate::keep_awake`] decides *when* to hold one.

/// A held request to stay awake.
pub struct SleepBlocker {
    inner: platform::Blocker,
}

impl SleepBlocker {
    /// `reason` is shown by system tools that list what keeps a computer awake.
    pub async fn acquire(reason: &str) -> Result<Self, String> {
        platform::Blocker::acquire(reason)
            .await
            .map(|inner| SleepBlocker { inner })
    }

    /// Whether the system still honours the request. It can be lost without us
    /// letting go, for example when the desktop's power service restarts.
    pub async fn is_held(&mut self) -> bool {
        self.inner.is_held().await
    }

    pub async fn release(self) {
        self.inner.release().await;
    }
}

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use unsupported as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(target_os = "linux")]
mod linux {
    use zbus::fdo::DBusProxy;
    use zbus::names::BusName;
    use zbus::zvariant::OwnedFd;
    use zbus::{Connection, Proxy};

    const APP_NAME: &str = "Little Monkey";

    /// "Inhibit suspending the session or computer", from gnome-session's
    /// `GsmInhibitorFlag`. The neighbouring flag 8 marks the session as never
    /// idle, which would also keep the display on.
    const GNOME_INHIBIT_SUSPEND: u32 = 4;

    /// Where a request can be made, best first.
    ///
    /// The two desktop services come first because the desktop is what suspends
    /// an idle computer there, and each has a request that covers exactly that.
    /// logind is the answer for sessions with neither, such as a bare window
    /// manager. Only its `idle` lock is taken: its `sleep` lock would also
    /// refuse a suspend that the user asked for.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Service {
        GnomeSession,
        PowerManagement,
        Logind,
    }

    impl Service {
        const ALL: [Service; 3] = [
            Service::GnomeSession,
            Service::PowerManagement,
            Service::Logind,
        ];

        fn bus_name(self) -> &'static str {
            match self {
                Service::GnomeSession => "org.gnome.SessionManager",
                Service::PowerManagement => "org.freedesktop.PowerManagement",
                Service::Logind => "org.freedesktop.login1",
            }
        }

        fn path(self) -> &'static str {
            match self {
                Service::GnomeSession => "/org/gnome/SessionManager",
                Service::PowerManagement => "/org/freedesktop/PowerManagement/Inhibit",
                Service::Logind => "/org/freedesktop/login1",
            }
        }

        fn interface(self) -> &'static str {
            match self {
                Service::GnomeSession => "org.gnome.SessionManager",
                Service::PowerManagement => "org.freedesktop.PowerManagement.Inhibit",
                Service::Logind => "org.freedesktop.login1.Manager",
            }
        }

        async fn connect(self) -> zbus::Result<Connection> {
            match self {
                Service::Logind => Connection::system().await,
                Service::GnomeSession | Service::PowerManagement => Connection::session().await,
            }
        }

        async fn proxy(self, connection: &Connection) -> zbus::Result<Proxy<'static>> {
            Proxy::new(connection, self.bus_name(), self.path(), self.interface()).await
        }
    }

    /// What the service handed back, which is also what ends the request.
    enum Grant {
        Cookie(u32),
        /// logind holds the lock for as long as this descriptor is open.
        Lock(#[allow(dead_code)] OwnedFd),
    }

    pub struct Blocker {
        service: Service,
        /// Kept open for the whole request: both desktop services drop a
        /// request when the connection that made it goes away.
        connection: Connection,
        /// The service's unique bus name when it accepted. A different owner
        /// later means a restarted service that knows nothing of the request.
        owner: String,
        grant: Grant,
    }

    async fn owner_of(connection: &Connection, service: Service) -> zbus::Result<String> {
        let bus = DBusProxy::new(connection).await?;
        let name = BusName::try_from(service.bus_name())?;
        Ok(bus.get_name_owner(name).await?.to_string())
    }

    async fn request(service: Service, reason: &str) -> zbus::Result<Blocker> {
        let connection = service.connect().await?;
        // Asked before the call, because calling a name nobody owns makes the
        // bus try to start a service that the running desktop does not use.
        let owner = owner_of(&connection, service).await?;
        let proxy = service.proxy(&connection).await?;
        let grant = match service {
            Service::GnomeSession => Grant::Cookie(
                proxy
                    // No window to name: 0 is the documented "none".
                    .call("Inhibit", &(APP_NAME, 0_u32, reason, GNOME_INHIBIT_SUSPEND))
                    .await?,
            ),
            Service::PowerManagement => {
                Grant::Cookie(proxy.call("Inhibit", &(APP_NAME, reason)).await?)
            }
            Service::Logind => Grant::Lock(
                proxy
                    .call("Inhibit", &("idle", APP_NAME, reason, "block"))
                    .await?,
            ),
        };
        Ok(Blocker {
            service,
            connection,
            owner,
            grant,
        })
    }

    impl Blocker {
        pub async fn acquire(reason: &str) -> Result<Self, String> {
            let mut failures = Vec::new();
            for service in Service::ALL {
                match request(service, reason).await {
                    Ok(blocker) => return Ok(blocker),
                    Err(error) => failures.push(format!("{}: {error}", service.bus_name())),
                }
            }
            Err(format!(
                "No service on this desktop accepted the request to stay awake ({})",
                failures.join("; ")
            ))
        }

        pub async fn is_held(&mut self) -> bool {
            owner_of(&self.connection, self.service)
                .await
                .is_ok_and(|owner| owner == self.owner)
        }

        pub async fn release(self) {
            let method = match self.service {
                Service::GnomeSession => "Uninhibit",
                Service::PowerManagement => "UnInhibit",
                // Dropping the descriptor below is the release.
                Service::Logind => return,
            };
            if let Grant::Cookie(cookie) = self.grant {
                // Best effort: closing the connection right after ends the
                // request as well.
                if let Ok(proxy) = self.service.proxy(&self.connection).await {
                    let _: zbus::Result<()> = proxy.call(method, &(cookie,)).await;
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::process::{Child, Command, Stdio};

    pub struct Blocker {
        child: Child,
    }

    impl Blocker {
        /// `-i` holds off idle sleep only, so the display still turns off.
        /// macOS lists the request under `caffeinate`, which takes no reason.
        pub async fn acquire(_reason: &str) -> Result<Self, String> {
            Command::new("/usr/bin/caffeinate")
                .args(["-i", "-w", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(|child| Blocker { child })
                .map_err(|error| format!("Could not start caffeinate: {error}"))
        }

        pub async fn is_held(&mut self) -> bool {
            matches!(self.child.try_wait(), Ok(None))
        }

        pub async fn release(mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
    };

    /// The request belongs to the thread that makes it and ends with it, so it
    /// gets a thread of its own. An async worker thread could make the request
    /// and then be the wrong thread to take it back.
    pub struct Blocker {
        stop: mpsc::Sender<()>,
        thread: JoinHandle<()>,
    }

    impl Blocker {
        pub async fn acquire(_reason: &str) -> Result<Self, String> {
            let (stop, stopped) = mpsc::channel::<()>();
            let (report, accepted) = tokio::sync::oneshot::channel::<bool>();
            let thread = std::thread::Builder::new()
                .name("keep-awake".to_string())
                .spawn(move || {
                    // SAFETY: no pointers; the call only changes this thread's
                    // own power request.
                    let previous =
                        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                    let _ = report.send(previous != 0);
                    if previous == 0 {
                        return;
                    }
                    // Also returns when the sender is dropped without a stop.
                    let _ = stopped.recv();
                    // SAFETY: as above.
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                })
                .map_err(|error| format!("Could not start the keep-awake thread: {error}"))?;
            match accepted.await {
                Ok(true) => Ok(Blocker { stop, thread }),
                _ => Err("Windows refused the request to stay awake".to_string()),
            }
        }

        pub async fn is_held(&mut self) -> bool {
            !self.thread.is_finished()
        }

        pub async fn release(self) {
            let _ = self.stop.send(());
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported {
    pub struct Blocker;

    impl Blocker {
        pub async fn acquire(_reason: &str) -> Result<Self, String> {
            Err("Keeping the computer awake is not supported on this system".to_string())
        }

        pub async fn is_held(&mut self) -> bool {
            false
        }

        pub async fn release(self) {}
    }
}
