//! Only the selected process lives in AppState::llama. Keep other chat
//! processes on their original ports so existing streams can finish.
use super::*;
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

async fn idle(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/slots");
    let Ok(client) = crate::server::bounded_loopback_client() else {
        return false;
    };
    bounded_response(&client, &url)
        .await
        .is_some_and(|body| slots_idle(&body))
}

fn terminate(mut server: LlamaState) {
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
        let mut entries = self.entries();
        entries.push(Parked {
            server: previous,
            since: Instant::now(),
        });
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
                        pool.trim(&app, 0, vram, None),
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

    // Oldest first. A busy server can have a stream pinned to its port
    // even after the picker moved to a different model.
    pub(super) async fn trim(
        &self,
        app: &AppHandle,
        incoming: u64,
        mut vram: Option<u64>,
        replacing: Option<&str>,
    ) -> bool {
        let mut index = 0;
        loop {
            // The OS may count mapped weight pages as reclaimable. Bound
            // the combined CPU working set as well as checking live pressure.
            let enough = crate::system::system_memory_info().is_ok_and(|m| {
                let mut free = m.available_bytes;
                if vram.is_none() && incoming > 0 {
                    let budget = self.entries().iter().fold(m.total_bytes, |remaining, p| {
                        remaining.saturating_sub(p.server.estimated_bytes)
                    });
                    free = free.min(budget);
                }
                fits(m.total_bytes, free, vram, incoming)
            });
            let (port, expired, incompatible) = {
                let mut entries = self.entries();
                let Some(entry) = entries.get_mut(index) else {
                    return enough || entries.is_empty();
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
                    entry.since.elapsed() >= KEEP_ALIVE,
                    entry.server.launch.is_none()
                        || (replacing.is_some() && replacing == entry.server.model_path.as_deref()),
                )
            };
            if (!enough || expired || incompatible) && idle(port).await {
                {
                    let mut entries = self.entries();
                    if entries.get(index).is_some_and(|p| p.server.port == port) {
                        terminate(entries.remove(index).server);
                    }
                }
                if vram.is_some() && !self.entries().is_empty() {
                    vram = current_vram(app).await;
                }
            } else {
                index += 1;
            }
        }
    }
}

async fn current_vram(app: &AppHandle) -> Option<u64> {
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
}
