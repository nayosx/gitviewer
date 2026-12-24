pub(crate) mod actions;
pub(crate) mod comparison;
pub(crate) mod modals;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use crate::cache::ByteLruCache;
use crate::features::changes::parser::FileDiff;
use crate::git::merge::MergeComparisonFile;
use crate::git::{BranchCatalog, BranchSyncStatus, MergeAnalysis, MergeStrategy};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BranchModalTab {
    Local,
    Remote,
    Tags,
    Origins,
}

pub(crate) struct SwitchBranchConfirmState {
    pub(crate) target_branch: String,
    pub(crate) stash_first: bool,
}

pub(crate) struct MergeBranchConfirmState {
    pub(crate) source_ref: String,
    pub(crate) requested_target: Option<String>,
    pub(crate) strategy: MergeStrategy,
    pub(crate) project_id: Option<i64>,
    pub(crate) analysis: Option<Result<MergeAnalysis, String>>,
    pub(crate) analysis_rx: Option<Receiver<Result<MergeAnalysis, String>>>,
    pub(crate) cancel: Option<CancelMergeAnalysis>,
    pub(crate) comparison_open: bool,
    pub(crate) comparison: Option<Result<Arc<Vec<MergeComparisonFile>>, String>>,
    pub(crate) comparison_rx: Option<Receiver<Result<Vec<MergeComparisonFile>, String>>>,
    pub(crate) comparison_cancel: Option<CancelMergeAnalysis>,
    pub(crate) comparison_file_rx: Option<Receiver<(String, Result<FileDiff, String>)>>,
    pub(crate) comparison_loading: Option<String>,
    pub(crate) comparison_file_cancel: Option<CancelMergeAnalysis>,
    pub(crate) comparison_cache: ByteLruCache<(i64, String, String, String), FileDiff>,
    pub(crate) comparison_error: Option<(String, String)>,
    pub(crate) comparison_selected: Option<String>,
    pub(crate) comparison_scroll_to_selected: bool,
    pub(crate) comparison_focus_selected: bool,
    pub(crate) comparison_filter: String,
    pub(crate) comparison_status_filter: String,
    pub(crate) comparison_inline: bool,
    pub(crate) comparison_inline_expanded: bool,
    pub(crate) comparison_inspector_collapsed: bool,
    pub(crate) comparison_expanded: HashSet<(bool, String)>,
}

