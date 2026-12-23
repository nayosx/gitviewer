use std::collections::{HashMap, HashSet};

use eframe::egui;

use crate::app::GitDiffApp;
use crate::features::branches::BranchActionResult;
use crate::features::changes::GitActionResult;
use crate::features::changes::parser::parse_side_by_side_diff;
use crate::features::history::{
    CommitDetailResult, CommitDetailState, CommitDiffResult, HistoryLoadResult, StashListResult,
};
use crate::git::{self, CherryPickOutcome, LogCommit, ResetMode};
use crate::i18n;
use crate::jobs::ReadSlot;

impl GitDiffApp {
    pub(crate) fn clear_history_state(&mut self) {
        self.history.show_modal = false;
        self.history.search.clear();
        self.history.log_commits.clear();
        self.history.log_generation = self.history.log_generation.wrapping_add(1);
        self.history.cached_filtered_indices.clear();
        self.history.log_has_more = false;
        self.history.is_loading_log = false;
        self.history.error = None;
        self.history.stashes.clear();
        self.history.is_loading_stashes = false;
        self.history.stash_error = None;
        self.history.confirm_drop_stash = None;
        self.history.selected_commit_detail = None;
        self.history.confirm_rollback = None;
        self.history.confirm_revert = None;
        self.history.confirm_cherry_pick = None;
        self.history.show_stash_create_modal = false;
        self.changes.confirm_discard_file = None;
        self.branches.confirm_switch_branch = None;
        self.history.active_history_req_id = None;
        self.history.active_detail_req_id = None;
        self.history.active_stash_req_id = None;
    }

