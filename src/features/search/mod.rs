pub(crate) mod actions;
pub(crate) mod engine;
pub(crate) mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use crate::cache::ByteLruCache;
pub(crate) use engine::{
    DiffLineFilter, FilePreviewData, SearchOptions, SearchScope, TextSearchResults,
};

pub(crate) const DEFAULT_PREVIEW_CACHE_BYTES: usize = 8 * 1024 * 1024;

pub(crate) struct FilePreviewResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) diff_generation: u64,
    pub(crate) data: FilePreviewData,
    pub(crate) scroll_to_line: Option<usize>,
}

pub(crate) struct RepoSearchMessage {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) diff_generation: u64,
    pub(crate) counts_key: (u64, String, bool, bool, DiffLineFilter, bool, String),
    pub(crate) results: Option<TextSearchResults>,
    pub(crate) diff_per_file_counts: Option<HashMap<(bool, String), usize>>,
}

pub(crate) struct SearchState {
    pub(crate) query: String,
    pub(crate) options: SearchOptions,
    pub(crate) filter_diff_cards: bool,
    pub(crate) show_preview: bool,
    pub(crate) split_ratio: f32,
    pub(crate) preview_cache: ByteLruCache<(i64, u64, String), Arc<FilePreviewData>>,
    pub(crate) active_preview_fallback: Option<((i64, u64, String), Arc<FilePreviewData>)>,
    pub(crate) pending_scroll_preview_line: Option<usize>,
    pub(crate) pending_focus: bool,
    pub(crate) pending_at: Option<Instant>,
    pub(crate) pending_save_exclude_at: Option<Instant>,
    pub(crate) is_searching: bool,
    pub(crate) request_counter: u64,
    pub(crate) active_request_id: Option<u64>,
    pub(crate) tx: Sender<RepoSearchMessage>,
    pub(crate) rx: Receiver<RepoSearchMessage>,
    pub(crate) results: TextSearchResults,
    pub(crate) diff_per_file_counts: HashMap<(bool, String), usize>,
    pub(crate) diff_counts_gen: u64,
    pub(crate) cached_diff_counts_key:
        Option<(u64, String, bool, bool, DiffLineFilter, bool, String)>,
    pub(crate) cached_exclude_rule_count: (String, usize),
    pub(crate) collapsed_groups: HashSet<(bool, String)>,
    pub(crate) active_match_idx: Option<usize>,
    pub(crate) pending_scroll_panel: bool,
    pub(crate) preview_tx: Sender<FilePreviewResult>,
    pub(crate) preview_rx: Receiver<FilePreviewResult>,
    pub(crate) in_flight_preview_key: Option<(i64, String)>,
}

impl SearchState {
    pub(crate) fn new(options: SearchOptions, show_preview: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let (preview_tx, preview_rx) = mpsc::channel();
        Self {
            query: String::new(),
            options,
            filter_diff_cards: false,
            show_preview,
            split_ratio: 0.42,
            preview_cache: ByteLruCache::new(DEFAULT_PREVIEW_CACHE_BYTES),
            active_preview_fallback: None,
            pending_scroll_preview_line: None,
            pending_focus: false,
            pending_at: None,
            pending_save_exclude_at: None,
            is_searching: false,
            request_counter: 0,
            active_request_id: None,
            tx,
            rx,
            results: TextSearchResults::default(),
            diff_per_file_counts: HashMap::new(),
            diff_counts_gen: 0,
            cached_diff_counts_key: None,
            cached_exclude_rule_count: (String::new(), 0),
            collapsed_groups: HashSet::new(),
            active_match_idx: None,
            pending_scroll_panel: false,
            preview_tx,
            preview_rx,
            in_flight_preview_key: None,
        }
    }
}
