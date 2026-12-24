use eframe::egui;

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::features::branches::{
    BranchActionResult, BranchListResult, CreateTagModalState, DeleteBranchModalState,
    MergeOperationDisplay, MergeOperationPhase,
};
use crate::features::changes::GitActionResult;
use crate::git::{self, BranchCatalog, MergeOutcome, PullOutcome};
use crate::i18n::{self, t};
use crate::jobs::ReadSlot;

pub(crate) struct CreateTagParams {
    pub(crate) name: String,
    pub(crate) target_ref: Option<String>,
    pub(crate) annotation: String,
    pub(crate) require_semver: bool,
    pub(crate) push_after_create: bool,
    pub(crate) remote_name: String,
}

pub(crate) fn format_remote_action_error(err: &git::RemoteActionError) -> String {
    if err.is_auth_or_timeout {
        if i18n::is_es() {
            format!(
                "No se pudo autenticar automáticamente con el remoto ({}). Usa el comando de abajo en tu Terminal.",
                err.message
            )
        } else {
            format!(
                "Could not authenticate automatically with remote ({}). Run the command below in your Terminal.",
                err.message
            )
        }
    } else {
        err.message.clone()
    }
}

impl GitDiffApp {
    pub(crate) fn clear_branches_state(&mut self) {
        self.branches.show_modal = false;
        self.branches.search.clear();
        self.branches.catalog = BranchCatalog::default();
        self.branches.is_loading = false;
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        self.branches.create_branch_modal = None;
        self.branches.rename_branch_modal = None;
        self.branches.delete_branch_modal = None;
        self.branches.create_tag_modal = None;
        self.branches.delete_tag_modal = None;
        self.branches.confirm_push_tag = None;
        self.branches.remote_form_modal = None;
        self.branches.confirm_delete_remote = None;
        self.branches.active_list_req_id = None;
    }

