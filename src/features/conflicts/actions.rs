use eframe::egui;

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::features::changes::GitActionResult;
use crate::features::changes::diff_view::DiffCardAction;
use crate::features::conflicts::parser::ParsedConflictFile;
use crate::features::conflicts::view::MergeViewAction;
use crate::features::conflicts::{
    ConflictLoadResult, ConflictSaveOutcome, ConflictSaveResult, FinishMergeModalState,
};
use crate::git::{
    self, BranchSyncStatus, DeleteModifyResolution, MergeOperationKind, RepoMergeState,
};
use crate::i18n;
use crate::jobs::ReadSlot;

impl GitDiffApp {
    pub(crate) fn clear_merge_ui_state(&mut self) {
        self.active_view = MainWorkspaceView::Changes;
        self.conflicts.merge_state = RepoMergeState::default();
        self.conflicts.files_cache.clear();
        self.conflicts.selected_file = None;
        self.conflicts.active_idx = 0;
        self.conflicts.pending_scroll = None;
        self.conflicts.expanded_contexts.clear();
        self.branches.confirm_merge_branch = None;
        self.branches.quick_merge = None;
        self.branches.merge_operation = None;
        self.conflicts.confirm_abort_merge = false;
        self.conflicts.confirm_finish_merge = None;
        self.branches.sync = BranchSyncStatus::default();
        self.branches.remote_sync_error = None;
        self.branches.remote_sync_fallback_cmd = None;
        self.branches.confirm_pull = None;
        self.branches.confirm_push = None;
        self.graph.search.clear();
        self.graph.clear();
        self.search.preview_cache.clear();
        self.search.active_preview_fallback = None;
        self.search.pending_scroll_preview_line = None;
    }

