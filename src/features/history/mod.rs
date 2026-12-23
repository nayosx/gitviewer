pub(crate) mod actions;
pub(crate) mod modals;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::features::changes::parser::FileDiff;
use crate::git::{CommitDetails, LogCommit, ResetMode, StashEntry};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryModalTab {
    Log,
    Stashes,
}

pub(crate) struct CommitDetailState {
    pub(crate) commit: LogCommit,
    pub(crate) details: Option<CommitDetails>,
    pub(crate) diffs: Vec<FileDiff>,
    pub(crate) diff_loaded: bool,
    pub(crate) is_loading_diff: bool,
    pub(crate) diff_error: Option<String>,
    pub(crate) show_diff_preview: bool,
    pub(crate) collapsed: HashMap<(bool, String), bool>,
    pub(crate) expanded: HashSet<(bool, String)>,
    pub(crate) is_loading: bool,
    pub(crate) error: Option<String>,
}

pub(crate) struct RollbackConfirmState {
    pub(crate) commit: LogCommit,
    pub(crate) mode: ResetMode,
    pub(crate) stash_first: bool,
    pub(crate) on_remote: Vec<String>,
}

pub(crate) struct RevertConfirmState {
    pub(crate) commit: LogCommit,
    pub(crate) stash_first: bool,
}

pub(crate) struct CherryPickConfirmState {
    pub(crate) commit: LogCommit,
    pub(crate) stash_first: bool,
}

pub(crate) struct HistoryLoadResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) append: bool,
    pub(crate) commits: Vec<LogCommit>,
    pub(crate) has_more: bool,
    pub(crate) error: Option<String>,
}

pub(crate) struct CommitDetailResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) full_hash: String,
    pub(crate) details: Result<CommitDetails, String>,
}

pub(crate) struct CommitDiffResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) full_hash: String,
    pub(crate) diffs: Result<Vec<FileDiff>, String>,
}

pub(crate) struct StashListResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) stashes: Result<Vec<StashEntry>, String>,
}

pub(crate) struct RollbackRemoteResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) full_hash: String,
    pub(crate) on_remote: Vec<String>,
}

pub(crate) struct HistoryState {
    pub(crate) show_modal: bool,
    pub(crate) tab: HistoryModalTab,
    pub(crate) search: String,
    pub(crate) log_commits: Vec<LogCommit>,
    pub(crate) log_generation: u64,
    pub(crate) cached_filter_key: (u64, String),
    pub(crate) cached_filtered_indices: Vec<usize>,
    pub(crate) log_has_more: bool,
    pub(crate) is_loading_log: bool,
    pub(crate) error: Option<String>,
    pub(crate) stashes: Vec<StashEntry>,
    pub(crate) is_loading_stashes: bool,
    pub(crate) stash_error: Option<String>,
    pub(crate) confirm_drop_stash: Option<StashEntry>,
    pub(crate) selected_commit_detail: Option<CommitDetailState>,
    pub(crate) confirm_rollback: Option<RollbackConfirmState>,
    pub(crate) confirm_revert: Option<RevertConfirmState>,
    pub(crate) confirm_cherry_pick: Option<CherryPickConfirmState>,
    pub(crate) show_stash_create_modal: bool,
    pub(crate) draft_stash_message: String,
    pub(crate) draft_stash_include_untracked: bool,

    pub(crate) history_tx: Sender<HistoryLoadResult>,
    pub(crate) history_rx: Receiver<HistoryLoadResult>,
    pub(crate) next_history_req_id: u64,
    pub(crate) active_history_req_id: Option<u64>,

    pub(crate) detail_tx: Sender<CommitDetailResult>,
    pub(crate) detail_rx: Receiver<CommitDetailResult>,
    pub(crate) next_detail_req_id: u64,
    pub(crate) active_detail_req_id: Option<u64>,

    pub(crate) detail_diff_tx: Sender<CommitDiffResult>,
    pub(crate) detail_diff_rx: Receiver<CommitDiffResult>,

    pub(crate) stash_tx: Sender<StashListResult>,
    pub(crate) stash_rx: Receiver<StashListResult>,
    pub(crate) next_stash_req_id: u64,
    pub(crate) active_stash_req_id: Option<u64>,

    pub(crate) rollback_remote_tx: Sender<RollbackRemoteResult>,
    pub(crate) rollback_remote_rx: Receiver<RollbackRemoteResult>,
}

impl HistoryState {
    pub(crate) fn new() -> Self {
        let (history_tx, history_rx) = mpsc::channel();
        let (detail_tx, detail_rx) = mpsc::channel();
        let (detail_diff_tx, detail_diff_rx) = mpsc::channel();
        let (stash_tx, stash_rx) = mpsc::channel();
        let (rollback_remote_tx, rollback_remote_rx) = mpsc::channel();
        Self {
            show_modal: false,
            tab: HistoryModalTab::Log,
            search: String::new(),
            log_commits: Vec::new(),
            log_generation: 0,
            cached_filter_key: (u64::MAX, String::new()),
            cached_filtered_indices: Vec::new(),
            log_has_more: false,
            is_loading_log: false,
            error: None,
            stashes: Vec::new(),
            is_loading_stashes: false,
            stash_error: None,
            confirm_drop_stash: None,
            selected_commit_detail: None,
            confirm_rollback: None,
            confirm_revert: None,
            confirm_cherry_pick: None,
            show_stash_create_modal: false,
            draft_stash_message: String::new(),
            draft_stash_include_untracked: true,
            history_tx,
            history_rx,
            next_history_req_id: 0,
            active_history_req_id: None,
            detail_tx,
            detail_rx,
            next_detail_req_id: 0,
            active_detail_req_id: None,
            detail_diff_tx,
            detail_diff_rx,
            stash_tx,
            stash_rx,
            next_stash_req_id: 0,
            active_stash_req_id: None,
            rollback_remote_tx,
            rollback_remote_rx,
        }
    }
}
