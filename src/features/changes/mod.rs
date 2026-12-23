pub(crate) mod actions;
pub(crate) mod diff_view;
pub(crate) mod parser;
pub(crate) mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use crate::cache::ByteLruCache;
use crate::features::changes::parser::{DiffFileMeta, DiffLoadState, FileDiff};
use crate::git::executor::CancelToken;
use crate::git::{BranchSyncStatus, RepoMergeState, WorkingFile};

pub(crate) const DEFAULT_DIFF_CACHE_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_SINGLE_DIFF_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const EAGER_HYBRID_FILE_THRESHOLD: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StageFilter {
    All,
    Unstaged,
    Staged,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DiffCacheKey {
    pub(crate) project_id: i64,
    pub(crate) generation: u64,
    pub(crate) ignore_whitespace: bool,
    pub(crate) is_staged: bool,
    pub(crate) file_path: String,
}

pub(crate) struct DiffBatchItem {
    pub(crate) is_staged: bool,
    pub(crate) file_path: String,
    pub(crate) state: DiffLoadState,
    pub(crate) diff: Option<Arc<FileDiff>>,
}

pub(crate) struct DiffBatchResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) generation: u64,
    pub(crate) ignore_whitespace: bool,
    pub(crate) items: Vec<DiffBatchItem>,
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
    pub(crate) file_metas: Vec<DiffFileMeta>,
    pub(crate) initial_diffs: Vec<(bool, String, DiffLoadState, Option<Arc<FileDiff>>)>,
    pub(crate) merge_state: RepoMergeState,
    pub(crate) sync_status: BranchSyncStatus,
    pub(crate) ignore_whitespace: bool,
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

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FilteredIndicesCacheKey {
    pub(crate) diff_generation: u64,
    pub(crate) file_filter: String,
    pub(crate) status_filter: String,
    pub(crate) stage_filter: StageFilter,
    pub(crate) filter_diff_cards: bool,
    pub(crate) search_query: String,
    pub(crate) search_counts_gen: u64,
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
    pub(crate) force_load_large_files: HashSet<(bool, String)>,
    pub(crate) cache_evicted_keys: HashSet<(bool, String)>,
    pub(crate) visible_working_count: usize,
    pub(crate) diff_generation: u64,
    pub(crate) loaded_ignore_whitespace: bool,
    pub(crate) local_branches: Vec<String>,
    pub(crate) working_files: Vec<WorkingFile>,
    pub(crate) working_file_metas: Vec<DiffFileMeta>,
    pub(crate) diff_load_states: HashMap<(bool, String), DiffLoadState>,
    pub(crate) diff_cache: ByteLruCache<DiffCacheKey, Arc<FileDiff>>,
    pub(crate) diff_batch_tx: Sender<DiffBatchResult>,
    pub(crate) diff_batch_rx: Receiver<DiffBatchResult>,
    pub(crate) in_flight_diff_keys: HashSet<(bool, String)>,
    pub(crate) pending_diff_requests: Vec<(bool, String)>,
    pub(crate) next_diff_batch_id: u64,
    pub(crate) active_diff_batch_ids: HashSet<u64>,
    pub(crate) diff_batch_cancel: CancelToken,
    pub(crate) cached_filtered_key: Option<FilteredIndicesCacheKey>,
    pub(crate) cached_filtered_indices: Vec<usize>,
    pub(crate) show_files_dialog: bool,
    pub(crate) confirm_discard_file: Option<DiscardConfirmState>,
}

impl ChangesState {
    pub(crate) fn new(page_size: usize) -> Self {
        let (diff_batch_tx, diff_batch_rx) = mpsc::channel();
        Self {
            file_filter: String::new(),
            status_filter: "ALL".to_string(),
            stage_filter: StageFilter::All,
            pending_focus_file_filter: false,
            pending_scroll_to_file: None,
            default_collapsed: false,
            collapsed_files: HashMap::new(),
            expanded_large_files: HashSet::new(),
            force_load_large_files: HashSet::new(),
            cache_evicted_keys: HashSet::new(),
            visible_working_count: page_size,
            diff_generation: 0,
            loaded_ignore_whitespace: false,
            local_branches: Vec::new(),
            working_files: Vec::new(),
            working_file_metas: Vec::new(),
            diff_load_states: HashMap::new(),
            diff_cache: ByteLruCache::new(DEFAULT_DIFF_CACHE_BYTES),
            diff_batch_tx,
            diff_batch_rx,
            in_flight_diff_keys: HashSet::new(),
            pending_diff_requests: Vec::new(),
            next_diff_batch_id: 1,
            active_diff_batch_ids: HashSet::new(),
            diff_batch_cancel: CancelToken::new(),
            cached_filtered_key: None,
            cached_filtered_indices: Vec::new(),
            show_files_dialog: false,
            confirm_discard_file: None,
        }
    }

    pub(crate) fn clear_diff_data(&mut self) {
        self.diff_batch_cancel.cancel();
        self.diff_batch_cancel = CancelToken::new();
        self.working_file_metas.clear();
        self.diff_load_states.clear();
        self.diff_cache.clear();
        self.in_flight_diff_keys.clear();
        self.pending_diff_requests.clear();
        self.active_diff_batch_ids.clear();
        self.force_load_large_files.clear();
        self.cache_evicted_keys.clear();
        self.cached_filtered_key = None;
        self.cached_filtered_indices.clear();
    }

    pub(crate) fn get_cached_diff(
        &mut self,
        project_id: i64,
        is_staged: bool,
        file_path: &str,
    ) -> Option<Arc<FileDiff>> {
        let key = DiffCacheKey {
            project_id,
            generation: self.diff_generation,
            ignore_whitespace: self.loaded_ignore_whitespace,
            is_staged,
            file_path: file_path.to_string(),
        };
        self.diff_cache.get(&key).cloned()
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