    pub(crate) fn reload_conflict_file_from_disk(&mut self, ctx: &egui::Context, rel_path: &str) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };
        let (ix, wt) = self
            .conflicts
            .merge_state
            .conflicted_files
            .iter()
            .find(|f| f.path == rel_path)
            .map(|f| (f.index_status, f.worktree_status))
            .unwrap_or(('U', 'U'));
        let key = (project_id, rel_path.to_string());
        let (request_id, cancel) = self
            .task_coord
            .begin_read(ReadSlot::ConflictLoad, project_id);
        self.conflicts.in_flight_loads.insert(key);
        let rel_owned = rel_path.to_string();
        let tx = self.conflicts.load_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();
        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let parsed = ParsedConflictFile::load_from_disk(&repo_path, &rel_owned, ix, wt);
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(ConflictLoadResult {
                request_id,
                project_id,
                rel_path: rel_owned,
                parsed,
            });
            ctx_clone.request_repaint();
        });
        self.conflicts.active_idx = 0;
        self.conflicts.pending_scroll = None;
    }

    pub(crate) fn drain_conflict_loads(&mut self) {
        while let Ok(res) = self.conflicts.load_rx.try_recv() {
            let key = (res.project_id, res.rel_path.clone());
            self.conflicts.in_flight_loads.remove(&key);
            if !self.task_coord.is_read_current(
                ReadSlot::ConflictLoad,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::ConflictLoad, res.request_id);
            self.conflicts.files_cache.insert(res.rel_path, res.parsed);
        }
    }

    pub(crate) fn ensure_selected_conflict_loaded(&mut self, ctx: &egui::Context) {
        let Some(rel_path) = self.conflicts.selected_file.clone() else {
            return;
        };
        let Some(project_id) = self.workspace.selected_project_id else {
            return;
        };
        if self.conflicts.files_cache.contains_key(&rel_path) {
            return;
        }
        if self
            .conflicts
            .in_flight_loads
            .contains(&(project_id, rel_path.clone()))
        {
            return;
        }
        self.reload_conflict_file_from_disk(ctx, &rel_path);
    }

    pub(crate) fn open_conflict_resolver_for(
        &mut self,
        ctx: &egui::Context,
        rel_path: Option<String>,
    ) {
        self.active_view = MainWorkspaceView::MergeConflicts;
        if let Some(p) = rel_path {
            self.conflicts.selected_file = Some(p);
            self.conflicts.active_idx = 0;
            self.conflicts.pending_scroll = None;
        } else if self.conflicts.selected_file.is_none() {
            self.conflicts.selected_file = self
                .conflicts
                .merge_state
                .conflicted_files
                .first()
                .map(|f| f.path.clone());
            self.conflicts.active_idx = 0;
            self.conflicts.pending_scroll = None;
        }
        self.ensure_selected_conflict_loaded(ctx);
    }

    pub(crate) fn spawn_save_conflict_resolution(
        &mut self,
        ctx: &egui::Context,
        rel_path: String,
        content: String,
        stage_after_write: bool,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let (expected_fp, sent_revision) = self
            .conflicts
            .files_cache
            .get(&rel_path)
            .map(|c| {
                (
                    c.ack_external_fingerprint
                        .clone()
                        .or_else(|| c.disk_fingerprint.clone()),
                    c.edit_revision,
                )
            })
            .unwrap_or((None, 0));

        // Do NOT clear cached.dirty optimistically: only mark saved after confirmed write success.
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.conflicts.save_tx.clone();
        let ctx_clone = ctx.clone();
        let lang = if i18n::is_es() {
            i18n::Lang::Es
        } else {
            i18n::Lang::En
        };

        std::thread::spawn(move || {
            let outcome = match git::resolve_file_write_and_stage_checked(
                &repo_path,
                &rel_path,
                &content,
                stage_after_write,
                expected_fp.as_ref(),
            ) {
                Ok(new_fingerprint) => {
                    let toast = if stage_after_write {
                        i18n::tr(
                            lang,
                            "Archivo guardado y marcado como resuelto",
                            "File saved and marked resolved",
                        )
                    } else {
                        i18n::tr(lang, "Borrador guardado en disco", "Draft saved to disk")
                    };
                    ConflictSaveOutcome::Saved {
                        staged: stage_after_write,
                        new_fingerprint,
                        toast: toast.to_string(),
                    }
                }
                Err(git::ConflictResolveError::ExternalModification {
                    current_fingerprint,
                }) => ConflictSaveOutcome::ExternalModification {
                    message: git::ConflictResolveError::ExternalModification {
                        current_fingerprint: current_fingerprint.clone(),
                    }
                    .to_string(),
                    current_fingerprint,
                },
                Err(git::ConflictResolveError::StageFailedAfterWrite {
                    stage_error,
                    new_fingerprint,
                }) => ConflictSaveOutcome::StageFailedAfterWrite {
                    message: git::ConflictResolveError::StageFailedAfterWrite {
                        stage_error,
                        new_fingerprint: new_fingerprint.clone(),
                    }
                    .to_string(),
                    new_fingerprint,
                },
                Err(err) => ConflictSaveOutcome::WriteFailed(err.to_string()),
            };
            let _ = tx.send(ConflictSaveResult {
                request_id,
                project_id,
                rel_path,
                sent_revision,
                outcome,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn drain_conflict_saves(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.conflicts.save_rx.try_recv() {
            let matched = self
                .task_coord
                .complete_action(res.project_id, res.request_id);
            self.sync_action_busy_view();
            if !matched || self.workspace.selected_project_id != Some(res.project_id) {
                continue;
            }
            match res.outcome {
                ConflictSaveOutcome::Saved {
                    staged,
                    new_fingerprint,
                    toast,
                } => {
                    if let Some(cached) = self.conflicts.files_cache.get_mut(&res.rel_path) {
                        if cached.edit_revision == res.sent_revision {
                            cached.dirty = false;
                        }
                        cached.disk_fingerprint = new_fingerprint;
                        cached.ack_external_fingerprint = None;
                        cached.stage_failed_after_write = false;
                    }
                    self.error = None;
                    self.show_toast(toast);
                    if staged {
                        self.refresh_current_project(false, Some(ctx));
                        if self.branches.show_modal {
                            self.spawn_branch_list(ctx);
                        }
                        if self.active_view == MainWorkspaceView::BranchGraph {
                            self.spawn_graph_load(ctx);
                        }
                    }
                }
                ConflictSaveOutcome::WriteFailed(err) => {
                    // Keep cached.dirty = true so the user does not lose edits or the Save Draft button.
                    self.error = Some(err);
                }
                ConflictSaveOutcome::ExternalModification {
                    message,
                    current_fingerprint,
                } => {
                    if let Some(cached) = self.conflicts.files_cache.get_mut(&res.rel_path) {
                        cached.dirty = true;
                        cached.ack_external_fingerprint = Some(current_fingerprint);
                    }
                    self.error = Some(message);
                }
                ConflictSaveOutcome::StageFailedAfterWrite {
                    message,
                    new_fingerprint,
                } => {
                    if let Some(cached) = self.conflicts.files_cache.get_mut(&res.rel_path) {
                        if cached.edit_revision == res.sent_revision {
                            cached.dirty = false;
                        }
                        cached.disk_fingerprint = new_fingerprint;
                        cached.ack_external_fingerprint = None;
                        cached.stage_failed_after_write = true;
                    }
                    self.error = Some(message);
                    self.refresh_current_project(false, Some(ctx));
                }
            }
        }
    }

    pub(crate) fn spawn_resolve_delete_modify(
        &mut self,
        ctx: &egui::Context,
        rel_path: String,
        resolution: DeleteModifyResolution,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();
        let lang = if is_es {
            i18n::Lang::Es
        } else {
            i18n::Lang::En
        };

        std::thread::spawn(move || {
            let res = match git::resolve_delete_modify_conflict(&repo_path, &rel_path, resolution) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: i18n::tr(
                        lang,
                        "Conflicto resuelto y agregado al stage",
                        "Conflict resolved and staged",
                    )
                    .to_string(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_continue_merge(
        &mut self,
        ctx: &egui::Context,
        op: MergeOperationKind,
        commit_message: Option<String>,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let action_label: Option<String> = Some(if i18n::is_es() {
            format!("Finalizando operación ({})...", op.label())
        } else {
            format!("Finalizing operation ({})...", op.label())
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        if let Some(operation) = self.branches.merge_operation.as_mut() {
            use crate::features::branches::MergeOperationPhase as Phase;
            operation.request_id = request_id;
            operation.pending_transition = Some((operation.phase, Phase::Completed));
            operation.phase = Phase::Executing;
        }
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::continue_merge_operation(&repo_path, op, commit_message.as_deref())
            {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: true,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_abort_merge(&mut self, ctx: &egui::Context, op: MergeOperationKind) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let action_label: Option<String> = Some(if i18n::is_es() {
            format!("Abortando operación ({})...", op.label())
        } else {
            format!("Aborting operation ({})...", op.label())
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        if let Some(operation) = self.branches.merge_operation.as_mut() {
            use crate::features::branches::MergeOperationPhase as Phase;
            operation.request_id = request_id;
            operation.pending_transition = Some((operation.phase, Phase::Aborted));
            operation.phase = Phase::Executing;
        }
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::abort_merge_operation(&repo_path, op) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn request_continue_merge(&mut self, ctx: &egui::Context) {
        let Some(op) = self.conflicts.merge_state.operation else {
            return;
        };
        if op == MergeOperationKind::Merge {
            self.conflicts.confirm_finish_merge = Some(FinishMergeModalState {
                operation: op,
                commit_message: self
                    .conflicts
                    .merge_state
                    .default_merge_msg
                    .clone()
                    .unwrap_or_default(),
            });
        } else {
            self.spawn_continue_merge(ctx, op, None);
        }
    }

    pub(crate) fn handle_merge_view_action(
        &mut self,
        ctx: &egui::Context,
        action: MergeViewAction,
    ) {
        match action {
            MergeViewAction::BackToChanges => {
                self.active_view = MainWorkspaceView::Changes;
            }
            MergeViewAction::SelectFile(rel) => {
                self.conflicts.selected_file = Some(rel);
                self.conflicts.active_idx = 0;
                self.conflicts.pending_scroll = None;
                self.ensure_selected_conflict_loaded(ctx);
            }
            MergeViewAction::ReloadFile(rel) => {
                self.reload_conflict_file_from_disk(ctx, &rel);
            }
            MergeViewAction::SaveAndStage { rel_path, content } => {
                self.spawn_save_conflict_resolution(ctx, rel_path, content, true);
            }
            MergeViewAction::SaveDraftOnly { rel_path, content } => {
                self.spawn_save_conflict_resolution(ctx, rel_path, content, false);
            }
            MergeViewAction::ResolveDeleteModify {
                rel_path,
                resolution,
            } => {
                self.spawn_resolve_delete_modify(ctx, rel_path, resolution);
            }
            MergeViewAction::MarkResolvedWithoutWrite(rel) => {
                self.spawn_stage_file(ctx, rel);
            }
            MergeViewAction::OpenInEditor(rel) => {
                self.handle_card_action(ctx, DiffCardAction::OpenInEditor(rel));
            }
            MergeViewAction::OpenExplorer(rel) => {
                self.handle_card_action(ctx, DiffCardAction::OpenExplorer(rel));
            }
            MergeViewAction::CopyPath(rel) => {
                self.handle_card_action(ctx, DiffCardAction::CopyPath(rel));
            }
            MergeViewAction::ContinueOperation => {
                self.request_continue_merge(ctx);
            }
            MergeViewAction::AbortOperation => {
                self.conflicts.confirm_abort_merge = true;
            }
        }
    }
}
