use eframe::egui;

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::features::branches::{
    CreateBranchModalState, DeleteTagModalState, MergeBranchConfirmState, PushTagConfirmState,
    SwitchBranchConfirmState,
};
use crate::features::graph::{GraphLayout, GraphLoadResult, GraphViewAction, layout};
use crate::features::history::{
    CherryPickConfirmState, RevertConfirmState, RollbackConfirmState, RollbackRemoteResult,
};
use crate::git;
use crate::i18n::t;
use crate::jobs::ReadSlot;

impl GitDiffApp {
    pub(crate) fn spawn_graph_load(&mut self, ctx: &egui::Context) {
        self.spawn_graph_load_mode(ctx, false);
    }

    pub(crate) fn spawn_graph_load_mode(&mut self, ctx: &egui::Context, append: bool) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let (request_id, cancel) = self.task_coord.begin_read(ReadSlot::GraphLoad, project_id);
        self.graph.next_req_id = request_id;
        self.graph.active_req_id = Some(request_id);
        self.graph.is_loading = true;
        self.graph.error = None;

        let scope = self.graph.scope;
        let can_append =
            append && !self.graph.commits.is_empty() && self.graph.refs_snapshot.is_some();
        let skip = if can_append {
            self.graph.commits.len()
        } else {
            0
        };
        let expected_snapshot = can_append
            .then(|| self.graph.refs_snapshot.clone())
            .flatten();
        let page_limit = if can_append {
            120
        } else {
            self.graph.limit.clamp(40, 1000)
        };
        let tx = self.graph.tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let res = match git::get_commit_graph_log_page(
                &repo_path,
                scope,
                skip,
                page_limit,
                expected_snapshot.as_ref(),
            ) {
                Ok(fetch) => {
                    if can_append && !fetch.invalidated_reset {
                        GraphLoadResult {
                            request_id,
                            project_id,
                            append: true,
                            refs_snapshot: fetch.snapshot,
                            commits: fetch.commits,
                            layout: None,
                            cursor: None,
                            has_more: fetch.has_more,
                            error: None,
                        }
                    } else {
                        let (layout, cursor) =
                            layout::compute_graph_layout_with_cursor(&fetch.commits);
                        GraphLoadResult {
                            request_id,
                            project_id,
                            append: false,
                            refs_snapshot: fetch.snapshot,
                            commits: fetch.commits,
                            layout: Some(layout),
                            cursor: Some(cursor),
                            has_more: fetch.has_more,
                            error: None,
                        }
                    }
                }
                Err(e) => GraphLoadResult {
                    request_id,
                    project_id,
                    append: false,
                    refs_snapshot: None,
                    commits: Vec::new(),
                    layout: Some(GraphLayout::default()),
                    cursor: None,
                    has_more: false,
                    error: Some(e),
                },
            };
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn drain_graph_loads(&mut self) {
        while let Ok(res) = self.graph.rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::GraphLoad,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::GraphLoad, res.request_id);
            self.graph.is_loading = false;
            self.graph.error = res.error;
            if self.graph.error.is_none() {
                if self.graph.refs_snapshot.is_some()
                    && res.refs_snapshot.is_some()
                    && self.graph.refs_snapshot != res.refs_snapshot
                    && let Some(preview) = self.branches.confirm_merge_branch.as_mut()
                {
                    preview.cancel = None;
                    preview.analysis_rx = None;
                    preview.analysis = Some(Err(t(
                        "Las referencias del grafo cambiaron; vuelve a analizar el merge.",
                        "Graph references changed; analyze the merge again.",
                    )
                    .to_string()));
                }
                if res.append {
                    let unique_commits: Vec<_> = res
                        .commits
                        .into_iter()
                        .filter(|c| !self.graph.hash_to_idx.contains_key(&c.full_hash))
                        .collect();
                    let base = self.graph.commits.len();
                    layout::extend_graph_layout(
                        &mut self.graph.layout,
                        &mut self.graph.cursor,
                        &unique_commits,
                    );
                    for (offset, c) in unique_commits.iter().enumerate() {
                        self.graph
                            .hash_to_idx
                            .insert(c.full_hash.clone(), base + offset);
                    }
                    self.graph.commits.extend(unique_commits);
                    self.graph.refs_snapshot = res.refs_snapshot;
                    self.graph.has_more = res.has_more;
                    self.graph.generation = self.graph.generation.wrapping_add(1);
                } else {
                    self.graph.refs_snapshot = res.refs_snapshot;
                    self.graph.commits = res.commits;
                    self.graph.layout = res.layout.unwrap_or_default();
                    self.graph.cursor = res.cursor.unwrap_or_default();
                    self.graph.hash_to_idx.clear();
                    self.graph.hash_to_idx.reserve(self.graph.commits.len());
                    for (idx, c) in self.graph.commits.iter().enumerate() {
                        self.graph.hash_to_idx.insert(c.full_hash.clone(), idx);
                    }
                    self.graph.has_more = res.has_more;
                    self.graph.generation = self.graph.generation.wrapping_add(1);
                }
                if self
                    .graph
                    .selected_hash
                    .as_deref()
                    .is_none_or(|h| !self.graph.hash_to_idx.contains_key(h))
                {
                    self.graph.selected_hash = self
                        .graph
                        .commits
                        .iter()
                        .find(|c| c.is_head)
                        .or_else(|| self.graph.commits.first())
                        .map(|c| c.full_hash.clone());
                }
            }
        }
    }

    pub(crate) fn handle_graph_view_action(
        &mut self,
        ctx: &egui::Context,
        action: GraphViewAction,
    ) {
        match action {
            GraphViewAction::BackToChanges => {
                self.active_view = MainWorkspaceView::Changes;
            }
            GraphViewAction::ChangeScope(scope) => {
                self.graph.scope = scope;
                self.graph.limit = 120;
                self.spawn_graph_load(ctx);
            }
            GraphViewAction::Refresh => {
                self.spawn_graph_load(ctx);
            }
            GraphViewAction::LoadMore => {
                self.graph.limit = (self.graph.limit + 120).min(1000);
                self.spawn_graph_load_mode(ctx, true);
            }
            GraphViewAction::OpenCommitDetail(commit) => {
                self.open_commit_detail(ctx, commit);
            }
            GraphViewAction::SwitchBranch(target_branch) => {
                if self.changes.working_files.is_empty() {
                    self.spawn_switch_branch(ctx, target_branch, false);
                } else {
                    self.branches.confirm_switch_branch = Some(SwitchBranchConfirmState {
                        target_branch,
                        stash_first: true,
                    });
                }
            }
            GraphViewAction::MergeRef(source_ref) => {
                self.branches.quick_merge = None;
                self.branches.confirm_merge_branch = Some(MergeBranchConfirmState::new(source_ref));
            }
            GraphViewAction::MergeTo { source, target } => {
                self.branches.quick_merge = None;
                let mut state = MergeBranchConfirmState::new(source);
                state.requested_target = Some(target);
                self.branches.confirm_merge_branch = Some(state);
            }
            GraphViewAction::CreateBranchAt {
                base_ref,
                suggested_name,
                track_remote,
            } => {
                self.branches.create_branch_modal = Some(CreateBranchModalState {
                    name: suggested_name,
                    base_ref: Some(base_ref),
                    track_remote,
                    switch_after_create: true,
                    stash_first: !self.changes.working_files.is_empty(),
                });
            }
            GraphViewAction::CreateTagAt { target_ref } => {
                self.open_create_tag_modal(ctx, Some(target_ref));
            }
            GraphViewAction::PushTag(tag_name) => {
                let remote_name = self
                    .default_remote_name()
                    .unwrap_or_else(|| "origin".to_string());
                self.branches.confirm_push_tag = Some(PushTagConfirmState::Single {
                    tag_name,
                    remote_name,
                });
            }
            GraphViewAction::DeleteTag(tag_name) => {
                self.branches.delete_tag_modal = Some(DeleteTagModalState {
                    tag_name,
                    remote_name: self.default_remote_name(),
                    also_delete_remote: false,
                });
            }
            GraphViewAction::RollbackTo { commit, mode } => {
                let full_hash = commit.full_hash.clone();
                self.history.confirm_rollback = Some(RollbackConfirmState {
                    commit,
                    mode,
                    stash_first: !self.changes.working_files.is_empty(),
                    on_remote: Vec::new(),
                });
                if let Some((project_id, repo_path)) = self
                    .selected_project()
                    .map(|p| (p.record.id, p.record.path.clone()))
                {
                    let (request_id, cancel) = self
                        .task_coord
                        .begin_read(ReadSlot::RollbackRemoteCheck, project_id);
                    let tx = self.history.rollback_remote_tx.clone();
                    let ctx_clone = ctx.clone();
                    let gate = self.task_coord.read_gate();
                    std::thread::spawn(move || {
                        let _permit = gate.acquire();
                        if cancel.is_cancelled() {
                            return;
                        }
                        let on_remote =
                            git::remote_branches_containing_commit(&repo_path, &full_hash);
                        if cancel.is_cancelled() {
                            return;
                        }
                        let _ = tx.send(RollbackRemoteResult {
                            request_id,
                            project_id,
                            full_hash,
                            on_remote,
                        });
                        ctx_clone.request_repaint();
                    });
                }
            }
            GraphViewAction::RevertCommit(commit) => {
                self.history.confirm_revert = Some(RevertConfirmState {
                    commit,
                    stash_first: !self.changes.working_files.is_empty(),
                });
            }
            GraphViewAction::CherryPickCommit(commit) => {
                self.history.confirm_cherry_pick = Some(CherryPickConfirmState {
                    commit,
                    stash_first: !self.changes.working_files.is_empty(),
                });
            }
            GraphViewAction::CopyHash(hash) => {
                ctx.copy_text(hash);
                self.show_toast(t(
                    "Hash copiado al portapapeles",
                    "Hash copied to clipboard",
                ));
            }
        }
    }
}
