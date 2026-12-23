pub(crate) mod actions;
pub(crate) mod layout;
pub(crate) mod view;

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

use crate::git::{GraphBranchScope, GraphRefSnapshot, LogCommit};

pub(crate) use layout::{GraphLayout, GraphLayoutCursor};
pub(crate) use view::GraphViewAction;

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
        }
    }

    pub(crate) fn clear(&mut self) {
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
