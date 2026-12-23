use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::features::changes::diff_view::DiffCardAction;
use crate::features::changes::parser::{
    self as diff_parser, FileDiff, RowType, SideBySideRow, UnifiedRow, parse_side_by_side_diff,
    untracked_to_file_diffs,
};
use crate::features::changes::{DiscardConfirmState, GitActionResult, RepoLoadResult, StageFilter};
use crate::features::search::{self, SearchScope};
use crate::git::executor as git_exec;
use crate::git::paths as repo_path;
use crate::git::{self, RepoMergeState, WorkingDiff};
use crate::i18n::{self, t};
use crate::jobs::{ReadSlot, RepoLoadDecision};
use crate::platform;

pub(crate) fn migrate_collapse_state_for_refresh(
    collapsed_files: &mut HashMap<(bool, String), bool>,
    expanded_large_files: &mut HashSet<(bool, String)>,
    new_diffs: &[FileDiff],
) {
    if collapsed_files.is_empty() && expanded_large_files.is_empty() {
        return;
    }
    let new_keys: HashSet<(bool, String)> = new_diffs
        .iter()
        .map(|f| (f.is_staged, f.file_path.clone()))
        .collect();

    let mut collapsed_migrations: Vec<((bool, String), (bool, String), bool)> = Vec::new();
    for (is_staged, path) in &new_keys {
        let key = (*is_staged, path.clone());
        if collapsed_files.contains_key(&key) {
            continue;
        }
        let opposite = (!*is_staged, path.clone());
        if !new_keys.contains(&opposite) {
            if let Some(&prev_state) = collapsed_files.get(&opposite) {
                collapsed_migrations.push((opposite, key, prev_state));
            }
        }
    }
    for (old_key, new_key, state) in collapsed_migrations {
        collapsed_files.remove(&old_key);
        collapsed_files.insert(new_key, state);
    }

    let mut expanded_migrations: Vec<((bool, String), (bool, String))> = Vec::new();
    for (is_staged, path) in &new_keys {
        let key = (*is_staged, path.clone());
        if expanded_large_files.contains(&key) {
            continue;
        }
        let opposite = (!*is_staged, path.clone());
        if !new_keys.contains(&opposite) && expanded_large_files.contains(&opposite) {
            expanded_migrations.push((opposite, key));
        }
    }
    for (old_key, new_key) in expanded_migrations {
        expanded_large_files.remove(&old_key);
        expanded_large_files.insert(new_key);
    }

    // Prune stale keys for files no longer present in the diff to prevent unbounded growth.
    collapsed_files.retain(|k, _| new_keys.contains(k));
    expanded_large_files.retain(|k| new_keys.contains(k));
}

pub(crate) fn build_working_file_diffs(wd: &WorkingDiff) -> Vec<FileDiff> {
    let mut unstaged_status_map = HashMap::with_capacity(wd.files.len());
    let mut staged_status_map = HashMap::with_capacity(wd.files.len());
    for f in &wd.files {
        if f.is_unstaged() {
            unstaged_status_map.insert(f.path.clone(), f.unstaged_status_label());
        }
        if f.is_staged() {
            staged_status_map.insert(f.path.clone(), f.staged_status_label());
        }
    }

    let mut diffs = Vec::new();
    if !wd.unstaged_diff.trim().is_empty() {
        diffs.extend(parse_side_by_side_diff(
            &wd.unstaged_diff,
            &unstaged_status_map,
            false,
        ));
    }
    if !wd.staged_diff.trim().is_empty() {
        diffs.extend(parse_side_by_side_diff(
            &wd.staged_diff,
            &staged_status_map,
            true,
        ));
    }
    if !wd.untracked_files.is_empty() {
        diffs.extend(untracked_to_file_diffs(&wd.untracked_files));
    }

    let present_paths: HashSet<String> = diffs.iter().map(|d| d.file_path.clone()).collect();
    let mut conflict_cards = Vec::new();
    for f in &wd.files {
        if f.is_conflicted() && !present_paths.contains(&f.path) {
            let msg = t(
                "Archivo en conflicto — haz clic en 'Resolver conflicto' para fusionarlo",
                "Conflicted file — click 'Resolve conflict' to merge",
            )
            .to_string();
            conflict_cards.push(FileDiff {
                file_path: f.path.clone(),
                status: f.status.clone(),
                is_staged: false,
                kind: diff_parser::FileDiffKind::Text,
                rows: vec![SideBySideRow {
                    left_num: None,
                    left_text: msg.clone(),
                    left_type: RowType::Hunk,
                    left_parts: None,
                    right_num: None,
                    right_text: msg.clone(),
                    right_type: RowType::Hunk,
                    right_parts: None,
                }],
                unified_rows: vec![UnifiedRow {
                    old_num: None,
                    new_num: None,
                    prefix: ' ',
                    text: msg.clone(),
                    row_type: RowType::Hunk,
                    parts: None,
                }],
                max_col_chars: msg.chars().count(),
                max_unified_chars: msg.chars().count(),
                additions: 0,
                deletions: 0,
            });
        }
    }
    if !conflict_cards.is_empty() {
        conflict_cards.extend(diffs);
        return conflict_cards;
    }

    diffs
}

