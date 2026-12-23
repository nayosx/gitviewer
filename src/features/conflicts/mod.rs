pub(crate) mod actions;
pub(crate) mod modals;
pub(crate) mod parser;
pub(crate) mod view;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::features::conflicts::parser::ParsedConflictFile;
use crate::git::paths::FileFingerprint;
use crate::git::{MergeOperationKind, RepoMergeState};

pub(crate) struct FinishMergeModalState {
    pub(crate) operation: MergeOperationKind,
    pub(crate) commit_message: String,
}

pub(crate) struct ConflictLoadResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) rel_path: String,
    pub(crate) parsed: ParsedConflictFile,
}

pub(crate) struct ConflictSaveResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) rel_path: String,
    pub(crate) sent_revision: u64,
    pub(crate) outcome: ConflictSaveOutcome,
}

pub(crate) enum ConflictSaveOutcome {
    Saved {
        staged: bool,
        new_fingerprint: Option<FileFingerprint>,
        toast: String,
    },
    WriteFailed(String),
    ExternalModification {
        message: String,
        current_fingerprint: FileFingerprint,
    },
    StageFailedAfterWrite {
        message: String,
        new_fingerprint: Option<FileFingerprint>,
    },
}

pub(crate) struct ConflictState {
    pub(crate) merge_state: RepoMergeState,
    pub(crate) files_cache: HashMap<String, ParsedConflictFile>,
    pub(crate) selected_file: Option<String>,
    pub(crate) active_idx: usize,
    pub(crate) pending_scroll: Option<usize>,
    pub(crate) expanded_contexts: HashSet<(String, usize)>,
    pub(crate) confirm_abort_merge: bool,
    pub(crate) confirm_finish_merge: Option<FinishMergeModalState>,

    pub(crate) save_tx: Sender<ConflictSaveResult>,
    pub(crate) save_rx: Receiver<ConflictSaveResult>,
    pub(crate) load_tx: Sender<ConflictLoadResult>,
    pub(crate) load_rx: Receiver<ConflictLoadResult>,
    pub(crate) in_flight_loads: HashSet<(i64, String)>,
}

impl ConflictState {
    pub(crate) fn new() -> Self {
        let (save_tx, save_rx) = mpsc::channel();
        let (load_tx, load_rx) = mpsc::channel();
        Self {
            merge_state: RepoMergeState::default(),
            files_cache: HashMap::new(),
            selected_file: None,
            active_idx: 0,
            pending_scroll: None,
            expanded_contexts: HashSet::new(),
            confirm_abort_merge: false,
            confirm_finish_merge: None,
            save_tx,
            save_rx,
            load_tx,
            load_rx,
            in_flight_loads: HashSet::new(),
        }
    }
}