    pub(crate) fn spawn_create_stash(
        &mut self,
        ctx: &egui::Context,
        message: String,
        include_untracked: bool,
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

        std::thread::spawn(move || {
            let res = match git::create_manual_stash(&repo_path, &message, include_untracked) {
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

    pub(crate) fn open_history_modal(&mut self, ctx: &egui::Context) {
        self.history.show_modal = true;
        self.history.error = None;
        self.history.stash_error = None;
        self.spawn_history_load(ctx, false);
        self.spawn_stash_list(ctx);
    }

    pub(crate) fn spawn_history_load(&mut self, ctx: &egui::Context, append: bool) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let (request_id, cancel) = self
            .task_coord
            .begin_read(ReadSlot::HistoryLoad, project_id);
        self.history.next_history_req_id = request_id;
        self.history.active_history_req_id = Some(request_id);
        self.history.is_loading_log = true;
        self.history.error = None;

        let skip = if append {
            self.history.log_commits.len()
        } else {
            0
        };
        let limit = self.settings.log_page_size.clamp(1, 100);
        let tx = self.history.history_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let result = match git::get_commit_log(&repo_path, skip, limit) {
                Ok((commits, has_more)) => HistoryLoadResult {
                    request_id,
                    project_id,
                    append,
                    commits,
                    has_more,
                    error: None,
                },
                Err(e) => HistoryLoadResult {
                    request_id,
                    project_id,
                    append,
                    commits: Vec::new(),
                    has_more: false,
                    error: Some(e),
                },
            };
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(result);
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_stash_list(&mut self, ctx: &egui::Context) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let (request_id, cancel) = self.task_coord.begin_read(ReadSlot::StashList, project_id);
        self.history.next_stash_req_id = request_id;
        self.history.active_stash_req_id = Some(request_id);
        self.history.is_loading_stashes = true;
        self.history.stash_error = None;

        let tx = self.history.stash_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let stashes = git::list_stashes(&repo_path);
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(StashListResult {
                request_id,
                project_id,
                stashes,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn open_commit_detail(&mut self, ctx: &egui::Context, commit: LogCommit) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let (request_id, cancel) = self
            .task_coord
            .begin_read(ReadSlot::CommitDetail, project_id);
        self.history.next_detail_req_id = request_id;
        self.history.active_detail_req_id = Some(request_id);

        let full_hash = commit.full_hash.clone();
        self.history.selected_commit_detail = Some(CommitDetailState {
            commit: commit.clone(),
            details: None,
            diffs: Vec::new(),
            diff_loaded: false,
            is_loading_diff: false,
            diff_error: None,
            show_diff_preview: false,
            collapsed: HashMap::new(),
            expanded: HashSet::new(),
            is_loading: true,
            error: None,
        });

        let tx = self.history.detail_tx.clone();
        let ctx_clone = ctx.clone();
        let hash_for_thread = full_hash.clone();
        let gate = self.task_coord.read_gate();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let details = git::get_commit_metadata(&repo_path, &hash_for_thread);
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(CommitDetailResult {
                request_id,
                project_id,
                full_hash,
                details,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_commit_diff_load(&mut self, ctx: &egui::Context, full_hash: String) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };
        let status_map: HashMap<String, String> = self
            .history
            .selected_commit_detail
            .as_ref()
            .and_then(|s| s.details.as_ref())
            .map(|d| {
                d.files
                    .iter()
                    .map(|f| (f.path.clone(), f.status.clone()))
                    .collect()
            })
            .unwrap_or_default();

        if let Some(state) = self.history.selected_commit_detail.as_mut()
            && state.commit.full_hash == full_hash
        {
            state.is_loading_diff = true;
            state.diff_error = None;
        }

        let (request_id, cancel) = self
            .task_coord
            .begin_read(ReadSlot::CommitDiffLoad, project_id);
        let tx = self.history.detail_diff_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();
        let hash_for_thread = full_hash.clone();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let diffs = git::get_commit_diff_raw(&repo_path, &hash_for_thread)
                .map(|raw| parse_side_by_side_diff(&raw, &status_map, false));
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(CommitDiffResult {
                request_id,
                project_id,
                full_hash,
                diffs,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_rollback(
        &mut self,
        ctx: &egui::Context,
        commit: LogCommit,
        mode: ResetMode,
        stash_first: bool,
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
            format!(
                "Ejecutando rollback a {} ({})...",
                commit.short_hash,
                mode.flag()
            )
        } else {
            format!("Rolling back to {} ({})...", commit.short_hash, mode.flag())
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::rollback_to_commit(
                &repo_path,
                &commit.full_hash,
                &commit.short_hash,
                mode,
                stash_first,
            ) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: true,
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

    pub(crate) fn spawn_revert(
        &mut self,
        ctx: &egui::Context,
        commit: LogCommit,
        stash_first: bool,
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
            format!("Revirtiendo commit {}...", commit.short_hash)
        } else {
            format!("Reverting commit {}...", commit.short_hash)
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::revert_commit(
                &repo_path,
                &commit.full_hash,
                &commit.short_hash,
                commit.is_merge,
                stash_first,
            ) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: true,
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

    pub(crate) fn spawn_apply_stash(
        &mut self,
        ctx: &egui::Context,
        stash_ref: String,
        drop_after: bool,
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

        std::thread::spawn(move || {
            let res = match git::apply_stash(&repo_path, &stash_ref, drop_after) {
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
                    refresh_history: true,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_drop_stash(&mut self, ctx: &egui::Context, stash_ref: String) {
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
        std::thread::spawn(move || {
            let res = match git::drop_stash(&repo_path, &stash_ref) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("Respaldo {stash_ref} eliminado.")
                    } else {
                        format!("Backup {stash_ref} deleted.")
                    },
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

    pub(crate) fn drain_history_loads(&mut self) {
        while let Ok(res) = self.history.history_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::HistoryLoad,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::HistoryLoad, res.request_id);
            self.history.is_loading_log = false;
            self.history.error = res.error;
            self.history.log_has_more = res.has_more;
            if res.append {
                self.history.log_commits.extend(res.commits);
            } else {
                self.history.log_commits = res.commits;
            }
            self.history.log_generation = self.history.log_generation.wrapping_add(1);
        }
    }

    pub(crate) fn drain_commit_details(&mut self) {
        while let Ok(res) = self.history.detail_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::CommitDetail,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::CommitDetail, res.request_id);
            if let Some(state) = self.history.selected_commit_detail.as_mut() {
                if state.commit.full_hash != res.full_hash {
                    continue;
                }
                state.is_loading = false;
                match res.details {
                    Ok(d) => {
                        state.details = Some(d);
                        state.error = None;
                    }
                    Err(e) => {
                        state.error = Some(e);
                    }
                }
            }
        }
    }

    pub(crate) fn drain_commit_diffs(&mut self) {
        while let Ok(res) = self.history.detail_diff_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::CommitDiffLoad,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::CommitDiffLoad, res.request_id);
            if let Some(state) = self.history.selected_commit_detail.as_mut()
                && state.commit.full_hash == res.full_hash
            {
                state.is_loading_diff = false;
                match res.diffs {
                    Ok(diffs) => {
                        state.diffs = diffs;
                        state.diff_loaded = true;
                        state.diff_error = None;
                    }
                    Err(e) => {
                        state.diff_error = Some(e);
                    }
                }
            }
        }
    }

    pub(crate) fn drain_stash_lists(&mut self) {
        while let Ok(res) = self.history.stash_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::StashList,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::StashList, res.request_id);
            self.history.is_loading_stashes = false;
            match res.stashes {
                Ok(list) => {
                    self.history.stashes = list;
                    self.history.stash_error = None;
                }
                Err(e) => {
                    self.history.stash_error = Some(e);
                }
            }
        }
    }

    pub(crate) fn drain_rollback_remote_checks(&mut self) {
        while let Ok(res) = self.history.rollback_remote_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::RollbackRemoteCheck,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::RollbackRemoteCheck, res.request_id);
            if let Some(state) = self.history.confirm_rollback.as_mut()
                && state.commit.full_hash == res.full_hash
            {
                state.on_remote = res.on_remote;
            }
        }
    }

    pub(crate) fn spawn_cherry_pick(
        &mut self,
        ctx: &egui::Context,
        commit: LogCommit,
        stash_first: bool,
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
            format!("Aplicando cherry-pick de {}...", commit.short_hash)
        } else {
            format!("Applying cherry-pick for {}...", commit.short_hash)
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        self.branches.remote_sync_error = None;
        self.branches.remote_sync_fallback_cmd = None;

        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::cherry_pick_commit(
                &repo_path,
                &commit.full_hash,
                &commit.short_hash,
                commit.is_merge,
                stash_first,
            ) {
                Ok(CherryPickOutcome::Applied { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
                Ok(CherryPickOutcome::Conflicts { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: false,
                    open_conflict_resolver: true,
                    target_workspace_notice: true,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }
}
