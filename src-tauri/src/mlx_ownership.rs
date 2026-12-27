//! Application-wide ownership arbitration for the two MLX service shapes.
//!
//! Studio's video engine and Runtime Hub's chat service use different
//! processes, but they compete for the same large Apple Silicon memory pool.
//! Every transition must therefore serialize the stop/unload step with the
//! start/load step. The guard is intentionally held across active Studio work
//! so a chat request waits for a generation to finish instead of killing its
//! process underneath it.
//!
//! Training an adapter may take hours, so nobody waits for that. It takes the
//! slot only when it is free, and while it has it everybody else is told so.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, Notify, OwnedMutexGuard};

#[derive(Clone, Default)]
pub struct MlxOwnershipCoordinator {
    transition: Arc<Mutex<()>>,
    training: Arc<AtomicBool>,
    training_started: Arc<Notify>,
}

/// The slot for the whole of a training run.
pub struct TrainingLease {
    training: Arc<AtomicBool>,
    _owner: OwnedMutexGuard<()>,
}

impl Drop for TrainingLease {
    fn drop(&mut self) {
        // Before the slot is given back, so that whoever gets it next does not
        // still read that a run has it.
        self.training.store(false, Ordering::SeqCst);
    }
}

pub const TRAINING_HAS_THE_MEMORY: &str = "An adapter is being trained, and that needs the \
     graphics memory. Wait until the run is done, or cancel it in Runtime Hub → Training.";

impl MlxOwnershipCoordinator {
    /// Waits for the sole MLX owner transition slot. An error while an adapter
    /// is being trained.
    pub async fn acquire(&self) -> Result<OwnedMutexGuard<()>, String> {
        // Made before the flag is read: a run that starts in between still
        // wakes this up.
        let training_started = self.training_started.notified();
        if self.training.load(Ordering::SeqCst) {
            return Err(TRAINING_HAS_THE_MEMORY.to_string());
        }
        tokio::select! {
            owner = Arc::clone(&self.transition).lock_owned() => Ok(owner),
            () = training_started => Err(TRAINING_HAS_THE_MEMORY.to_string()),
        }
    }

    /// For what is started without the slot and still competes for the memory.
    pub fn refuse_during_training(&self) -> Result<(), String> {
        match self.training.load(Ordering::SeqCst) {
            true => Err(TRAINING_HAS_THE_MEMORY.to_string()),
            false => Ok(()),
        }
    }

    /// `None` while anything else has the slot.
    pub fn try_acquire_for_training(&self) -> Option<TrainingLease> {
        let owner = Arc::clone(&self.transition).try_lock_owned().ok()?;
        self.training.store(true, Ordering::SeqCst);
        self.training_started.notify_waiters();
        Some(TrainingLease {
            training: Arc::clone(&self.training),
            _owner: owner,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::MlxOwnershipCoordinator;
    use std::sync::Arc;
    use tokio::sync::{Barrier, Mutex};

    #[derive(Default)]
    struct ResidentState {
        studio: bool,
        chat: bool,
        violations: usize,
    }

    impl ResidentState {
        fn record(&mut self) {
            if self.studio && self.chat {
                self.violations += 1;
            }
        }
    }

    async fn studio_to_video(
        coordinator: MlxOwnershipCoordinator,
        state: Arc<Mutex<ResidentState>>,
        start: Arc<Barrier>,
    ) {
        start.wait().await;
        let _owner = coordinator.acquire().await.unwrap();
        {
            let mut state = state.lock().await;
            state.chat = false;
            state.record();
        }
        tokio::task::yield_now().await;
        let mut state = state.lock().await;
        state.studio = true;
        state.record();
    }

    async fn chat_to_mlx(
        coordinator: MlxOwnershipCoordinator,
        state: Arc<Mutex<ResidentState>>,
        start: Arc<Barrier>,
    ) {
        start.wait().await;
        let _owner = coordinator.acquire().await.unwrap();
        {
            let mut state = state.lock().await;
            state.studio = false;
            state.record();
        }
        tokio::task::yield_now().await;
        let mut state = state.lock().await;
        state.chat = true;
        state.record();
    }

    #[tokio::test]
    async fn concurrent_transitions_never_make_both_processes_resident() {
        let coordinator = MlxOwnershipCoordinator::default();
        let state = Arc::new(Mutex::new(ResidentState {
            studio: true,
            chat: false,
            violations: 0,
        }));
        let start = Arc::new(Barrier::new(3));

        let studio_task = tokio::spawn(studio_to_video(
            coordinator.clone(),
            state.clone(),
            start.clone(),
        ));
        let chat_task = tokio::spawn(chat_to_mlx(coordinator, state.clone(), start.clone()));
        start.wait().await;
        studio_task.await.unwrap();
        chat_task.await.unwrap();

        let state = state.lock().await;
        assert_eq!(state.violations, 0);
        assert_ne!(state.studio, state.chat);
    }

    #[tokio::test]
    async fn a_transition_waits_for_active_studio_work() {
        let coordinator = MlxOwnershipCoordinator::default();
        let active = coordinator.acquire().await.unwrap();
        let waiting = {
            let coordinator = coordinator.clone();
            tokio::spawn(async move {
                let _owner = coordinator.acquire().await.unwrap();
                true
            })
        };

        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        drop(active);
        assert!(waiting.await.unwrap());
    }

    #[tokio::test]
    async fn studio_handoff_waits_for_active_chat_inference() {
        let coordinator = MlxOwnershipCoordinator::default();
        // HTTP/IPC chat inference holds this guard until its complete
        // response, including the streaming case. A Studio transition must
        // therefore wait instead of unloading the chat process underneath it.
        let active_chat = coordinator.acquire().await.unwrap();
        let studio_handoff = {
            let coordinator = coordinator.clone();
            tokio::spawn(async move {
                let _owner = coordinator.acquire().await.unwrap();
                true
            })
        };

        tokio::task::yield_now().await;
        assert!(!studio_handoff.is_finished());
        drop(active_chat);
        assert!(studio_handoff.await.unwrap());
    }

    #[tokio::test]
    async fn nobody_waits_for_a_training_run() {
        let coordinator = MlxOwnershipCoordinator::default();
        let busy = coordinator.acquire().await.unwrap();
        assert!(coordinator.try_acquire_for_training().is_none());
        drop(busy);

        let lease = coordinator.try_acquire_for_training().unwrap();
        assert!(coordinator.try_acquire_for_training().is_none());
        assert!(coordinator.acquire().await.is_err());
        drop(lease);
        assert!(coordinator.acquire().await.is_ok());
    }

    /// The narrow case: the flag was still down when it was read.
    #[tokio::test]
    async fn a_request_that_just_missed_the_start_of_a_run_is_told_as_well() {
        let coordinator = MlxOwnershipCoordinator::default();
        let mut request = std::pin::pin!(async {
            let started = coordinator.training_started.notified();
            assert!(!coordinator.training.load(std::sync::atomic::Ordering::SeqCst));
            let lease = coordinator.try_acquire_for_training();
            tokio::select! {
                _ = Arc::clone(&coordinator.transition).lock_owned() => panic!("got the slot"),
                () = started => drop(lease),
            }
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), &mut request)
            .await
            .unwrap();
    }
}
