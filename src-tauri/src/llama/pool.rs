//! Only the selected process lives in AppState::llama. Keep other chat
//! processes on their original ports so existing streams can finish.
//! The models that chats have chosen for themselves run here too.
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

const GIB: u64 = 1 << 30;
const KEEP_ALIVE: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct ChatPool {
    // Serialize the entire switch, including the async readiness checks.
    pub(super) gate: tokio::sync::Mutex<()>,
    started: AtomicBool,
    monitoring: AtomicBool,
    parked: Mutex<Vec<Parked>>,
    /// A chat's model while it loads. Here, so that quitting ends it.
    starting: Mutex<LlamaState>,
    /// The models that running work needs, by window.
    held: Mutex<HashMap<String, HashSet<String>>>,
}

struct Parked {
    server: LlamaState,
    since: Instant,
}

#[derive(PartialEq, Eq)]
pub(super) struct Launch {
    args: Vec<String>,
    files: Vec<(u64, std::time::SystemTime)>,
}

impl Launch {
    // The port and alias belong to the child, not the selection. Compare
    // everything else, including context, GPU split and vision.
    pub(super) fn new(args: Vec<String>, files: &[&str]) -> Option<Self> {
        let files = files
            .iter()
            .map(|path| {
                let metadata = std::fs::metadata(path).ok()?;
                Some((metadata.len(), metadata.modified().ok()?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { args, files })
    }

    fn is_of(&self, files: &[&str]) -> bool {
        Self::new(Vec::new(), files).is_some_and(|now| now.files == self.files)
    }
}

pub(super) fn is_running(server: &mut LlamaState) -> bool {
    server
        .process
        .as_mut()
        .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
}

fn fits(total: u64, free: u64, vram: Option<u64>, incoming: u64) -> bool {
    // Available RAM already reflects resident processes. Do not add VRAM
    // to RAM (in particular, a Mac may be reporting the same memory twice).
    let reserve = (total / 8).max(2 * GIB);
    let host_needed = if let Some(bytes) = vram {
        // With dedicated offload, keep host staging space as well. If the
        // device is short, evict before asking the engine to spill to CPU.
        if bytes < incoming.saturating_add(GIB / 2) {
            return false;
        }
        incoming.min(2 * GIB)
    } else {
        incoming
    };
    total > 0 && free >= host_needed.saturating_add(reserve)
}

pub(super) fn estimate(model: &str, projector: Option<&str>, ctx: u32) -> u64 {
    // Weights, scratch space and a KV allowance. This is a conservative
    // admission estimate, not a reservation by the inference engine.
    std::iter::once(model)
        .chain(projector)
        .fold(GIB / 2 + u64::from(ctx) * 128 * 1024, |sum, path| {
            sum.saturating_add(std::fs::metadata(path).map_or(u64::MAX, |m| m.len()))
        })
}

fn slots_idle(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Vec<serde_json::Value>>(bytes).is_ok_and(|slots| {
        !slots.is_empty() && slots.iter().all(|slot| slot["is_processing"] == false)
    })
}

pub(super) async fn idle(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/slots");
    let Ok(client) = crate::server::bounded_loopback_client() else {
        return false;
    };
    bounded_response(&client, &url)
        .await
        .is_some_and(|body| slots_idle(&body))
}

pub(super) fn terminate(mut server: LlamaState) {
    if let Some(mut child) = server.process.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl ChatPool {
    pub(super) fn first_start(&self) -> bool {
        !self.started.swap(true, Ordering::Relaxed)
    }

    pub(super) fn has_candidate(&self, path: &str) -> bool {
        self.entries()
            .iter()
            .any(|entry| entry.server.model_path.as_deref() == Some(path))
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Vec<Parked>> {
        self.parked.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn records(&self) -> Vec<String> {
        self.entries()
            .iter()
            .filter_map(|entry| entry.server.pid_record.clone())
            .collect()
    }

    pub(super) fn clear(&self) {
        for entry in self.entries().drain(..) {
            terminate(entry.server);
        }
        terminate(std::mem::take(
            &mut *self.starting().lock().unwrap_or_else(|e| e.into_inner()),
        ));
    }

    pub(super) fn starting(&self) -> &Mutex<LlamaState> {
        &self.starting
    }

    /// Takes over the server that was just started for a chat.
    pub(super) fn add_started(&self, app: &AppHandle) -> ServedChatModel {
        let server =
            std::mem::take(&mut *self.starting().lock().unwrap_or_else(|e| e.into_inner()));
        let served = ServedChatModel::of(&server);
        self.keep(server);
        self.watch(app);
        served
    }

    fn keep(&self, server: LlamaState) {
        self.entries().push(Parked {
            server,
            since: Instant::now(),
        });
    }

    /// A server that runs with these very files, used once more.
    pub(super) fn serve_again(&self, path: &str, files: &[&str]) -> Option<ServedChatModel> {
        self.entries().iter_mut().find_map(|entry| {
            let same = entry.server.model_path.as_deref() == Some(path)
                && entry.server.launch.as_ref()?.is_of(files)
                && is_running(&mut entry.server);
            same.then(|| {
                entry.since = Instant::now();
                ServedChatModel::of(&entry.server)
            })
        })
    }

    pub(super) fn port_of(&self, path: &str) -> Option<u16> {
        self.entries().iter_mut().rev().find_map(|entry| {
            let serves = entry.server.model_path.as_deref() == Some(path);
            (serves && is_running(&mut entry.server)).then_some(entry.server.port)
        })
    }

    /// Replaces what the window `label` needs. A window that is gone needs nothing.
    pub(crate) fn hold(&self, label: &str, paths: Vec<String>, is_open: impl Fn(&str) -> bool) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let before: HashSet<String> = held.values().flatten().cloned().collect();
        held.retain(|window, _| is_open(window));
        held.insert(label.to_string(), paths.into_iter().collect());
        for entry in self.entries().iter_mut() {
            let path = entry.server.model_path.as_deref().unwrap_or_default();
            // Its idle time begins now, not when the work began.
            if before.contains(path) && !held.values().any(|paths| paths.contains(path)) {
                entry.since = Instant::now();
            }
        }
    }

    pub(crate) fn is_held(&self, path: &str) -> bool {
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        held.values().any(|paths| paths.contains(path))
    }

    pub(super) async fn take_ready(&self, key: &Launch) -> Option<LlamaState> {
        let (index, port, alias) = {
            let entries = self.entries();
            let index = entries
                .iter()
                .position(|p| p.server.launch.as_ref() == Some(key))?;
            let server = &entries[index].server;
            (index, server.port, server.alias.clone()?)
        };
        let client = crate::server::bounded_loopback_client().ok()?;
        if !server_reports_alias(&client, port, &alias).await {
            return None;
        }
        let mut entries = self.entries();
        let child = entries.get_mut(index)?.server.process.as_mut()?;
        if child.try_wait().ok()?.is_some() {
            entries.remove(index);
            return None;
        }
        Some(entries.remove(index).server)
    }

    pub(super) fn park(&self, app: &AppHandle, state: &AppState, replacement: LlamaState) {
        let previous = {
            let mut selected = state.llama.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *selected, replacement)
        };
        if previous.status != "ready" || previous.process.is_none() {
            terminate(previous);
            return;
        }
        self.keep(previous);
        self.watch(app);
    }

    fn watch(&self, app: &AppHandle) {
        if !self.monitoring.swap(true, Ordering::Relaxed) {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(POLL).await;
                    let state = app.state::<AppState>();
                    let pool = &state.chat_pool;
                    let _gate = pool.gate.lock().await;
                    if pool.entries().is_empty() {
                        pool.monitoring.store(false, Ordering::Relaxed);
                        break;
                    }
                    let count = pool.entries().len();
                    let vram = current_vram(&app).await;
                    crate::run_scope::scoped(
                        crate::run_scope::RunScope::Unattributed(
                            crate::run_scope::Unattributed::Scheduled,
                        ),
                        pool.trim(Some(&app), 0, vram, None, 0),
                    )
                    .await;
                    if pool.entries().len() != count {
                        record_chat_servers(&app, &state);
                    }
                    if pool.entries().is_empty() {
                        pool.monitoring.store(false, Ordering::Relaxed);
                        break;
                    }
                }
            });
        }
    }

    /// Whether `incoming` bytes fit now. `beside` is what the selected model
    /// takes if it stays loaded, or 0. With no other model left, a load is
    /// always tried.
    // Oldest first. A busy server can have a stream pinned to its port
    // even after the picker moved to a different model.
    pub(super) async fn trim(
        &self,
        app: Option<&AppHandle>,
        incoming: u64,
        mut vram: Option<u64>,
        replacing: Option<&str>,
        beside: u64,
    ) -> bool {
        let mut index = 0;
        loop {
            // The OS may count mapped weight pages as reclaimable. Bound
            // the combined CPU working set as well as checking live pressure.
            let enough = crate::system::system_memory_info().is_ok_and(|m| {
                let mut free = m.available_bytes;
                if vram.is_none() && incoming > 0 {
                    let others = m.total_bytes.saturating_sub(beside);
                    let budget = self.entries().iter().fold(others, |remaining, p| {
                        remaining.saturating_sub(p.server.estimated_bytes)
                    });
                    free = free.min(budget);
                }
                fits(m.total_bytes, free, vram, incoming)
            });
            let (port, path, expired, incompatible) = {
                let mut entries = self.entries();
                let Some(entry) = entries.get_mut(index) else {
                    return enough || (entries.is_empty() && beside == 0);
                };
                if entry
                    .server
                    .process
                    .as_mut()
                    .is_none_or(|c| matches!(c.try_wait(), Ok(Some(_))))
                {
                    entries.remove(index);
                    continue;
                }
                (
                    entry.server.port,
                    entry.server.model_path.clone().unwrap_or_default(),
                    entry.since.elapsed() >= KEEP_ALIVE,
                    entry.server.launch.is_none()
                        || (replacing.is_some() && replacing == entry.server.model_path.as_deref()),
                )
            };
            let unload = (!enough || expired || incompatible) && !self.is_held(&path);
            if unload && idle(port).await {
                {
                    let mut entries = self.entries();
                    if entries.get(index).is_some_and(|p| p.server.port == port) {
                        terminate(entries.remove(index).server);
                    }
                }
                if let (Some(_), Some(app)) = (vram, app) {
                    if beside > 0 || !self.entries().is_empty() {
                        vram = current_vram(app).await;
                    }
                }
            } else {
                index += 1;
            }
        }
    }
}

pub(super) async fn current_vram(app: &AppHandle) -> Option<u64> {
    let cards = crate::graphics_cards::placement_for_start(app.path().resource_dir().ok()).await;
    cards
        .as_ref()
        .map(|c| free_vram(c.as_ref()))
        .unwrap_or(Some(0))
}

pub(super) fn free_vram(cards: Option<&crate::graphics_cards::CardPlacement>) -> Option<u64> {
    cards?.cards.iter().map(|c| c.free_memory_bytes).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuse_requires_matching_settings_and_unchanged_files() {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let file = path.to_str().unwrap();
        let launch = |ctx: &str| Launch::new(vec!["-c".into(), ctx.into()], &[file]);
        assert!(launch("4096").is_none());
        std::fs::write(&path, "weights").unwrap();
        let first = launch("4096");
        assert!(first.is_some() && first == launch("4096"));
        assert!(first != launch("8192"));
        std::fs::write(&path, "updated weights").unwrap();
        assert!(first != launch("4096"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn memory_reserves_and_pressure() {
        assert!(fits(16 * GIB, 9 * GIB, None, 6 * GIB));
        assert!(!fits(16 * GIB, 7 * GIB, None, 6 * GIB));
        assert!(!fits(16 * GIB, 10 * GIB, Some(4 * GIB), 6 * GIB));
        assert!(fits(16 * GIB, 5 * GIB, Some(8 * GIB), 6 * GIB));
        assert!(!fits(16 * GIB, GIB, None, 0));
        assert!(!fits(0, 0, None, 0));
    }
    #[test]
    fn only_explicitly_idle_slots_can_be_evicted() {
        assert!(slots_idle(br#"[{"is_processing":false}]"#));
        for body in [
            r#"[{"is_processing":true},{"is_processing":false}]"#,
            "[]",
            "[{}]",
            "broken",
        ] {
            assert!(!slots_idle(body.as_bytes()));
        }
    }

    /// A process that stays, and a port that says it is doing nothing.
    #[cfg(unix)]
    fn loaded(path: &str) -> LlamaState {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let _ = stream.read(&mut [0; 2048]);
                let body = r#"[{"is_processing":false}]"#;
                let _ = std::io::Write::write_all(
                    &mut stream,
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        LlamaState {
            process: Some(Command::new("sleep").arg("60").spawn().unwrap()),
            port,
            model_path: Some(path.into()),
            status: "ready".into(),
            launch: Launch::new(Vec::new(), &[]),
            ..Default::default()
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_model_that_an_answer_needs_is_never_unloaded_for_another() {
        let pool = ChatPool::default();
        pool.keep(loaded("/models/a.gguf"));
        pool.keep(loaded("/models/b.gguf"));
        pool.hold("main", vec!["/models/a.gguf".into()], |_| true);

        let everything = u64::MAX / 4;
        assert!(!pool.trim(None, everything, None, None, 0).await);
        assert!(pool.port_of("/models/a.gguf").is_some());
        assert!(pool.port_of("/models/b.gguf").is_none());
        // Not for a new start of the same model either.
        assert!(
            !pool
                .trim(None, everything, None, Some("/models/a.gguf"), 0)
                .await
        );
        assert!(pool.port_of("/models/a.gguf").is_some());

        // The answer has ended.
        pool.hold("main", Vec::new(), |_| true);
        assert!(pool.trim(None, everything, None, None, 0).await);
        assert!(pool.port_of("/models/a.gguf").is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_selected_model_counts_when_there_is_no_room() {
        let pool = ChatPool::default();
        assert!(!pool.trim(None, u64::MAX / 4, None, None, 1).await);
        assert!(pool.trim(None, u64::MAX / 4, None, None, 0).await);
    }

    #[test]
    fn a_window_that_is_gone_needs_no_model() {
        let pool = ChatPool::default();
        pool.hold("main", vec!["/models/a.gguf".into()], |_| true);
        pool.hold("second", vec!["/models/b.gguf".into()], |_| true);
        assert!(pool.is_held("/models/a.gguf") && pool.is_held("/models/b.gguf"));
        pool.hold("main", Vec::new(), |label| label == "main");
        assert!(!pool.is_held("/models/a.gguf") && !pool.is_held("/models/b.gguf"));
    }

    #[cfg(unix)]
    #[test]
    fn a_chat_gets_its_own_model_and_only_with_the_same_files() {
        let folder = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&folder).unwrap();
        let file = |name: &str| {
            let path = folder.join(name);
            std::fs::write(&path, name).unwrap();
            path.to_str().unwrap().to_string()
        };
        let (a, b, adapter) = (file("a.gguf"), file("b.gguf"), file("adapter.gguf"));
        let pool = ChatPool::default();
        for path in [&a, &b] {
            let mut server = loaded(path);
            server.ctx_size = 4_096;
            server.launch = Launch::new(vec!["any".into()], &[path]);
            pool.keep(server);
        }
        let served = pool.serve_again(&a, &[&a]).expect("a is loaded");
        assert_eq!(Some(served.port), pool.port_of(&a));
        assert_ne!(Some(served.port), pool.port_of(&b));
        assert_eq!(served.ctx_size, 4_096);
        assert!(pool.serve_again("/models/c.gguf", &[&a]).is_none());
        assert!(pool.serve_again(&a, &[&a, &adapter]).is_none());
        std::fs::write(&a, "other weights").unwrap();
        assert!(pool.serve_again(&a, &[&a]).is_none());

        // One that crashed serves nobody.
        let _ = pool.entries()[1].server.process.as_mut().unwrap().kill();
        let _ = pool.entries()[1].server.process.as_mut().unwrap().wait();
        assert!(pool.port_of(&b).is_none());
        pool.clear();
        assert!(pool.port_of(&a).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
