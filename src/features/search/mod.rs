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

    pub(crate) fn clear_results_preserving_excludes(&mut self) {
        self.in_flight_preview_key = None;
        self.query.clear();
        self.pending_at = None;
        self.active_request_id = None;
        self.is_searching = false;
        self.results = TextSearchResults::default();
        self.diff_per_file_counts.clear();
        self.diff_counts_gen = self.diff_counts_gen.wrapping_add(1);
        self.cached_diff_counts_key = None;
        self.collapsed_groups.clear();
        self.active_match_idx = None;
        self.preview_cache.clear();
        self.active_preview_fallback = None;
        self.pending_scroll_preview_line = None;
        self.pending_scroll_panel = false;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use super::{DiffLineFilter, FilePreviewData, SearchOptions, SearchScope, SearchState};
    use crate::features::search::engine::FilePreviewContent;

    #[test]
    fn clear_results_preserving_excludes_keeps_ignored_patterns() {
        let opts = SearchOptions {
            scope: SearchScope::WholeRepo,
            case_sensitive: true,
            whole_word: true,
            diff_line_filter: DiffLineFilter::AddedOnly,
            exclude_patterns: "*.lock, dist/**".to_string(),
            exclude_enabled: true,
        };
        let mut state = SearchState::new(opts, true);
        state.cached_exclude_rule_count = ("*.lock, dist/**".to_string(), 2);
        state.query = "needle".to_string();
        state.in_flight_preview_key = Some((1, "src/main.rs".to_string()));
        state.pending_at = Some(Instant::now());
        state.active_request_id = Some(42);
        state.is_searching = true;
        state.results.query = "needle".to_string();
        state.results.total_matches = 3;
        state.results.total_files = 1;
        state
            .diff_per_file_counts
            .insert((false, "src/main.rs".to_string()), 3);
        state.cached_diff_counts_key = Some((
            1,
            "needle".to_string(),
            true,
            true,
            DiffLineFilter::AddedOnly,
            true,
            "*.lock, dist/**".to_string(),
        ));
        state
            .collapsed_groups
            .insert((false, "src/main.rs".to_string()));
        state.active_match_idx = Some(1);
        state.pending_scroll_preview_line = Some(12);
        state.pending_scroll_panel = true;
        let preview = Arc::new(FilePreviewData {
            repo_path: "/tmp/repo".to_string(),
            rel_path: "src/main.rs".to_string(),
            content: FilePreviewContent::Missing,
        });
        let cache_key = (1, 1, "src/main.rs".to_string());
        let _ = state
            .preview_cache
            .insert_tracked(cache_key.clone(), Arc::clone(&preview), 64);
        state.active_preview_fallback = Some((cache_key, preview));
        let prev_gen = state.diff_counts_gen;

        state.clear_results_preserving_excludes();

        assert!(state.query.is_empty());
        assert!(state.in_flight_preview_key.is_none());
        assert!(state.pending_at.is_none());
        assert!(state.active_request_id.is_none());
        assert!(!state.is_searching);
        assert!(state.results.query.is_empty());
        assert_eq!(state.results.total_matches, 0);
        assert_eq!(state.results.total_files, 0);
        assert!(state.diff_per_file_counts.is_empty());
        assert_eq!(state.diff_counts_gen, prev_gen.wrapping_add(1));
        assert!(state.cached_diff_counts_key.is_none());
        assert!(state.collapsed_groups.is_empty());
        assert!(state.active_match_idx.is_none());
        assert_eq!(state.preview_cache.len(), 0);
        assert!(state.active_preview_fallback.is_none());
        assert!(state.pending_scroll_preview_line.is_none());
        assert!(!state.pending_scroll_panel);

        // Excluded / ignored items must stay intact.
        assert_eq!(state.options.exclude_patterns, "*.lock, dist/**");
        assert!(state.options.exclude_enabled);
        assert_eq!(
            state.cached_exclude_rule_count,
            ("*.lock, dist/**".to_string(), 2)
        );
    }
}
