pub(crate) mod actions;
pub(crate) mod layout;
pub(crate) mod view;

use std::sync::mpsc::{self, Receiver, Sender};

use crate::git::{GraphBranchScope, LogCommit};

pub(crate) use layout::GraphLayout;
pub(crate) use view::GraphViewAction;

pub(crate) struct GraphLoadResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) commits: Vec<LogCommit>,
    pub(crate) layout: GraphLayout,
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
    pub(crate) layout: GraphLayout,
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
            layout: GraphLayout::default(),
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
        self.layout = GraphLayout::default();
        self.limit = 120;
        self.has_more = false;
        self.is_loading = false;
        self.error = None;
        self.selected_hash = None;
        self.pending_scroll_hash = None;
        self.active_req_id = None;
    }
}
