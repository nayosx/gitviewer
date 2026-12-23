use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};

use crate::git::executor::CancelToken;

pub const MAX_CONCURRENT_READS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadSlot {
    RepoLoad,
    TextSearch,
    HistoryLoad,
    CommitDetail,
    CommitDiffLoad,
    StashList,
    BranchList,
    GraphLoad,
    FilePreview,
    ConflictLoad,
    RollbackRemoteCheck,
}

/// Lightweight semaphore limiting concurrent background read tasks without idle worker threads.
#[derive(Clone, Debug)]
pub struct ConcurrencyGate {
    state: Arc<(Mutex<usize>, Condvar)>,
    limit: usize,
}

impl ConcurrencyGate {
    pub fn new(limit: usize) -> Self {
        Self {
            state: Arc::new((Mutex::new(0), Condvar::new())),
            limit: limit.max(1),
        }
    }

    pub fn acquire(&self) -> ReadPermit {
        let (lock, cv) = &*self.state;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= self.limit {
            active = cv.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active += 1;
        ReadPermit {
            state: self.state.clone(),
        }
    }
}

pub struct ReadPermit {
    state: Arc<(Mutex<usize>, Condvar)>,
}

impl Drop for ReadPermit {
    fn drop(&mut self) {
        let (lock, cv) = &*self.state;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        cv.notify_one();
    }
}

#[derive(Clone, Debug)]
struct ActiveRead {
    task_id: u64,
    #[allow(dead_code)]
    project_id: i64,
    cancel: CancelToken,
}

#[derive(Clone, Debug)]
struct ActiveAction {
    task_id: u64,
    label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRepoLoad {
    pub project_id: i64,
    pub path: String,
    pub ignore_whitespace: bool,
}

#[derive(Clone, Debug)]
pub enum RepoLoadDecision {
    SpawnNow { task_id: u64, cancel: CancelToken },
    Coalesced,
}

/// Coordinates background read cancellation, reload coalescing, unique task IDs,
/// and per-project mutating action tracking without background daemon threads.
pub struct TaskCoordinator {
    next_id: u64,
    read_slots: HashMap<ReadSlot, ActiveRead>,
    active_repo_load_opts: Option<(i64, bool)>,
    pending_repo_load: Option<PendingRepoLoad>,
    active_actions: HashMap<i64, ActiveAction>,
    read_gate: ConcurrencyGate,
}

impl Default for TaskCoordinator {
    fn default() -> Self {
        Self::new(MAX_CONCURRENT_READS)
    }
}

impl TaskCoordinator {
    pub fn new(max_concurrent_reads: usize) -> Self {
        Self {
            next_id: 1,
            read_slots: HashMap::new(),
            active_repo_load_opts: None,
            pending_repo_load: None,
            active_actions: HashMap::new(),
            read_gate: ConcurrencyGate::new(max_concurrent_reads),
        }
    }

