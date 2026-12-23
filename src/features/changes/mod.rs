pub(crate) mod actions;
pub(crate) mod diff_view;
pub(crate) mod parser;
pub(crate) mod view;

use std::collections::{HashMap, HashSet};

use crate::features::changes::parser::FileDiff;
use crate::git::{BranchSyncStatus, RepoMergeState, WorkingFile};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageFilter {
    All,
    Unstaged,
    Staged,
}

pub(crate) struct DiscardConfirmState {
    pub(crate) file_path: String,
    pub(crate) is_untracked: bool,
    pub(crate) stash_first: bool,
}

pub(crate) struct RepoLoadResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) branch: String,
    pub(crate) branches: Vec<String>,
    pub(crate) files: Vec<WorkingFile>,
    pub(crate) file_diffs: Vec<FileDiff>,
    pub(crate) merge_state: RepoMergeState,
    pub(crate) sync_status: BranchSyncStatus,
    pub(crate) error: Option<String>,
}

pub(crate) struct GitActionResult {
    pub(crate) project_id: i64,
    pub(crate) success_toast: String,
    pub(crate) clear_commit_message: bool,
    pub(crate) refresh_history: bool,
    pub(crate) close_commit_detail: bool,
    pub(crate) error: Option<String>,
}

pub(crate) struct ChangesState {
    pub(crate) file_filter: String,
    pub(crate) status_filter: String,
    pub(crate) stage_filter: StageFilter,
    pub(crate) pending_focus_file_filter: bool,
    pub(crate) pending_scroll_to_file: Option<(bool, String)>,
    pub(crate) default_collapsed: bool,
    pub(crate) collapsed_files: HashMap<(bool, String), bool>,
    pub(crate) expanded_large_files: HashSet<(bool, String)>,
    pub(crate) visible_working_count: usize,
    pub(crate) diff_generation: u64,
    pub(crate) local_branches: Vec<String>,
    pub(crate) working_files: Vec<WorkingFile>,
    pub(crate) working_file_diffs: Vec<FileDiff>,
    pub(crate) show_files_dialog: bool,
    pub(crate) confirm_discard_file: Option<DiscardConfirmState>,
}

impl ChangesState {
    pub(crate) fn new(page_size: usize) -> Self {
        Self {
            file_filter: String::new(),
            status_filter: "ALL".to_string(),
            stage_filter: StageFilter::All,
            pending_focus_file_filter: false,
            pending_scroll_to_file: None,
            default_collapsed: false,
            collapsed_files: HashMap::new(),
            expanded_large_files: HashSet::new(),
            visible_working_count: page_size,
            diff_generation: 0,
            local_branches: Vec::new(),
            working_files: Vec::new(),
            working_file_diffs: Vec::new(),
            show_files_dialog: false,
            confirm_discard_file: None,
        }
    }
}

pub(crate) struct StagingState {
    pub(crate) show_panel: bool,
    pub(crate) commit_message: String,
    pub(crate) commit_amend: bool,
    pub(crate) selected_files: HashSet<String>,
    pub(crate) selection_pending: bool,
}

impl StagingState {
    pub(crate) fn new() -> Self {
        Self {
            show_panel: false,
            commit_message: String::new(),
            commit_amend: false,
            selected_files: HashSet::new(),
            selection_pending: false,
        }
    }
}