impl GitDiffApp {
    pub(crate) fn toggle_staged_files_collapsed(&mut self) {
        self.settings.staged_files_collapsed = !self.settings.staged_files_collapsed;
        if let Err(e) = self.db.set_setting(
            "staged_files_collapsed",
            &self.settings.staged_files_collapsed.to_string(),
        ) {
            self.error = Some(e);
        }
    }

    pub(crate) fn spawn_repo_load(
        &mut self,
        ctx: Option<&egui::Context>,
        project_id: i64,
        path: String,
        ignore_whitespace: bool,
    ) {
        let (request_id, cancel) =
            match self
                .task_coord
                .request_repo_load(project_id, path.clone(), ignore_whitespace)
            {
                RepoLoadDecision::SpawnNow { task_id, cancel } => (task_id, cancel),
                RepoLoadDecision::Coalesced => {
                    self.is_loading_repo = true;
                    return;
                }
            };
        self.next_load_request_id = request_id;
        self.active_load_request_id = Some(request_id);
        self.is_loading_repo = true;
        if let Some(c) = ctx {
            c.request_repaint();
        }

        let tx = self.load_tx.clone();
        let ctx_clone = ctx.cloned();
        let gate = self.task_coord.read_gate();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let (branch_res, diff_res) = std::thread::scope(|scope| {
                let branch_handle =
                    scope.spawn(|| git::load_repo_branch_summary(&path, Some(&cancel)));
                let diff_res =
                    git::get_working_diff_with_cancel(&path, ignore_whitespace, Some(&cancel));
                let branch_res = branch_handle.join().unwrap_or_else(|_| {
                    Err(git_exec::GitError::Execution {
                        exit_code: None,
                        message: "branch summary worker thread panicked".to_string(),
                    })
                });
                (branch_res, diff_res)
            });

            if matches!(branch_res, Err(git_exec::GitError::Cancelled))
                || matches!(diff_res, Err(git_exec::GitError::Cancelled))
                || cancel.is_cancelled()
            {
                return;
            }

            let (branch, branches, sync_status) = match branch_res {
                Ok(v) => v,
                Err(_) => (
                    "HEAD".to_string(),
                    Vec::new(),
                    git::BranchSyncStatus::default(),
                ),
            };
            let result = match diff_res {
                Ok(wd) => {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let merge_state = git::get_repo_merge_state(&path, &wd.files);
                    let file_diffs = build_working_file_diffs(&wd);
                    RepoLoadResult {
                        request_id,
                        project_id,
                        branch,
                        branches,
                        files: wd.files,
                        file_diffs,
                        merge_state,
                        sync_status,
                        error: None,
                    }
                }
                Err(git_exec::GitError::Cancelled) => return,
                Err(e) => RepoLoadResult {
                    request_id,
                    project_id,
                    branch,
                    branches,
                    files: Vec::new(),
                    file_diffs: Vec::new(),
                    merge_state: RepoMergeState::default(),
                    sync_status,
                    error: Some(e.to_string()),
                },
            };
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(result);
            if let Some(c) = ctx_clone {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn refresh_current_project(
        &mut self,
        clear_error: bool,
        ctx: Option<&egui::Context>,
    ) {
        let Some((project_id, path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };
        if clear_error {
            self.error = None;
        }
        if !Path::new(&path).join(".git").exists() {
            self.reload_projects();
            self.is_loading_repo = false;
            self.error = Some(
                t(
                    "La carpeta del proyecto ya no existe en disco.",
                    "The project folder no longer exists on disk.",
                )
                .to_string(),
            );
            return;
        }

        self.spawn_repo_load(ctx, project_id, path, self.settings.ignore_whitespace);
    }

    pub(crate) fn filtered_diff_indices(&self) -> Vec<usize> {
        let q = self.changes.file_filter.trim().to_lowercase();
        let filter_by_text = self.search.filter_diff_cards && !self.search.query.trim().is_empty();
        let st = self.changes.status_filter.as_str();
        self.changes
            .working_file_diffs
            .iter()
            .enumerate()
            .filter_map(|(idx, f)| {
                match self.changes.stage_filter {
                    StageFilter::All => {}
                    StageFilter::Unstaged if f.is_staged => return None,
                    StageFilter::Staged if !f.is_staged => return None,
                    _ => {}
                }
                if st != "ALL" && f.status != st {
                    return None;
                }
                if !q.is_empty() && !f.file_path.to_lowercase().contains(&q) {
                    return None;
                }
                if filter_by_text
                    && self
                        .search
                        .diff_per_file_counts
                        .get(&(f.is_staged, f.file_path.clone()))
                        .copied()
                        .unwrap_or(0)
                        == 0
                {
                    return None;
                }
                Some(idx)
            })
            .collect()
    }

    pub(crate) fn is_file_diff_collapsed(&self, file: &FileDiff) -> bool {
        self.changes
            .collapsed_files
            .get(&(file.is_staged, file.file_path.clone()))
            .copied()
            .unwrap_or(self.changes.default_collapsed)
    }

    pub(crate) fn are_filtered_diffs_all_collapsed(&self, filtered_indices: &[usize]) -> bool {
        if filtered_indices.is_empty() {
            return self.changes.default_collapsed;
        }
        filtered_indices
            .iter()
            .all(|&idx| self.is_file_diff_collapsed(&self.changes.working_file_diffs[idx]))
    }

    pub(crate) fn set_filtered_diffs_collapsed(
        &mut self,
        filtered_indices: &[usize],
        collapse: bool,
    ) {
        if filtered_indices.len() == self.changes.working_file_diffs.len() {
            self.changes.default_collapsed = collapse;
            self.changes.collapsed_files.clear();
            return;
        }

        let filtered_set: HashSet<usize> = filtered_indices.iter().copied().collect();
        let prev_default = self.changes.default_collapsed;
        for (idx, f) in self.changes.working_file_diffs.iter().enumerate() {
            let key = (f.is_staged, f.file_path.clone());
            if filtered_set.contains(&idx) {
                self.changes.collapsed_files.remove(&key);
            } else {
                self.changes
                    .collapsed_files
                    .entry(key)
                    .or_insert(prev_default);
            }
        }
        self.changes.default_collapsed = collapse;
    }

    pub(crate) fn handle_card_action(&mut self, ctx: &egui::Context, action: DiffCardAction) {
        let Some(proj) = self.selected_project() else {
            return;
        };
        match action {
            DiffCardAction::OpenExplorer(rel) => {
                match repo_path::resolve_repo_path_for_external_open(&proj.record.path, &rel) {
                    Ok(full) => platform::open_in_explorer(&full.to_string_lossy()),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            DiffCardAction::OpenInEditor(rel) => {
                if let Some((_, cmd, args)) = self.settings.resolved_editor() {
                    match repo_path::resolve_repo_path_for_external_open(&proj.record.path, &rel) {
                        Ok(full) => {
                            let target = full.to_string_lossy().into_owned();
                            if let Err(e) = platform::open_in_editor(&cmd, &args, &target) {
                                self.error = Some(e);
                            }
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
            }
            DiffCardAction::CopyPath(rel) => {
                ctx.copy_text(rel.clone());
                self.copied_path = rel;
                self.copied_until = Some(Instant::now() + Duration::from_millis(1500));
                self.show_toast(t("Copiado al portapapeles", "Copied to clipboard"));
            }
            DiffCardAction::ToggleStageSelection(rel) => {
                if !self.staging.selected_files.remove(&rel) {
                    self.staging.selected_files.insert(rel);
                }
            }
            DiffCardAction::StageFile(rel) => {
                self.spawn_stage_file(ctx, rel);
            }
            DiffCardAction::UnstageFile(rel) => {
                self.spawn_unstage_file(ctx, rel);
            }
            DiffCardAction::DiscardFile { path, is_untracked } => {
                self.changes.confirm_discard_file = Some(DiscardConfirmState {
                    file_path: path,
                    is_untracked,
                    stash_first: false,
                });
            }
            DiffCardAction::ResolveConflict(rel) => {
                self.open_conflict_resolver_for(ctx, Some(rel));
            }
        }
    }

    pub(crate) fn spawn_stage_file(&mut self, ctx: &egui::Context, file_path: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.staging.show_panel = true;
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::stage_file(&repo_path, &file_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("Agregado al stage: {file_path}")
                    } else {
                        format!("Staged: {file_path}")
                    },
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

    pub(crate) fn spawn_unstage_file(&mut self, ctx: &egui::Context, file_path: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let old_path = self
            .changes
            .working_files
            .iter()
            .find(|f| f.path == file_path)
            .and_then(|f| f.old_path.clone());

        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::unstage_file(&repo_path, &file_path, old_path.as_deref()) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("Quitado del stage: {file_path}")
                    } else {
                        format!("Unstaged: {file_path}")
                    },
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

    pub(crate) fn spawn_unstage_all(&mut self, ctx: &egui::Context) {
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
            let res = match git::unstage_all(&repo_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: i18n::tr(
                        if is_es {
                            i18n::Lang::Es
                        } else {
                            i18n::Lang::En
                        },
                        "Se quitaron todos los archivos del stage",
                        "Unstaged all files",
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

    pub(crate) fn spawn_stage_all(&mut self, ctx: &egui::Context) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.staging.show_panel = true;
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::stage_all(&repo_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: i18n::tr(
                        if is_es {
                            i18n::Lang::Es
                        } else {
                            i18n::Lang::En
                        },
                        "Todos los cambios agregados al stage",
                        "Staged all changes",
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

    pub(crate) fn spawn_stage_selected(&mut self, ctx: &egui::Context) {
        if self.is_running_git_action || self.staging.selected_files.is_empty() {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let file_paths: Vec<String> = self
            .changes
            .working_files
            .iter()
            .filter(|file| {
                self.staging.selected_files.contains(&file.path)
                    && (file.is_unstaged() || file.index_status == '?')
            })
            .map(|file| file.path.clone())
            .collect();
        if file_paths.is_empty() {
            self.staging.selected_files.clear();
            return;
        }

        self.staging.show_panel = true;
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        self.staging.selection_pending = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();
        let count = file_paths.len();
        std::thread::spawn(move || {
            let res = match git::stage_files(&repo_path, &file_paths) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("{count} archivo(s) preparado(s) para el commit")
                    } else {
                        format!("Staged {count} file(s) for commit")
                    },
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

    pub(crate) fn spawn_discard_file(
        &mut self,
        ctx: &egui::Context,
        file_path: String,
        is_untracked: bool,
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
            let res = match git::discard_file_changes(
                &repo_path,
                &file_path,
                is_untracked,
                stash_first,
            ) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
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

    pub(crate) fn spawn_commit(&mut self, ctx: &egui::Context) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let message = self.staging.commit_message.clone();
        if message.trim().is_empty() {
            self.error = Some(
                t(
                    "Escribe un mensaje de commit antes de confirmar.",
                    "Write a commit message before committing.",
                )
                .to_string(),
            );
            return;
        }

        let amend = self.staging.commit_amend;
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();

        std::thread::spawn(move || {
            let res = match git::commit_staged_with_options(&repo_path, &message, amend) {
                Ok(summary) => GitActionResult {
                    project_id,
                    success_toast: if amend {
                        if is_es {
                            format!("Commit enmendado: {summary}")
                        } else {
                            format!("Commit amended: {summary}")
                        }
                    } else if is_es {
                        format!("Commit realizado: {summary}")
                    } else {
                        format!("Commit created: {summary}")
                    },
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

    pub(crate) fn drain_git_actions(&mut self, ctx: &egui::Context) {
        while let Ok((request_id, res)) = self.action_rx.try_recv() {
            let matched = self.task_coord.complete_action(res.project_id, request_id);
            self.sync_action_busy_view();
            if !matched || self.workspace.selected_project_id != Some(res.project_id) {
                continue;
            }
            if let Some(err) = res.error {
                self.staging.selection_pending = false;
                self.error = Some(err);
                if res.refresh_history && self.history.show_modal {
                    self.spawn_stash_list(ctx);
                }
            } else {
                if self.staging.selection_pending {
                    self.staging.selected_files.clear();
                    self.staging.selection_pending = false;
                }
                self.error = None;
                if res.clear_commit_message {
                    self.staging.commit_message.clear();
                    self.staging.commit_amend = false;
                }
                if res.close_commit_detail {
                    self.history.selected_commit_detail = None;
                }
                self.show_toast(res.success_toast);
                self.refresh_current_project(false, Some(ctx));
                if res.refresh_history && self.history.show_modal {
                    self.spawn_history_load(ctx, false);
                    self.spawn_stash_list(ctx);
                }
                if self.branches.show_modal {
                    self.spawn_branch_list(ctx);
                }
                if self.active_view == MainWorkspaceView::BranchGraph {
                    self.spawn_graph_load(ctx);
                }
            }
        }
    }

    pub(crate) fn drain_repo_loads(&mut self, ctx: &egui::Context) {
        let mut coalesced_next = None;
        while let Ok(res) = self.load_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::RepoLoad,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                let _ = self.task_coord.finish_repo_load(res.request_id);
                continue;
            }
            if let Some(pending) = self.task_coord.finish_repo_load(res.request_id) {
                coalesced_next = Some(pending);
            }

            self.is_loading_repo = false;
            self.error = res.error;
            let changed_count = res.files.len();
            self.changes.local_branches = res.branches;
            self.changes.working_files = res.files;
            self.staging.selected_files.retain(|path| {
                self.changes.working_files.iter().any(|file| {
                    file.path == *path && (file.is_unstaged() || file.index_status == '?')
                })
            });
            if self.error.is_none() {
                migrate_collapse_state_for_refresh(
                    &mut self.changes.collapsed_files,
                    &mut self.changes.expanded_large_files,
                    &res.file_diffs,
                );
            }
            self.changes.working_file_diffs = res.file_diffs;
            self.conflicts.merge_state = res.merge_state;
            self.branches.sync = res.sync_status;

            let conflicted_set: HashSet<&str> = self
                .conflicts
                .merge_state
                .conflicted_files
                .iter()
                .map(|f| f.path.as_str())
                .collect();
            self.conflicts
                .files_cache
                .retain(|path, _| conflicted_set.contains(path.as_str()));
            self.conflicts
                .expanded_contexts
                .retain(|(path, _)| conflicted_set.contains(path.as_str()));

            if self
                .conflicts
                .selected_file
                .as_deref()
                .is_none_or(|p| !conflicted_set.contains(p))
            {
                self.conflicts.selected_file = self
                    .conflicts
                    .merge_state
                    .conflicted_files
                    .first()
                    .map(|f| f.path.clone());
                self.conflicts.active_idx = 0;
                self.conflicts.pending_scroll = None;
            }

            if !self.conflicts.merge_state.is_active()
                && self.active_view == MainWorkspaceView::MergeConflicts
            {
                self.active_view = MainWorkspaceView::Changes;
            }
            if self.active_view == MainWorkspaceView::MergeConflicts {
                self.ensure_selected_conflict_loaded(ctx);
            }

            self.changes.diff_generation = self.changes.diff_generation.wrapping_add(1);
            self.search.cached_diff_counts_key = None;
            self.search.preview_cache = None;
            self.search.in_flight_preview_key = None;

            if !self.search.query.trim().is_empty() {
                if self.active_view == MainWorkspaceView::TextSearch
                    && self.search.options.scope == SearchScope::DiffOnly
                {
                    let trimmed = self.search.query.trim().to_string();
                    let opts = self.search.options.clone();
                    let (results, counts) = search::engine::search_in_diffs(
                        &self.changes.working_file_diffs,
                        &trimmed,
                        &opts,
                    );
                    self.search.cached_diff_counts_key = Some((
                        self.changes.diff_generation,
                        trimmed,
                        opts.case_sensitive,
                        opts.whole_word,
                        opts.diff_line_filter,
                        opts.exclude_enabled,
                        opts.exclude_patterns.trim().to_string(),
                    ));
                    self.search.diff_per_file_counts = counts;
                    self.search.results = results;
                    self.search.active_match_idx = if self.search.results.total_matches > 0 {
                        Some(0)
                    } else {
                        None
                    };
                    self.ensure_search_preview_loaded(ctx, false);
                } else {
                    self.ensure_diff_match_counts();
                }
            }

            if let Some(slot) = self
                .workspace
                .projects
                .iter_mut()
                .find(|p| p.record.id == res.project_id)
            {
                slot.branch = Some(res.branch);
                slot.changed_count = Some(changed_count);
                slot.exists_on_disk = true;
            }
        }
        if let Some(pending) = coalesced_next
            && self.workspace.selected_project_id == Some(pending.project_id)
        {
            self.spawn_repo_load(
                Some(ctx),
                pending.project_id,
                pending.path,
                pending.ignore_whitespace,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use crate::features::changes::actions::migrate_collapse_state_for_refresh;
    use crate::features::changes::parser::{FileDiff, FileDiffKind};

    fn dummy_diff(path: &str, is_staged: bool) -> FileDiff {
        FileDiff {
            file_path: path.to_string(),
            status: "M".to_string(),
            is_staged,
            kind: FileDiffKind::Text,
            rows: Vec::new(),
            unified_rows: Vec::new(),
            max_col_chars: 0,
            max_unified_chars: 0,
            additions: 0,
            deletions: 0,
        }
    }

    #[test]
    fn migrate_collapse_state_preserves_moved_and_prunes_removed() {
        let mut collapsed = HashMap::new();
        collapsed.insert((false, "src/a.rs".to_string()), true);
        collapsed.insert((false, "src/gone.rs".to_string()), true);

        let mut expanded = HashSet::new();
        expanded.insert((false, "src/a.rs".to_string()));
        expanded.insert((true, "src/removed_large.rs".to_string()));

        // a.rs moved from unstaged -> staged; gone.rs and removed_large.rs disappeared.
        let new_diffs = vec![
            dummy_diff("src/a.rs", true),
            dummy_diff("src/new.rs", false),
        ];
        migrate_collapse_state_for_refresh(&mut collapsed, &mut expanded, &new_diffs);

        assert_eq!(collapsed.get(&(true, "src/a.rs".to_string())), Some(&true));
        assert!(!collapsed.contains_key(&(false, "src/a.rs".to_string())));
        assert!(!collapsed.contains_key(&(false, "src/gone.rs".to_string())));
        assert!(expanded.contains(&(true, "src/a.rs".to_string())));
        assert!(!expanded.contains(&(true, "src/removed_large.rs".to_string())));
    }
}