    pub fn read_gate(&self) -> ConcurrencyGate {
        self.read_gate.clone()
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    pub fn begin_read(&mut self, slot: ReadSlot, project_id: i64) -> (u64, CancelToken) {
        if let Some(prev) = self.read_slots.remove(&slot) {
            prev.cancel.cancel();
        }
        let task_id = self.alloc_id();
        let cancel = CancelToken::new();
        self.read_slots.insert(
            slot,
            ActiveRead {
                task_id,
                project_id,
                cancel: cancel.clone(),
            },
        );
        (task_id, cancel)
    }

    pub fn is_read_current(
        &self,
        slot: ReadSlot,
        task_id: u64,
        current_project_id: Option<i64>,
        result_project_id: i64,
    ) -> bool {
        if current_project_id != Some(result_project_id) {
            return false;
        }
        self.read_slots
            .get(&slot)
            .is_some_and(|active| active.task_id == task_id)
    }

    pub fn complete_read(&mut self, slot: ReadSlot, task_id: u64) {
        if self
            .read_slots
            .get(&slot)
            .is_some_and(|active| active.task_id == task_id)
        {
            self.read_slots.remove(&slot);
        }
    }

    pub fn cancel_slot(&mut self, slot: ReadSlot) {
        if let Some(prev) = self.read_slots.remove(&slot) {
            prev.cancel.cancel();
        }
        if slot == ReadSlot::RepoLoad {
            self.active_repo_load_opts = None;
            self.pending_repo_load = None;
        }
    }

    /// Cancels all in-flight read tasks (e.g., when switching repositories).
    /// Mutating write actions are intentionally NOT cancelled.
    pub fn cancel_all_reads(&mut self) {
        for (_, active) in self.read_slots.drain() {
            active.cancel.cancel();
        }
        self.active_repo_load_opts = None;
        self.pending_repo_load = None;
    }

    /// Requests a repository load, coalescing duplicate reloads for the same
    /// `(project_id, ignore_whitespace)` while one is already in flight.
    pub fn request_repo_load(
        &mut self,
        project_id: i64,
        path: String,
        ignore_whitespace: bool,
    ) -> RepoLoadDecision {
        if let Some((active_pid, active_ws)) = self.active_repo_load_opts
            && active_pid == project_id
            && active_ws == ignore_whitespace
            && self.read_slots.contains_key(&ReadSlot::RepoLoad)
        {
            self.pending_repo_load = Some(PendingRepoLoad {
                project_id,
                path,
                ignore_whitespace,
            });
            return RepoLoadDecision::Coalesced;
        }

        self.pending_repo_load = None;
        let (task_id, cancel) = self.begin_read(ReadSlot::RepoLoad, project_id);
        self.active_repo_load_opts = Some((project_id, ignore_whitespace));
        RepoLoadDecision::SpawnNow { task_id, cancel }
    }

    /// Marks a repo load complete. If it was the active load and another reload was coalesced
    /// while it ran, returns the pending reload so the caller can dispatch it once.
    pub fn finish_repo_load(&mut self, task_id: u64) -> Option<PendingRepoLoad> {
        let is_active = self
            .read_slots
            .get(&ReadSlot::RepoLoad)
            .is_some_and(|a| a.task_id == task_id);
        if !is_active {
            return None;
        }
        self.read_slots.remove(&ReadSlot::RepoLoad);
        self.active_repo_load_opts = None;
        self.pending_repo_load.take()
    }

    /// Registers an exclusive mutating action for `project_id`.
    /// Returns `None` if that project already has a mutating action in flight.
    pub fn begin_action(&mut self, project_id: i64, label: impl Into<String>) -> Option<u64> {
        if self.active_actions.contains_key(&project_id) {
            return None;
        }
        let task_id = self.alloc_id();
        self.active_actions.insert(
            project_id,
            ActiveAction {
                task_id,
                label: label.into(),
            },
        );
        Some(task_id)
    }

    /// Completes a mutating action only if `(project_id, task_id)` matches the currently active
    /// action for that project. Returns `true` when it matched and cleared the slot.
    pub fn complete_action(&mut self, project_id: i64, task_id: u64) -> bool {
        if self
            .active_actions
            .get(&project_id)
            .is_some_and(|a| a.task_id == task_id)
        {
            self.active_actions.remove(&project_id);
            true
        } else {
            false
        }
    }

    pub fn is_project_busy(&self, project_id: Option<i64>) -> bool {
        project_id.is_some_and(|pid| self.active_actions.contains_key(&pid))
    }

    pub fn project_action_label(&self, project_id: Option<i64>) -> Option<&str> {
        project_id.and_then(|pid| self.active_actions.get(&pid).map(|a| a.label.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_action_cannot_clear_newer_or_other_project_action() {
        let mut coord = TaskCoordinator::default();
        let a1 = coord.begin_action(1, "push A").expect("action A");
        assert!(coord.is_project_busy(Some(1)));
        assert!(!coord.is_project_busy(Some(2)));
        assert!(coord.begin_action(1, "stage A").is_none());

        // Switching to project 2 allows project 2 actions independently
        let b1 = coord.begin_action(2, "commit B").expect("action B");
        assert!(coord.is_project_busy(Some(2)));
        assert_eq!(coord.project_action_label(Some(2)), Some("commit B"));

        // Wrong task_id for project 2 must NOT clear project 2
        assert!(!coord.complete_action(2, a1));
        assert!(coord.is_project_busy(Some(2)));

        // Project A finishing clears ONLY project A
        assert!(coord.complete_action(1, a1));
        assert!(!coord.is_project_busy(Some(1)));
        assert!(coord.is_project_busy(Some(2)));

        // Late duplicate completion for A is ignored
        assert!(!coord.complete_action(1, a1));
        assert!(coord.is_project_busy(Some(2)));

        assert!(coord.complete_action(2, b1));
        assert!(!coord.is_project_busy(Some(2)));
    }

    #[test]
    fn repo_load_coalesces_duplicates_and_cancels_on_project_switch() {
        let mut coord = TaskCoordinator::default();
        let (id1, cancel1) = match coord.request_repo_load(1, "/repoA".into(), false) {
            RepoLoadDecision::SpawnNow { task_id, cancel } => (task_id, cancel),
            RepoLoadDecision::Coalesced => panic!("expected SpawnNow"),
        };

        // Two repeated reloads for same repo/opts coalesce into a single pending reload
        assert!(matches!(
            coord.request_repo_load(1, "/repoA".into(), false),
            RepoLoadDecision::Coalesced
        ));
        assert!(matches!(
            coord.request_repo_load(1, "/repoA".into(), false),
            RepoLoadDecision::Coalesced
        ));
        assert!(!cancel1.is_cancelled());

        let pending = coord.finish_repo_load(id1).expect("pending coalesced load");
        assert_eq!(pending.project_id, 1);

        // New load for A, then switch to B cancels A
        let (id2, cancel2) = match coord.request_repo_load(1, "/repoA".into(), false) {
            RepoLoadDecision::SpawnNow { task_id, cancel } => (task_id, cancel),
            RepoLoadDecision::Coalesced => panic!("expected SpawnNow"),
        };
        let (id3, cancel3) = match coord.request_repo_load(2, "/repoB".into(), false) {
            RepoLoadDecision::SpawnNow { task_id, cancel } => (task_id, cancel),
            RepoLoadDecision::Coalesced => panic!("expected SpawnNow"),
        };
        assert!(cancel2.is_cancelled());
        assert!(!cancel3.is_cancelled());
        assert!(!coord.is_read_current(ReadSlot::RepoLoad, id2, Some(2), 1));
        assert!(coord.is_read_current(ReadSlot::RepoLoad, id3, Some(2), 2));
        assert!(coord.finish_repo_load(id2).is_none());
        assert!(coord.finish_repo_load(id3).is_none());
    }

    #[test]
    fn concurrency_gate_respects_limit() {
        let gate = ConcurrencyGate::new(2);
        let p1 = gate.acquire();
        let p2 = gate.acquire();
        let gate_clone = gate.clone();
        let started = Arc::new(Mutex::new(false));
        let started_bg = started.clone();

        let h = std::thread::spawn(move || {
            let _p3 = gate_clone.acquire();
            *started_bg.lock().unwrap() = true;
        });

        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!(!*started.lock().unwrap());
        drop(p1);
        h.join().unwrap();
        assert!(*started.lock().unwrap());
        drop(p2);
    }
}
