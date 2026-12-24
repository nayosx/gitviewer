pub(crate) mod actions;
pub(crate) mod layout;
pub(crate) mod view;

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use crate::git::executor::CancelToken;
use crate::git::{GraphBranchScope, GraphRefSnapshot, LogCommit, MergeAnalysisKind, MergeBlocker};

pub(crate) use layout::{GraphLayout, GraphLayoutCursor};
pub(crate) use view::GraphViewAction;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HoverMergeCandidate {
    pub(crate) source: String,
    pub(crate) target: String,
    pub(crate) is_active: bool,
}

#[derive(Clone)]
pub(crate) enum HoverMergeStatus {
    Pending,
    Analyzing,
    Ready(HoverMergeResult),
    Unavailable,
}

#[derive(Clone, Copy)]
pub(crate) struct HoverMergeResult {
    pub(crate) kind: MergeAnalysisKind,
    pub(crate) blocker: Option<MergeBlocker>,
}

#[derive(Clone)]
pub(crate) struct HoverMergeDisplay {
    pub(crate) candidate: HoverMergeCandidate,
    pub(crate) status: HoverMergeStatus,
}

pub(crate) struct GraphLoadResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) append: bool,
    pub(crate) refs_snapshot: Option<GraphRefSnapshot>,
    pub(crate) commits: Vec<LogCommit>,
    pub(crate) layout: Option<GraphLayout>,
    pub(crate) cursor: Option<GraphLayoutCursor>,
    pub(crate) has_more: bool,
    pub(crate) error: Option<String>,
}

pub(crate) struct GraphState {
    pub(crate) tx: Sender<GraphLoadResult>,
    pub(crate) rx: Receiver<GraphLoadResult>,
    pub(crate) next_req_id: u64,
    pub(crate) active_req_id: Option<u64>,
    pub(crate) scope: GraphBranchScope,
    pub(crate) search: String,
    pub(crate) show_remote_bookmarks: bool,
    pub(crate) commits: Vec<LogCommit>,
    pub(crate) refs_snapshot: Option<GraphRefSnapshot>,
    pub(crate) layout: GraphLayout,
    pub(crate) cursor: GraphLayoutCursor,
    pub(crate) generation: u64,
    pub(crate) hash_to_idx: HashMap<String, usize>,
    pub(crate) cached_filter_key: (u64, String),
    pub(crate) cached_filtered_indices: Vec<usize>,
    pub(crate) limit: usize,
    pub(crate) has_more: bool,
    pub(crate) is_loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) selected_hash: Option<String>,
    pub(crate) pending_scroll_hash: Option<String>,
    pub(crate) hover_merge: Option<HoverMergeDisplay>,
    pub(crate) hover_deadline: Option<Instant>,
    pub(crate) hover_cancel: Option<CancelToken>,
    pub(crate) hover_rx: Option<Receiver<Result<HoverMergeResult, String>>>,
    pub(crate) hover_generation: u64,
    pub(crate) hover_cache: Option<(HoverMergeCandidate, u64, Instant, HoverMergeResult)>,
}

impl GraphState {
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            next_req_id: 0,
            active_req_id: None,
            scope: GraphBranchScope::All,
            search: String::new(),
            show_remote_bookmarks: false,
            commits: Vec::new(),
            refs_snapshot: None,
            layout: GraphLayout::default(),
            cursor: GraphLayoutCursor::default(),
            generation: 0,
            hash_to_idx: HashMap::new(),
            cached_filter_key: (u64::MAX, String::new()),
            cached_filtered_indices: Vec::new(),
            limit: 120,
            has_more: false,
            is_loading: false,
            error: None,
            selected_hash: None,
            pending_scroll_hash: None,
            hover_merge: None,
            hover_deadline: None,
            hover_cancel: None,
            hover_rx: None,
            hover_generation: 0,
            hover_cache: None,
        }
    }

    pub(crate) fn clear(&mut self) {
        if let Some(cancel) = self.hover_cancel.take() {
            cancel.cancel();
        }
        self.hover_rx = None;
        self.hover_deadline = None;
        self.hover_merge = None;
        self.hover_cache = None;
        self.commits.clear();
        self.refs_snapshot = None;
        self.layout = GraphLayout::default();
        self.cursor = GraphLayoutCursor::default();
        self.generation = self.generation.wrapping_add(1);
        self.hash_to_idx.clear();
        self.cached_filtered_indices.clear();
        self.limit = 120;
        self.has_more = false;
        self.is_loading = false;
        self.error = None;
        self.selected_hash = None;
        self.pending_scroll_hash = None;
        self.active_req_id = None;
    }
}