    pub(crate) fn spawn_switch_branch(
        &mut self,
        ctx: &egui::Context,
        branch: String,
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

        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::switch_branch(&repo_path, &branch, stash_first) {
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

    pub(crate) fn open_branches_modal(&mut self, ctx: &egui::Context) {
        if self.selected_project().is_none() {
            return;
        }
        self.branches.show_modal = true;
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        self.spawn_branch_list(ctx);
    }

    pub(crate) fn spawn_branch_list(&mut self, ctx: &egui::Context) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let (request_id, cancel) = self.task_coord.begin_read(ReadSlot::BranchList, project_id);
        self.branches.next_list_req_id = request_id;
        self.branches.active_list_req_id = Some(request_id);
        self.branches.is_loading = true;

        let tx = self.branches.list_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let catalog = git::list_branch_catalog(&repo_path);
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(BranchListResult {
                request_id,
                project_id,
                catalog,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn drain_branch_lists(&mut self) {
        while let Ok(res) = self.branches.list_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::BranchList,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::BranchList, res.request_id);
            self.branches.is_loading = false;
            match res.catalog {
                Ok(catalog) => {
                    self.changes.local_branches =
                        catalog.local.iter().map(|b| b.name.clone()).collect();
                    if let Some(tag_modal) = self.branches.create_tag_modal.as_mut() {
                        tag_modal.suggested_tags = git::suggest_next_semver_tags(&catalog.tags);
                    }
                    self.branches.catalog = catalog;
                }
                Err(e) => {
                    self.branches.error = Some(e);
                }
            }
        }
    }

    pub(crate) fn spawn_create_branch(
        &mut self,
        ctx: &egui::Context,
        name: String,
        base_ref: Option<String>,
        track_remote: bool,
        switch_after_create: bool,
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

        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::create_local_branch(
                &repo_path,
                &name,
                base_ref.as_deref(),
                switch_after_create,
                track_remote,
                stash_first,
            ) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: switch_after_create,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_rename_local_branch(
        &mut self,
        ctx: &egui::Context,
        old_name: String,
        new_name: String,
        remote_target: Option<(String, String)>,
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

        let remote_enabled = self.settings.enable_remote_branch_actions;
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match remote_target {
                Some((remote, remote_old_branch)) if remote_enabled => {
                    match git::rename_branch_with_remote(
                        &repo_path,
                        &old_name,
                        &new_name,
                        &remote,
                        &remote_old_branch,
                    ) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: None,
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                        Err(err) => BranchActionResult {
                            project_id,
                            success_toast: None,
                            error: Some(format_remote_action_error(&err)),
                            fallback_command: (!err.fallback_command.is_empty())
                                .then_some(err.fallback_command),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                    }
                }
                Some((remote, remote_old_branch)) => {
                    match git::rename_local_branch(&repo_path, &old_name, &new_name) {
                        Ok(msg) => {
                            let valid_new = new_name.trim();
                            let cmd = git::build_remote_rename_command(
                                &remote,
                                &remote_old_branch,
                                valid_new,
                                true,
                            );
                            BranchActionResult {
                                project_id,
                                success_toast: Some(msg),
                                error: Some(i18n::tr(
                                    if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                    "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas renombrar también en el remoto:",
                                    "Remote actions are disabled in Settings. Run this command if you also want to rename on the remote:",
                                ).to_string()),
                                fallback_command: Some(cmd),
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                    target_workspace_notice: false,
                            }
                        }
                        Err(e) => BranchActionResult {
                            project_id,
                            success_toast: None,
                            error: Some(e),
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: false,
                            refresh_branches: false,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                    }
                }
                None => match git::rename_local_branch(&repo_path, &old_name, &new_name) {
                    Ok(msg) => BranchActionResult {
                        project_id,
                        success_toast: Some(msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                    Err(e) => BranchActionResult {
                        project_id,
                        success_toast: None,
                        error: Some(e),
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: false,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_rename_remote_branch(
        &mut self,
        ctx: &egui::Context,
        remote: String,
        old_branch: String,
        new_branch: String,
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
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res =
                match git::rename_remote_branch_only(&repo_path, &remote, &old_branch, &new_branch)
                {
                    Ok(msg) => BranchActionResult {
                        project_id,
                        success_toast: Some(msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                    Err(err) => BranchActionResult {
                        project_id,
                        success_toast: None,
                        error: Some(format_remote_action_error(&err)),
                        fallback_command: (!err.fallback_command.is_empty())
                            .then_some(err.fallback_command),
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_delete_local_branch(
        &mut self,
        ctx: &egui::Context,
        branch: String,
        force: bool,
        remote_target: Option<(String, String)>,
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

        let remote_enabled = self.settings.enable_remote_branch_actions;
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match remote_target {
                Some((remote, remote_branch)) if remote_enabled => {
                    match git::delete_local_and_remote_branch(
                        &repo_path,
                        &branch,
                        force,
                        &remote,
                        &remote_branch,
                    ) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: None,
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                        Err(err) => {
                            let offer_force = if !force
                                && err.fallback_command.is_empty()
                                && git::is_unmerged_delete_error(&err.message)
                            {
                                Some((branch.clone(), Some((remote, remote_branch)), true))
                            } else {
                                None
                            };
                            BranchActionResult {
                                project_id,
                                success_toast: None,
                                error: Some(format_remote_action_error(&err)),
                                fallback_command: (!err.fallback_command.is_empty())
                                    .then_some(err.fallback_command),
                                offer_force_delete: offer_force,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                                target_workspace_notice: false,
                            }
                        }
                    }
                }
                Some((remote, remote_branch)) => {
                    match git::delete_local_branch(&repo_path, &branch, force) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: Some(i18n::tr(
                                if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas eliminarla también en el remoto:",
                                "Remote actions are disabled in Settings. Run this command if you also want to delete it on the remote:",
                            ).to_string()),
                            fallback_command: Some(git::build_remote_delete_command(
                                &remote,
                                &remote_branch,
                            )),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                    target_workspace_notice: false,
                        },
                        Err(e) => {
                            let offer_force = if !force && git::is_unmerged_delete_error(&e) {
                                Some((branch.clone(), Some((remote, remote_branch)), true))
                            } else {
                                None
                            };
                            BranchActionResult {
                                project_id,
                                success_toast: None,
                                error: Some(e),
                                fallback_command: None,
                                offer_force_delete: offer_force,
                                refresh_repo: false,
                                refresh_branches: false,
                                open_conflict_resolver: false,
                    target_workspace_notice: false,
                            }
                        }
                    }
                }
                None => match git::delete_local_branch(&repo_path, &branch, force) {
                    Ok(msg) => BranchActionResult {
                        project_id,
                        success_toast: Some(msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                    Err(e) => {
                        let offer_force = if !force && git::is_unmerged_delete_error(&e) {
                            Some((branch.clone(), None, false))
                        } else {
                            None
                        };
                        BranchActionResult {
                            project_id,
                            success_toast: None,
                            error: Some(e),
                            fallback_command: None,
                            offer_force_delete: offer_force,
                            refresh_repo: false,
                            refresh_branches: false,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        }
                    }
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_delete_remote_branch(
        &mut self,
        ctx: &egui::Context,
        remote: String,
        branch: String,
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
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::delete_remote_branch(&repo_path, &remote, &branch) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn default_remote_name(&self) -> Option<String> {
        self.branches
            .sync
            .default_remote
            .clone()
            .or_else(|| self.branches.catalog.remotes.first().cloned())
    }

    pub(crate) fn open_create_tag_modal(
        &mut self,
        ctx: &egui::Context,
        target_ref: Option<String>,
    ) {
        if self.selected_project().is_none() {
            return;
        }
        if self.branches.catalog.tags.is_empty() && !self.branches.is_loading {
            self.spawn_branch_list(ctx);
        }
        let suggested_tags = git::suggest_next_semver_tags(&self.branches.catalog.tags);
        self.branches.create_tag_modal = Some(CreateTagModalState {
            name: String::new(),
            target_ref,
            annotation: String::new(),
            require_semver: true,
            push_after_create: false,
            remote_name: self
                .default_remote_name()
                .unwrap_or_else(|| "origin".to_string()),
            suggested_tags,
        });
    }

    pub(crate) fn spawn_create_tag(&mut self, ctx: &egui::Context, params: CreateTagParams) {
        let CreateTagParams {
            name,
            target_ref,
            annotation,
            require_semver,
            push_after_create,
            remote_name,
        } = params;
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let remote_enabled = self.settings.enable_remote_branch_actions;
        let target_workspace_notice = !self.branches.show_modal;
        let action_label: Option<String> = Some(if push_after_create && remote_enabled {
            t("Creando y subiendo tag...", "Creating and pushing tag...").to_string()
        } else {
            t("Creando tag...", "Creating tag...").to_string()
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        if target_workspace_notice {
            self.branches.remote_sync_error = None;
            self.branches.remote_sync_fallback_cmd = None;
        } else {
            self.branches.error = None;
            self.branches.fallback_cmd = None;
        }
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();

        std::thread::spawn(move || {
            let clean_name = name.trim().to_string();
            let res = match git::create_tag(
                &repo_path,
                &clean_name,
                target_ref.as_deref(),
                Some(&annotation),
                require_semver,
            ) {
                Ok(created_msg) if push_after_create && remote_enabled => {
                    match git::push_tag(&repo_path, &remote_name, &clean_name) {
                        Ok(push_msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(format!("{created_msg} {push_msg}")),
                            error: None,
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice,
                        },
                        Err(err) => BranchActionResult {
                            project_id,
                            success_toast: Some(created_msg),
                            error: Some(format_remote_action_error(&err)),
                            fallback_command: (!err.fallback_command.is_empty())
                                .then_some(err.fallback_command),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice,
                        },
                    }
                }
                Ok(created_msg) if push_after_create => {
                    let cmd = git::build_push_tag_command(&remote_name, &clean_name);
                    BranchActionResult {
                        project_id,
                        success_toast: Some(created_msg),
                        error: Some(
                            i18n::tr(
                                if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                "El tag se creó en local. Las acciones remotas están desactivadas en Configuración; ejecuta este comando en tu terminal:",
                                "Tag created locally. Remote actions are disabled in Settings; run this command in your terminal:",
                            )
                            .to_string(),
                        ),
                        fallback_command: Some(cmd),
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice,
                    }
                }
                Ok(created_msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(created_msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_delete_tag(
        &mut self,
        ctx: &egui::Context,
        tag_name: String,
        remote_target: Option<String>,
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

        let remote_enabled = self.settings.enable_remote_branch_actions;
        let target_workspace_notice = !self.branches.show_modal;
        let action_label: Option<String> =
            Some(t("Eliminando tag...", "Deleting tag...").to_string());
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        if target_workspace_notice {
            self.branches.remote_sync_error = None;
            self.branches.remote_sync_fallback_cmd = None;
        } else {
            self.branches.error = None;
            self.branches.fallback_cmd = None;
        }
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();

        std::thread::spawn(move || {
            let res = match git::delete_local_tag(&repo_path, &tag_name) {
                Ok(local_msg) => match remote_target {
                    Some(remote) if remote_enabled => {
                        match git::delete_remote_tag(&repo_path, &remote, &tag_name) {
                            Ok(remote_msg) => BranchActionResult {
                                project_id,
                                success_toast: Some(format!("{local_msg} {remote_msg}")),
                                error: None,
                                fallback_command: None,
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                                target_workspace_notice,
                            },
                            Err(err) => BranchActionResult {
                                project_id,
                                success_toast: Some(local_msg),
                                error: Some(format_remote_action_error(&err)),
                                fallback_command: (!err.fallback_command.is_empty())
                                    .then_some(err.fallback_command),
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                                target_workspace_notice,
                            },
                        }
                    }
                    Some(remote) => {
                        let cmd = git::build_remote_delete_tag_command(&remote, &tag_name);
                        BranchActionResult {
                            project_id,
                            success_toast: Some(local_msg),
                            error: Some(
                                i18n::tr(
                                    if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                    "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas eliminar el tag en el remoto:",
                                    "Remote actions are disabled in Settings. Run this command if you also want to delete the tag on the remote:",
                                )
                                .to_string(),
                            ),
                            fallback_command: Some(cmd),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice,
                        }
                    }
                    None => BranchActionResult {
                        project_id,
                        success_toast: Some(local_msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice,
                    },
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_push_tag(&mut self, ctx: &egui::Context, remote: String, tag_name: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let target_workspace_notice = !self.branches.show_modal;
        if target_workspace_notice {
            self.branches.remote_sync_error = None;
            self.branches.remote_sync_fallback_cmd = None;
        } else {
            self.branches.error = None;
            self.branches.fallback_cmd = None;
        }

        if !self.settings.enable_remote_branch_actions {
            let msg = t(
                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                "Remote actions are disabled in Settings. Run this command in your terminal:",
            )
            .to_string();
            let cmd = git::build_push_tag_command(&remote, &tag_name);
            if target_workspace_notice {
                self.branches.remote_sync_error = Some(msg);
                self.branches.remote_sync_fallback_cmd = Some(cmd);
            } else {
                self.branches.error = Some(msg);
                self.branches.fallback_cmd = Some(cmd);
            }
            return;
        }

        let action_label: Option<String> = Some(if i18n::is_es() {
            format!("Subiendo tag '{tag_name}' a '{remote}'...")
        } else {
            format!("Pushing tag '{tag_name}' to '{remote}'...")
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::push_tag(&repo_path, &remote, &tag_name) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_push_all_tags(&mut self, ctx: &egui::Context, remote: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let target_workspace_notice = !self.branches.show_modal;
        if target_workspace_notice {
            self.branches.remote_sync_error = None;
            self.branches.remote_sync_fallback_cmd = None;
        } else {
            self.branches.error = None;
            self.branches.fallback_cmd = None;
        }

        if !self.settings.enable_remote_branch_actions {
            let msg = t(
                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                "Remote actions are disabled in Settings. Run this command in your terminal:",
            )
            .to_string();
            let cmd = git::build_push_all_tags_command(&remote);
            if target_workspace_notice {
                self.branches.remote_sync_error = Some(msg);
                self.branches.remote_sync_fallback_cmd = Some(cmd);
            } else {
                self.branches.error = Some(msg);
                self.branches.fallback_cmd = Some(cmd);
            }
            return;
        }

        let action_label: Option<String> = Some(if i18n::is_es() {
            format!("Subiendo todos los tags a '{remote}'...")
        } else {
            format!("Pushing all tags to '{remote}'...")
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::push_all_tags(&repo_path, &remote) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn remote_url_for_name(&self, remote_name: &str) -> Option<String> {
        let trimmed = remote_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(entry) = self
            .branches
            .catalog
            .remote_entries
            .iter()
            .find(|e| e.name == trimmed)
        {
            if !entry.push_url.trim().is_empty() {
                return Some(entry.push_url.clone());
            }
            if !entry.fetch_url.trim().is_empty() {
                return Some(entry.fetch_url.clone());
            }
        }
        if self.branches.sync.default_remote.as_deref() == Some(trimmed) {
            return self.branches.sync.default_remote_url.clone();
        }
        None
    }

    pub(crate) fn spawn_save_remote(
        &mut self,
        ctx: &egui::Context,
        editing_name: Option<String>,
        name: String,
        fetch_url: String,
        push_url: Option<String>,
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

        let action_label: Option<String> =
            Some(t("Guardando remoto...", "Saving remote...").to_string());
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let outcome = match editing_name {
                Some(old_name) => git::update_remote(
                    &repo_path,
                    &old_name,
                    &name,
                    &fetch_url,
                    push_url.as_deref(),
                ),
                None => git::add_remote(&repo_path, &name, &fetch_url, push_url.as_deref()),
            };
            let res = match outcome {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_remove_remote(&mut self, ctx: &egui::Context, remote_name: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let action_label: Option<String> =
            Some(t("Eliminando remoto...", "Removing remote...").to_string());
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::remove_remote(&repo_path, &remote_name) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_fetch_remote_prune(
        &mut self,
        ctx: &egui::Context,
        target_workspace_notice: bool,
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

        let action_label: Option<String> = Some(
            t(
                "Actualizando remotos (git fetch --all --prune)...",
                "Fetching all remotes (git fetch --all --prune)...",
            )
            .to_string(),
        );
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        if target_workspace_notice {
            self.branches.remote_sync_error = None;
            self.branches.remote_sync_fallback_cmd = None;
        } else {
            self.branches.error = None;
            self.branches.fallback_cmd = None;
        }
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::fetch_remote_prune(&repo_path, None) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_merge_branch(
        &mut self,
        ctx: &egui::Context,
        analysis: git::MergeAnalysis,
        strategy: git::MergeStrategy,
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

        let source_ref = analysis.source_ref.clone();
        let action_label: Option<String> = Some(if i18n::is_es() {
            format!("Ejecutando merge de '{source_ref}'...")
        } else {
            format!("Merging '{source_ref}'...")
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        self.branches.merge_operation = Some(MergeOperationDisplay {
            request_id,
            source: source_ref.clone(),
            target: analysis.target_ref.clone(),
            strategy,
            phase: MergeOperationPhase::Executing,
            message: None,
            pending_transition: None,
            total_conflicts: None,
        });
        self.branches.error = None;
        self.branches.fallback_cmd = None;
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::merge_analyzed(&repo_path, &analysis, strategy) {
                Ok(MergeOutcome::Merged { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Ok(MergeOutcome::Conflicts { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: true,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn spawn_pull_current_branch(&mut self, ctx: &egui::Context, rebase: bool) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.branches.remote_sync_error = None;
        self.branches.remote_sync_fallback_cmd = None;

        let (remote_opt, branch_opt) = if self.branches.sync.upstream.is_none() {
            (
                self.branches.sync.default_remote.clone(),
                (!self.branches.sync.branch.is_empty()).then(|| self.branches.sync.branch.clone()),
            )
        } else {
            (None, None)
        };

        if !self.settings.enable_remote_branch_actions {
            self.branches.remote_sync_error = Some(
                t(
                    "Las acciones de red están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                    "Network actions are disabled in Settings. Run this command in your terminal:",
                )
                .to_string(),
            );
            self.branches.remote_sync_fallback_cmd = Some(git::build_pull_command(
                rebase,
                remote_opt.as_deref(),
                branch_opt.as_deref(),
            ));
            return;
        }

        let action_label: Option<String> = Some(if rebase {
            t(
                "Descargando cambios (git pull --rebase)...",
                "Pulling changes (git pull --rebase)...",
            )
            .to_string()
        } else {
            t(
                "Descargando cambios (git pull)...",
                "Pulling changes (git pull)...",
            )
            .to_string()
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::pull_current_branch(
                &repo_path,
                rebase,
                remote_opt.as_deref(),
                branch_opt.as_deref(),
            ) {
                Ok(PullOutcome::Pulled { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
                Ok(PullOutcome::Conflicts { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: true,
                    target_workspace_notice: true,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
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

    pub(crate) fn spawn_push_current_branch(
        &mut self,
        ctx: &egui::Context,
        set_upstream_remote: Option<String>,
        follow_tags: bool,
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

        self.branches.remote_sync_error = None;
        self.branches.remote_sync_fallback_cmd = None;

        let branch_opt = if set_upstream_remote.is_some() && !self.branches.sync.branch.is_empty() {
            Some(self.branches.sync.branch.clone())
        } else {
            None
        };

        if !self.settings.enable_remote_branch_actions {
            self.branches.remote_sync_error = Some(
                t(
                    "Las acciones de red están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                    "Network actions are disabled in Settings. Run this command in your terminal:",
                )
                .to_string(),
            );
            self.branches.remote_sync_fallback_cmd = Some(git::build_push_command_with_options(
                set_upstream_remote.as_deref(),
                branch_opt.as_deref(),
                follow_tags,
            ));
            return;
        }

        let action_label: Option<String> = Some(if set_upstream_remote.is_some() {
            t(
                "Publicando rama y subiendo cambios (git push -u)...",
                "Publishing branch and pushing (git push -u)...",
            )
            .to_string()
        } else if follow_tags {
            t(
                "Subiendo cambios y tags al remoto (git push --follow-tags)...",
                "Pushing changes and tags to remote (git push --follow-tags)...",
            )
            .to_string()
        } else {
            t(
                "Subiendo cambios al remoto (git push)...",
                "Pushing changes to remote (git push)...",
            )
            .to_string()
        });
        let Some(request_id) = self.begin_project_action(project_id, action_label) else {
            return;
        };
        let tx = self.branches.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::push_current_branch_with_options(
                &repo_path,
                set_upstream_remote.as_deref(),
                branch_opt.as_deref(),
                follow_tags,
            ) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
            };
            let _ = tx.send((request_id, res));
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn drain_branch_actions(&mut self, ctx: &egui::Context) {
        while let Ok((request_id, res)) = self.branches.action_rx.try_recv() {
            let matched = self.task_coord.complete_action(res.project_id, request_id);
            self.sync_action_busy_view();
            if !matched || self.workspace.selected_project_id != Some(res.project_id) {
                continue;
            }
            if let Some(operation) = self
                .branches
                .merge_operation
                .as_mut()
                .filter(|op| op.request_id == request_id)
            {
                operation.message = res.error.clone().or_else(|| res.success_toast.clone());
                operation.phase = if res.error.is_some() {
                    MergeOperationPhase::Failed
                } else if res.open_conflict_resolver {
                    MergeOperationPhase::Conflicts
                } else if operation.strategy == git::MergeStrategy::Squash {
                    MergeOperationPhase::AwaitingCommit
                } else {
                    MergeOperationPhase::Completed
                };
            }
            if self
                .branches
                .merge_operation
                .as_ref()
                .is_some_and(|operation| {
                    operation.request_id == request_id
                        && operation.phase == MergeOperationPhase::Failed
                })
            {
                self.error = res.error.clone();
            }
            if res.target_workspace_notice {
                self.branches.remote_sync_error = res.error;
                self.branches.remote_sync_fallback_cmd = res.fallback_command;
            } else if let Some((branch, upstream_remote, also_delete_remote)) =
                res.offer_force_delete
            {
                self.branches.error = res.error;
                self.branches.delete_branch_modal = Some(DeleteBranchModalState::Local {
                    branch,
                    upstream_remote,
                    force: true,
                    also_delete_remote,
                    unmerged_hint: true,
                });
            } else {
                self.branches.error = res.error;
                self.branches.fallback_cmd = res.fallback_command;
            }

            if res.open_conflict_resolver {
                self.branches.show_modal = false;
                self.active_view = MainWorkspaceView::MergeConflicts;
                self.conflicts.files_cache.clear();
                self.conflicts.selected_file = None;
                self.conflicts.active_idx = 0;
                self.conflicts.pending_scroll = None;
            }
            let succeeded = res.success_toast.is_some();
            if let Some(toast) = res.success_toast {
                self.show_toast(toast);
            }
            if res.refresh_repo {
                self.refresh_current_project(false, Some(ctx));
            }
            if res.target_workspace_notice && succeeded && self.history.show_modal {
                self.spawn_history_load(ctx, false);
            }
            if res.refresh_branches && self.branches.show_modal {
                self.spawn_branch_list(ctx);
            }
            if res.refresh_repo && self.active_view == MainWorkspaceView::BranchGraph {
                self.spawn_graph_load(ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::features::branches::actions::format_remote_action_error;
    use crate::git::RemoteActionError;

    #[test]
    fn format_remote_action_error_distinguishes_auth_and_regular() {
        let normal = RemoteActionError {
            message: "non-fast-forward".to_string(),
            fallback_command: "git pull".to_string(),
            is_auth_or_timeout: false,
        };
        assert_eq!(format_remote_action_error(&normal), "non-fast-forward");

        let auth = RemoteActionError {
            message: "authentication failed".to_string(),
            fallback_command: "git push".to_string(),
            is_auth_or_timeout: true,
        };
        let formatted = format_remote_action_error(&auth);
        assert!(formatted.contains("authentication failed"));
        assert_ne!(formatted, "authentication failed");
    }
}