pub(crate) struct CancelMergeAnalysis(pub(crate) crate::git::executor::CancelToken);
impl Drop for CancelMergeAnalysis {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(crate) struct QuickMergeState {
    pub(crate) search: String,
    pub(crate) selected: usize,
    pub(crate) needs_focus: bool,
}

impl Default for QuickMergeState {
    fn default() -> Self {
        Self {
            search: String::new(),
            selected: 0,
            needs_focus: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MergeOperationPhase {
    Executing,
    Conflicts,
    AwaitingCommit,
    Completed,
    Aborted,
    Failed,
}

pub(crate) struct MergeOperationDisplay {
    pub(crate) request_id: u64,
    pub(crate) source: String,
    pub(crate) target: String,
    pub(crate) strategy: MergeStrategy,
    pub(crate) phase: MergeOperationPhase,
    pub(crate) message: Option<String>,
    pub(crate) pending_transition: Option<(MergeOperationPhase, MergeOperationPhase)>,
    pub(crate) total_conflicts: Option<usize>,
}

impl MergeBranchConfirmState {
    pub(crate) fn new(source_ref: String) -> Self {
        Self {
            source_ref,
            requested_target: None,
            strategy: MergeStrategy::Automatic,
            project_id: None,
            analysis: None,
            analysis_rx: None,
            cancel: None,
            comparison_open: false,
            comparison: None,
            comparison_rx: None,
            comparison_cancel: None,
            comparison_file_rx: None,
            comparison_loading: None,
            comparison_file_cancel: None,
            comparison_cache: ByteLruCache::new(32 * 1024 * 1024),
            comparison_error: None,
            comparison_selected: None,
            comparison_scroll_to_selected: false,
            comparison_focus_selected: false,
            comparison_filter: String::new(),
            comparison_status_filter: String::new(),
            comparison_inline: false,
            comparison_inline_expanded: true,
            comparison_inspector_collapsed: true,
            comparison_expanded: HashSet::new(),
        }
    }
}

pub(crate) struct PullConfirmState {
    pub(crate) rebase: bool,
}

pub(crate) struct PushConfirmState {
    pub(crate) set_upstream_remote: Option<String>,
    pub(crate) follow_tags: bool,
}

pub(crate) struct CreateTagModalState {
    pub(crate) name: String,
    pub(crate) target_ref: Option<String>,
    pub(crate) annotation: String,
    pub(crate) require_semver: bool,
    pub(crate) push_after_create: bool,
    pub(crate) remote_name: String,
    pub(crate) suggested_tags: (String, String, String),
}

pub(crate) struct DeleteTagModalState {
    pub(crate) tag_name: String,
    pub(crate) remote_name: Option<String>,
    pub(crate) also_delete_remote: bool,
}

pub(crate) enum PushTagConfirmState {
    Single {
        tag_name: String,
        remote_name: String,
    },
    All {
        remote_name: String,
        tag_count: usize,
    },
}

pub(crate) struct RemoteFormModalState {
    pub(crate) editing_name: Option<String>,
    pub(crate) name: String,
    pub(crate) fetch_url: String,
    pub(crate) custom_push_url: bool,
    pub(crate) push_url: String,
}

pub(crate) struct DeleteRemoteConfirmState {
    pub(crate) remote_name: String,
    pub(crate) fetch_url: String,
}

pub(crate) struct CreateBranchModalState {
    pub(crate) name: String,
    pub(crate) base_ref: Option<String>,
    pub(crate) track_remote: bool,
    pub(crate) switch_after_create: bool,
    pub(crate) stash_first: bool,
}

pub(crate) enum RenameBranchModalState {
    Local {
        old_name: String,
        new_name: String,
        upstream_remote: Option<(String, String)>,
        also_rename_remote: bool,
    },
    Remote {
        remote: String,
        old_branch: String,
        new_branch: String,
    },
}

pub(crate) enum DeleteBranchModalState {
    Local {
        branch: String,
        upstream_remote: Option<(String, String)>,
        force: bool,
        also_delete_remote: bool,
        unmerged_hint: bool,
    },
    Remote {
        remote: String,
        branch: String,
    },
}

pub(crate) struct BranchListResult {
    pub(crate) request_id: u64,
    pub(crate) project_id: i64,
    pub(crate) catalog: Result<BranchCatalog, String>,
}

pub(crate) type ForceDeleteOffer = (String, Option<(String, String)>, bool);

pub(crate) struct BranchActionResult {
    pub(crate) project_id: i64,
    pub(crate) success_toast: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) fallback_command: Option<String>,
    pub(crate) offer_force_delete: Option<ForceDeleteOffer>,
    pub(crate) refresh_repo: bool,
    pub(crate) refresh_branches: bool,
    pub(crate) open_conflict_resolver: bool,
    pub(crate) target_workspace_notice: bool,
}

pub(crate) struct BranchState {
    pub(crate) show_modal: bool,
    pub(crate) modal_tab: BranchModalTab,
    pub(crate) search: String,
    pub(crate) catalog: BranchCatalog,
    pub(crate) is_loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) fallback_cmd: Option<String>,
    pub(crate) create_branch_modal: Option<CreateBranchModalState>,
    pub(crate) rename_branch_modal: Option<RenameBranchModalState>,
    pub(crate) delete_branch_modal: Option<DeleteBranchModalState>,
    pub(crate) create_tag_modal: Option<CreateTagModalState>,
    pub(crate) delete_tag_modal: Option<DeleteTagModalState>,
    pub(crate) confirm_push_tag: Option<PushTagConfirmState>,
    pub(crate) remote_form_modal: Option<RemoteFormModalState>,
    pub(crate) confirm_delete_remote: Option<DeleteRemoteConfirmState>,
    pub(crate) confirm_switch_branch: Option<SwitchBranchConfirmState>,
    pub(crate) confirm_merge_branch: Option<MergeBranchConfirmState>,
    pub(crate) quick_merge: Option<QuickMergeState>,
    pub(crate) merge_operation: Option<MergeOperationDisplay>,
    pub(crate) confirm_pull: Option<PullConfirmState>,
    pub(crate) confirm_push: Option<PushConfirmState>,
    pub(crate) sync: BranchSyncStatus,
    pub(crate) remote_sync_error: Option<String>,
    pub(crate) remote_sync_fallback_cmd: Option<String>,

    pub(crate) list_tx: Sender<BranchListResult>,
    pub(crate) list_rx: Receiver<BranchListResult>,
    pub(crate) next_list_req_id: u64,
    pub(crate) active_list_req_id: Option<u64>,

    pub(crate) action_tx: Sender<(u64, BranchActionResult)>,
    pub(crate) action_rx: Receiver<(u64, BranchActionResult)>,
}

impl BranchState {
    pub(crate) fn new() -> Self {
        let (list_tx, list_rx) = mpsc::channel();
        let (action_tx, action_rx) = mpsc::channel();
        Self {
            show_modal: false,
            modal_tab: BranchModalTab::Local,
            search: String::new(),
            catalog: BranchCatalog::default(),
            is_loading: false,
            error: None,
            fallback_cmd: None,
            create_branch_modal: None,
            rename_branch_modal: None,
            delete_branch_modal: None,
            create_tag_modal: None,
            delete_tag_modal: None,
            confirm_push_tag: None,
            remote_form_modal: None,
            confirm_delete_remote: None,
            confirm_switch_branch: None,
            confirm_merge_branch: None,
            quick_merge: None,
            merge_operation: None,
            confirm_pull: None,
            confirm_push: None,
            sync: BranchSyncStatus::default(),
            remote_sync_error: None,
            remote_sync_fallback_cmd: None,
            list_tx,
            list_rx,
            next_list_req_id: 0,
            active_list_req_id: None,
            action_tx,
            action_rx,
        }
    }
}
