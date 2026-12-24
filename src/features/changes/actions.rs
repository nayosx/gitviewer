use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::cache::CacheInsertOutcome;
use crate::features::changes::diff_view::DiffCardAction;
#[cfg(test)]
use crate::features::changes::parser::untracked_to_file_diffs;
use crate::features::changes::parser::{
    self as diff_parser, DiffFileMeta, DiffLoadState, FileDiff, MAX_AUTO_DIFF_LINES,
    build_meta_from_working_summary, parse_side_by_side_diff, untracked_to_file_diff,
};
use crate::features::changes::{
    DiffBatchItem, DiffBatchResult, DiffCacheKey, DiscardConfirmState, EAGER_HYBRID_FILE_THRESHOLD,
    FilteredIndicesCacheKey, GitActionResult, MAX_SINGLE_DIFF_BYTES, RepoLoadResult, StageFilter,
};
use crate::features::search::SearchScope;
#[cfg(test)]
use crate::git::WorkingDiff;
use crate::git::executor as git_exec;
use crate::git::paths as repo_path;
use crate::git::{self, RepoMergeState};
use crate::i18n::{self, t};
use crate::jobs::{ReadSlot, RepoLoadDecision};
use crate::platform;

type FileCardKey = (bool, String);

pub(crate) fn migrate_collapse_state_for_refresh(
    collapsed_files: &mut HashMap<(bool, String), bool>,
    expanded_large_files: &mut HashSet<(bool, String)>,
    new_metas: &[DiffFileMeta],
) {
    if collapsed_files.is_empty() && expanded_large_files.is_empty() {
        return;
    }
    let new_keys: HashSet<(bool, String)> = new_metas
        .iter()
        .map(|f| (f.is_staged, f.file_path.clone()))
        .collect();

    let mut collapsed_migrations: Vec<(FileCardKey, FileCardKey, bool)> = Vec::new();
    for (is_staged, path) in &new_keys {
        let key = (*is_staged, path.clone());
        if collapsed_files.contains_key(&key) {
            continue;
        }
        let opposite = (!*is_staged, path.clone());
        if !new_keys.contains(&opposite)
            && let Some(&prev_state) = collapsed_files.get(&opposite)
        {
            collapsed_migrations.push((opposite, key, prev_state));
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

#[cfg(test)]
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
            );
            conflict_cards.push(FileDiff::from_single_message(
                f.path.clone(),
                f.status.clone(),
                false,
                diff_parser::FileDiffKind::Text,
                msg,
                diff_parser::RowType::Hunk,
                None,
            ));
        }
    }
    if !conflict_cards.is_empty() {
        conflict_cards.extend(diffs);
        return conflict_cards;
    }

    diffs
}

fn classify_loaded_diff(diff: FileDiff) -> (DiffLoadState, Option<Arc<FileDiff>>) {
    match &diff.kind {
        diff_parser::FileDiffKind::Binary => (DiffLoadState::Binary, None),
        diff_parser::FileDiffKind::TooLarge => (DiffLoadState::TooLarge, None),
        diff_parser::FileDiffKind::Error(e) => (DiffLoadState::Error(e.clone()), None),
        diff_parser::FileDiffKind::Unchanged => (DiffLoadState::Empty, None),
        diff_parser::FileDiffKind::Text => {
            if diff.unified_len() == 0 {
                (DiffLoadState::Empty, None)
            } else {
                (DiffLoadState::Loaded, Some(Arc::new(diff)))
            }
        }
    }
}

struct TrackedFetchItem {
    file_path: String,
    old_path: Option<String>,
    status: String,
}

fn push_unique_path(out: &mut Vec<String>, seen: &mut HashSet<String>, path: &str) {
    if !path.is_empty() && seen.insert(path.to_string()) {
        out.push(path.to_string());
    }
}

fn fetch_diff_batch_items(
    repo_path: &str,
    metas: &[DiffFileMeta],
    keys: &[(bool, String)],
    ignore_whitespace: bool,
    force_large: &HashSet<(bool, String)>,
    cancel: Option<&git_exec::CancelToken>,
) -> Result<Vec<DiffBatchItem>, git_exec::GitError> {
    let mut meta_map: HashMap<(bool, &str), &DiffFileMeta> = HashMap::with_capacity(metas.len());
    for m in metas {
        meta_map.insert((m.is_staged, m.file_path.as_str()), m);
    }

    let mut items = Vec::with_capacity(keys.len());
    let mut unstaged_items = Vec::new();
    let mut unstaged_paths = Vec::new();
    let mut unstaged_seen = HashSet::new();
    let mut unstaged_status = HashMap::new();
    let mut staged_items = Vec::new();
    let mut staged_paths = Vec::new();
    let mut staged_seen = HashSet::new();
    let mut staged_status = HashMap::new();
    let mut untracked_keys = Vec::new();

    for (is_staged, path) in keys {
        let Some(meta) = meta_map.get(&(*is_staged, path.as_str())).copied() else {
            items.push(DiffBatchItem {
                is_staged: *is_staged,
                file_path: path.clone(),
                state: DiffLoadState::Empty,
                diff: None,
            });
            continue;
        };
        if meta.is_conflicted {
            let msg = t(
                "Archivo en conflicto — haz clic en 'Resolver conflicto' para fusionarlo",
                "Conflicted file — click 'Resolve conflict' to merge",
            );
            let card = FileDiff::from_single_message(
                meta.file_path.clone(),
                meta.status.clone(),
                false,
                diff_parser::FileDiffKind::Text,
                msg,
                diff_parser::RowType::Hunk,
                None,
            );
            items.push(DiffBatchItem {
                is_staged: false,
                file_path: meta.file_path.clone(),
                state: DiffLoadState::Loaded,
                diff: Some(Arc::new(card)),
            });
            continue;
        }
        if meta.is_binary {
            items.push(DiffBatchItem {
                is_staged: meta.is_staged,
                file_path: meta.file_path.clone(),
                state: DiffLoadState::Binary,
                diff: None,
            });
            continue;
        }
        let forced = force_large.contains(&(*is_staged, path.clone()));
        if !forced && meta.estimated_lines > MAX_AUTO_DIFF_LINES {
            items.push(DiffBatchItem {
                is_staged: meta.is_staged,
                file_path: meta.file_path.clone(),
                state: DiffLoadState::TooLarge,
                diff: None,
            });
            continue;
        }
        if meta.is_untracked {
            untracked_keys.push((meta.is_staged, meta.file_path.clone(), forced));
        } else if meta.is_staged {
            if let Some(ref old) = meta.old_path {
                push_unique_path(&mut staged_paths, &mut staged_seen, old);
            }
            push_unique_path(&mut staged_paths, &mut staged_seen, &meta.file_path);
            staged_status.insert(meta.file_path.clone(), meta.status.clone());
            staged_items.push(TrackedFetchItem {
                file_path: meta.file_path.clone(),
                old_path: meta.old_path.clone(),
                status: meta.status.clone(),
            });
        } else {
            if let Some(ref old) = meta.old_path {
                push_unique_path(&mut unstaged_paths, &mut unstaged_seen, old);
            }
            push_unique_path(&mut unstaged_paths, &mut unstaged_seen, &meta.file_path);
            unstaged_status.insert(meta.file_path.clone(), meta.status.clone());
            unstaged_items.push(TrackedFetchItem {
                file_path: meta.file_path.clone(),
                old_path: meta.old_path.clone(),
                status: meta.status.clone(),
            });
        }
    }

    let (u_res, s_res) = match (!unstaged_paths.is_empty(), !staged_paths.is_empty()) {
        (true, true) => std::thread::scope(|scope| {
            let uh = scope.spawn(|| {
                git::get_files_diff_batch_with_cancel(
                    repo_path,
                    &unstaged_paths,
                    false,
                    ignore_whitespace,
                    cancel,
                )
            });
            let s = git::get_files_diff_batch_with_cancel(
                repo_path,
                &staged_paths,
                true,
                ignore_whitespace,
                cancel,
            );
            let u = uh.join().unwrap_or_else(|_| {
                Err(git_exec::GitError::Execution {
                    exit_code: None,
                    message: "diff batch worker thread panicked".to_string(),
                })
            });
            (Some(u), Some(s))
        }),
        (true, false) => (
            Some(git::get_files_diff_batch_with_cancel(
                repo_path,
                &unstaged_paths,
                false,
                ignore_whitespace,
                cancel,
            )),
            None,
        ),
        (false, true) => (
            None,
            Some(git::get_files_diff_batch_with_cancel(
                repo_path,
                &staged_paths,
                true,
                ignore_whitespace,
                cancel,
            )),
        ),
        (false, false) => (None, None),
    };

    let mut process_tracked =
        |req_items: &[TrackedFetchItem],
         status_map: &HashMap<String, String>,
         is_staged: bool,
         res: Result<String, git_exec::GitError>| {
            match res {
                Err(git_exec::GitError::Cancelled) => return Err(git_exec::GitError::Cancelled),
                Err(e) => {
                    let err_msg = e.to_string();
                    for item in req_items {
                        items.push(DiffBatchItem {
                            is_staged,
                            file_path: item.file_path.clone(),
                            state: DiffLoadState::Error(err_msg.clone()),
                            diff: None,
                        });
                    }
                }
                Ok(raw) => {
                    if raw.len() > MAX_SINGLE_DIFF_BYTES
                        && req_items.len() == 1
                        && !force_large.contains(&(is_staged, req_items[0].file_path.clone()))
                    {
                        items.push(DiffBatchItem {
                            is_staged,
                            file_path: req_items[0].file_path.clone(),
                            state: DiffLoadState::TooLarge,
                            diff: None,
                        });
                        return Ok(());
                    }

                    let mut parsed_vec = parse_side_by_side_diff(&raw, status_map, is_staged);
                    let had_raw_output = !raw.trim().is_empty();
                    let mut used = vec![false; parsed_vec.len()];

                    for req in req_items {
                        let matched_idx = parsed_vec
                            .iter()
                            .enumerate()
                            .position(|(i, d)| !used[i] && d.file_path == req.file_path)
                            .or_else(|| {
                                let old = req.old_path.as_deref()?;
                                parsed_vec.iter().enumerate().position(|(i, d)| {
                                    !used[i] && d.old_path.as_deref() == Some(old)
                                })
                            })
                            .or_else(|| {
                                (req_items.len() == 1
                                    && parsed_vec.len() == 1
                                    && !used[0]
                                    && had_raw_output)
                                    .then_some(0)
                            });

                        if let Some(idx) = matched_idx {
                            used[idx] = true;
                            let mut d = std::mem::replace(
                                &mut parsed_vec[idx],
                                FileDiff::empty(String::new(), String::new(), is_staged),
                            );
                            if d.file_path != req.file_path {
                                d.file_path = req.file_path.clone();
                            }
                            if d.old_path.is_none() && req.old_path.is_some() {
                                d.old_path = req.old_path.clone();
                            }
                            if d.status.is_empty() && !req.status.is_empty() {
                                d.status = req.status.clone();
                            }
                            let (state, diff) = classify_loaded_diff(d);
                            items.push(DiffBatchItem {
                                is_staged,
                                file_path: req.file_path.clone(),
                                state,
                                diff,
                            });
                        } else if had_raw_output && used.iter().any(|&u| !u) {
                            // Never hide an unassociated diff header as `Empty`.
                            items.push(DiffBatchItem {
                                is_staged,
                                file_path: req.file_path.clone(),
                                state: DiffLoadState::Error(
                                    t(
                                        "No se pudo asociar la salida de diff de Git con este archivo.",
                                        "Could not match Git diff output to this file.",
                                    )
                                    .to_string(),
                                ),
                                diff: None,
                            });
                        } else {
                            items.push(DiffBatchItem {
                                is_staged,
                                file_path: req.file_path.clone(),
                                state: DiffLoadState::Empty,
                                diff: None,
                            });
                        }
                    }
                }
            }
            Ok(())
        };

    if let Some(res) = u_res {
        process_tracked(&unstaged_items, &unstaged_status, false, res)?;
    }
    if let Some(res) = s_res {
        process_tracked(&staged_items, &staged_status, true, res)?;
    }

    for (is_staged, path, allow_large) in untracked_keys {
        if cancel.is_some_and(git_exec::CancelToken::is_cancelled) {
            return Err(git_exec::GitError::Cancelled);
        }
        match git::read_untracked_file_single_with_limit(repo_path, &path, allow_large) {
            Some(uf) => {
                let d = untracked_to_file_diff(&uf);
                let (state, diff) = classify_loaded_diff(d);
                items.push(DiffBatchItem {
                    is_staged,
                    file_path: path,
                    state,
                    diff,
                });
            }
            None => {
                items.push(DiffBatchItem {
                    is_staged,
                    file_path: path,
                    state: DiffLoadState::Empty,
                    diff: None,
                });
            }
        }
    }

    Ok(items)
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
            let (branch_res, summary_res) = std::thread::scope(|scope| {
                let branch_handle =
                    scope.spawn(|| git::load_repo_branches_and_remotes_fast(&path, Some(&cancel)));
                let summary_res =
                    git::get_working_summary_with_cancel(&path, ignore_whitespace, Some(&cancel));
                let branch_res = branch_handle.join().unwrap_or_else(|_| {
                    Err(git_exec::GitError::Execution {
                        exit_code: None,
                        message: "branch summary worker thread panicked".to_string(),
                    })
                });
                (branch_res, summary_res)
            });

            if matches!(branch_res, Err(git_exec::GitError::Cancelled))
                || matches!(summary_res, Err(git_exec::GitError::Cancelled))
                || cancel.is_cancelled()
            {
                return;
            }

            let (branches, remote_entries, branch_error) = match branch_res {
                Ok((b, r)) => (b, r, None),
                Err(e) => (Vec::new(), Vec::new(), Some(e.to_string())),
            };
            let remotes: Vec<String> = remote_entries.iter().map(|r| r.name.clone()).collect();
            let default_remote = if remotes.iter().any(|r| r == "origin") {
                Some("origin".to_string())
            } else {
                remotes.first().cloned()
            };

            let result = match summary_res {
                Ok(summary) => {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let merge_state = git::get_repo_merge_state(&path, &summary.files);
                    let active_remote_name = summary
                        .upstream
                        .as_deref()
                        .and_then(|up| git::parse_upstream_remote(up, &remotes).map(|(r, _)| r))
                        .or_else(|| default_remote.clone());
                    let default_remote_url = active_remote_name.as_deref().and_then(|rname| {
                        remote_entries
                            .iter()
                            .find(|e| e.name == rname)
                            .map(|e| e.fetch_url.clone())
                            .filter(|u| !u.is_empty())
                    });
                    let sync_branch = if summary.branch == "HEAD" {
                        String::new()
                    } else {
                        summary.branch.clone()
                    };
                    let sync_status = git::BranchSyncStatus {
                        branch: sync_branch,
                        upstream: summary.upstream.clone(),
                        default_remote,
                        default_remote_url,
                        ahead: summary.ahead,
                        behind: summary.behind,
                    };
                    let file_metas = build_meta_from_working_summary(&summary);

                    // Hybrid lazy strategy: for small repos (<= 12 files), fetch the first batch
                    // in the same background load so diffs appear without an extra round-trip.
                    let initial_diffs = if !file_metas.is_empty()
                        && file_metas.len() <= EAGER_HYBRID_FILE_THRESHOLD
                    {
                        let keys: Vec<(bool, String)> = file_metas
                            .iter()
                            .map(|m| (m.is_staged, m.file_path.clone()))
                            .collect();
                        let empty_force = HashSet::new();
                        match fetch_diff_batch_items(
                            &path,
                            &file_metas,
                            &keys,
                            ignore_whitespace,
                            &empty_force,
                            Some(&cancel),
                        ) {
                            Ok(items) => items
                                .into_iter()
                                .map(|it| (it.is_staged, it.file_path, it.state, it.diff))
                                .collect(),
                            Err(git_exec::GitError::Cancelled) => return,
                            Err(e) => {
                                let msg = e.to_string();
                                file_metas
                                    .iter()
                                    .map(|m| {
                                        (
                                            m.is_staged,
                                            m.file_path.clone(),
                                            DiffLoadState::Error(msg.clone()),
                                            None,
                                        )
                                    })
                                    .collect()
                            }
                        }
                    } else {
                        Vec::new()
                    };

                    RepoLoadResult {
                        request_id,
                        project_id,
                        branch: summary.branch,
                        branches,
                        files: summary.files,
                        file_metas,
                        initial_diffs,
                        merge_state,
                        sync_status,
                        ignore_whitespace,
                        error: branch_error,
                    }
                }
                Err(git_exec::GitError::Cancelled) => return,
                Err(e) => {
                    let msg = match branch_error {
                        Some(be) => format!("{} ({be})", e),
                        None => e.to_string(),
                    };
                    RepoLoadResult {
                        request_id,
                        project_id,
                        branch: "HEAD".to_string(),
                        branches,
                        files: Vec::new(),
                        file_metas: Vec::new(),
                        initial_diffs: Vec::new(),
                        merge_state: RepoMergeState::default(),
                        sync_status: git::BranchSyncStatus::default(),
                        ignore_whitespace,
                        error: Some(msg),
                    }
                }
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

    pub(crate) fn spawn_diff_batch_load(
        &mut self,
        ctx: &egui::Context,
        requested: Vec<(bool, String)>,
    ) {
        if requested.is_empty() {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let mut to_fetch = Vec::new();
        for key in requested {
            if self.changes.in_flight_diff_keys.contains(&key) {
                continue;
            }
            if !self.changes.force_load_large_files.contains(&key)
                && matches!(
                    self.changes.diff_load_states.get(&key),
                    Some(
                        DiffLoadState::Binary
                            | DiffLoadState::TooLarge
                            | DiffLoadState::Empty
                            | DiffLoadState::Loading
                            | DiffLoadState::Queued
                    )
                )
            {
                continue;
            }
            self.changes.in_flight_diff_keys.insert(key.clone());
            self.changes
                .diff_load_states
                .insert(key.clone(), DiffLoadState::Loading);
            to_fetch.push(key);
        }
        if to_fetch.is_empty() {
            return;
        }

        let request_id = self.changes.next_diff_batch_id;
        self.changes.next_diff_batch_id = request_id.wrapping_add(1).max(1);
        self.changes.active_diff_batch_ids.insert(request_id);

        let generation = self.changes.diff_generation;
        let ignore_whitespace = self.changes.loaded_ignore_whitespace;
        let key_set: HashSet<(bool, String)> = to_fetch.iter().cloned().collect();
        let metas: Vec<DiffFileMeta> = self
            .changes
            .working_file_metas
            .iter()
            .filter(|m| key_set.contains(&(m.is_staged, m.file_path.clone())))
            .cloned()
            .collect();
        let force_large: HashSet<(bool, String)> = to_fetch
            .iter()
            .filter(|k| self.changes.force_load_large_files.contains(*k))
            .cloned()
            .collect();

        let tx = self.changes.diff_batch_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();
        let cancel = self.changes.diff_batch_cancel.clone();

        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let items = match fetch_diff_batch_items(
                &repo_path,
                &metas,
                &to_fetch,
                ignore_whitespace,
                &force_large,
                Some(&cancel),
            ) {
                Ok(it) => it,
                Err(git_exec::GitError::Cancelled) => return,
                Err(e) => {
                    let msg = e.to_string();
                    to_fetch
                        .into_iter()
                        .map(|(is_staged, file_path)| DiffBatchItem {
                            is_staged,
                            file_path,
                            state: DiffLoadState::Error(msg.clone()),
                            diff: None,
                        })
                        .collect()
                }
            };
            let _ = tx.send(DiffBatchResult {
                request_id,
                project_id,
                generation,
                ignore_whitespace,
                items,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn drain_diff_batches(&mut self, _ctx: &egui::Context) {
        while let Ok(res) = self.changes.diff_batch_rx.try_recv() {
            let was_active = self.changes.active_diff_batch_ids.remove(&res.request_id);
            if !was_active
                || self.workspace.selected_project_id != Some(res.project_id)
                || self.changes.diff_generation != res.generation
                || self.changes.loaded_ignore_whitespace != res.ignore_whitespace
            {
                continue;
            }
            for item in res.items {
                let key = (item.is_staged, item.file_path.clone());
                self.changes.in_flight_diff_keys.remove(&key);
                self.changes.cache_evicted_keys.remove(&key);
                let final_state = if let Some(diff) = item.diff {
                    let bytes = diff.estimated_heap_bytes();
                    let cache_key = DiffCacheKey {
                        project_id: res.project_id,
                        generation: res.generation,
                        ignore_whitespace: res.ignore_whitespace,
                        is_staged: item.is_staged,
                        file_path: item.file_path,
                    };
                    match self.changes.diff_cache.insert_tracked(cache_key, diff, bytes) {
                        CacheInsertOutcome::Inserted { evicted } => {
                            for ev in evicted {
                                if ev.project_id == res.project_id
                                    && ev.generation == res.generation
                                    && ev.ignore_whitespace == res.ignore_whitespace
                                {
                                    let ev_key = (ev.is_staged, ev.file_path);
                                    self.changes
                                        .diff_load_states
                                        .insert(ev_key.clone(), DiffLoadState::NotLoaded);
                                    self.changes.cache_evicted_keys.insert(ev_key);
                                }
                            }
                            item.state
                        }
                        CacheInsertOutcome::RejectedOversize => DiffLoadState::Error(
                            t(
                                "El diff supera el presupuesto máximo de la caché en memoria (32 MB).",
                                "Diff exceeds the maximum in-memory cache budget (32 MB).",
                            )
                            .to_string(),
                        ),
                    }
                } else {
                    item.state
                };
                self.changes.diff_load_states.insert(key, final_state);
            }
        }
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

    pub(crate) fn filtered_diff_indices(&mut self) -> Vec<usize> {
        let key = FilteredIndicesCacheKey {
            diff_generation: self.changes.diff_generation,
            file_filter: self.changes.file_filter.clone(),
            status_filter: self.changes.status_filter.clone(),
            stage_filter: self.changes.stage_filter,
            filter_diff_cards: self.search.filter_diff_cards,
            search_query: self.search.query.clone(),
            search_counts_gen: self.search.diff_counts_gen,
        };
        if self.changes.cached_filtered_key.as_ref() == Some(&key) {
            return self.changes.cached_filtered_indices.clone();
        }
        let q = self.changes.file_filter.trim().to_lowercase();
        let filter_by_text = self.search.filter_diff_cards && !self.search.query.trim().is_empty();
        let st = self.changes.status_filter.as_str();
        let indices: Vec<usize> = self
            .changes
            .working_file_metas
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
            .collect();
        self.changes.cached_filtered_key = Some(key);
        self.changes.cached_filtered_indices = indices.clone();
        indices
    }

    pub(crate) fn is_file_meta_collapsed(&self, meta: &DiffFileMeta) -> bool {
        self.changes
            .collapsed_files
            .get(&(meta.is_staged, meta.file_path.clone()))
            .copied()
            .unwrap_or(self.changes.default_collapsed)
    }

    pub(crate) fn are_filtered_diffs_all_collapsed(&self, filtered_indices: &[usize]) -> bool {
        if filtered_indices.is_empty() {
            return self.changes.default_collapsed;
        }
        filtered_indices
            .iter()
            .all(|&idx| self.is_file_meta_collapsed(&self.changes.working_file_metas[idx]))
    }

    pub(crate) fn set_filtered_diffs_collapsed(
        &mut self,
        filtered_indices: &[usize],
        collapse: bool,
    ) {
        if filtered_indices.len() == self.changes.working_file_metas.len() {
            self.changes.default_collapsed = collapse;
            self.changes.collapsed_files.clear();
            return;
        }

        let filtered_set: HashSet<usize> = filtered_indices.iter().copied().collect();
        let prev_default = self.changes.default_collapsed;
        for (idx, f) in self.changes.working_file_metas.iter().enumerate() {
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
            DiffCardAction::LoadFullDiff { is_staged, path } => {
                let key = (is_staged, path);
                self.changes.cache_evicted_keys.remove(&key);
                self.changes.force_load_large_files.insert(key.clone());
                self.changes
                    .diff_load_states
                    .insert(key.clone(), DiffLoadState::NotLoaded);
                self.spawn_diff_batch_load(ctx, vec![key]);
            }
            DiffCardAction::RetryLoadDiff { is_staged, path } => {
                let key = (is_staged, path);
                self.changes.cache_evicted_keys.remove(&key);
                self.changes
                    .diff_load_states
                    .insert(key.clone(), DiffLoadState::NotLoaded);
                self.spawn_diff_batch_load(ctx, vec![key]);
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
        if amend
            && self
                .branches
                .merge_operation
                .as_ref()
                .is_some_and(|operation| {
                    operation.phase
                        == crate::features::branches::MergeOperationPhase::AwaitingCommit
                })
        {
            self.error = Some(
                t(
                    "Crea un commit nuevo para finalizar el squash; no uses amend.",
                    "Create a new commit to finish the squash; do not use amend.",
                )
                .to_string(),
            );
            return;
        }
        let Some(request_id) = self.begin_project_action(project_id, None) else {
            return;
        };
        if let Some(operation) = self.branches.merge_operation.as_mut().filter(|operation| {
            operation.phase == crate::features::branches::MergeOperationPhase::AwaitingCommit
        }) {
            use crate::features::branches::MergeOperationPhase as Phase;
            operation.request_id = request_id;
            operation.pending_transition = Some((Phase::AwaitingCommit, Phase::Completed));
            operation.phase = Phase::Executing;
        }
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
            if let Some(operation) = self
                .branches
                .merge_operation
                .as_mut()
                .filter(|operation| operation.request_id == request_id)
                && let Some((previous, completed)) = operation.pending_transition.take()
            {
                operation.phase = if res.error.is_some() {
                    previous
                } else {
                    completed
                };
                operation.message = res
                    .error
                    .clone()
                    .or_else(|| Some(res.success_toast.clone()));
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
                    &res.file_metas,
                );
            }
            self.changes.diff_batch_cancel.cancel();
            self.changes.diff_batch_cancel = git_exec::CancelToken::new();
            self.changes.diff_generation = self.changes.diff_generation.wrapping_add(1);
            self.changes.loaded_ignore_whitespace = res.ignore_whitespace;
            self.changes.diff_cache.clear();
            self.changes.cache_evicted_keys.clear();
            self.changes.in_flight_diff_keys.clear();
            self.changes.pending_diff_requests.clear();
            self.changes.active_diff_batch_ids.clear();
            self.changes.diff_load_states.clear();
            self.changes.cached_filtered_key = None;
            self.changes.cached_filtered_indices.clear();

            for m in &res.file_metas {
                let state = if m.is_binary {
                    DiffLoadState::Binary
                } else if !m.is_conflicted
                    && m.estimated_lines > MAX_AUTO_DIFF_LINES
                    && !self
                        .changes
                        .force_load_large_files
                        .contains(&(m.is_staged, m.file_path.clone()))
                {
                    DiffLoadState::TooLarge
                } else {
                    DiffLoadState::NotLoaded
                };
                self.changes
                    .diff_load_states
                    .insert((m.is_staged, m.file_path.clone()), state);
            }
            for (is_staged, file_path, state, diff_opt) in res.initial_diffs {
                let key = (is_staged, file_path.clone());
                let final_state = if let Some(diff) = diff_opt {
                    let bytes = diff.estimated_heap_bytes();
                    let cache_key = DiffCacheKey {
                        project_id: res.project_id,
                        generation: self.changes.diff_generation,
                        ignore_whitespace: res.ignore_whitespace,
                        is_staged,
                        file_path,
                    };
                    match self.changes.diff_cache.insert_tracked(cache_key, diff, bytes) {
                        CacheInsertOutcome::Inserted { evicted } => {
                            for ev in evicted {
                                if ev.project_id == res.project_id
                                    && ev.generation == self.changes.diff_generation
                                    && ev.ignore_whitespace == res.ignore_whitespace
                                {
                                    let ev_key = (ev.is_staged, ev.file_path);
                                    self.changes
                                        .diff_load_states
                                        .insert(ev_key.clone(), DiffLoadState::NotLoaded);
                                    self.changes.cache_evicted_keys.insert(ev_key);
                                }
                            }
                            state
                        }
                        CacheInsertOutcome::RejectedOversize => DiffLoadState::Error(
                            t(
                                "El diff supera el presupuesto máximo de la caché en memoria (32 MB).",
                                "Diff exceeds the maximum in-memory cache budget (32 MB).",
                            )
                            .to_string(),
                        ),
                    }
                } else {
                    state
                };
                self.changes.diff_load_states.insert(key, final_state);
            }
            self.changes.working_file_metas = res.file_metas;
            self.conflicts.merge_state = res.merge_state;
            if self.conflicts.merge_state.squash_pending && self.branches.merge_operation.is_none()
            {
                use crate::features::branches::{MergeOperationDisplay, MergeOperationPhase};
                let pending = self.conflicts.merge_state.conflicted_files.len();
                let target = self
                    .selected_project()
                    .and_then(|p| p.branch.clone())
                    .unwrap_or_else(|| "HEAD".to_string());
                self.branches.merge_operation = Some(MergeOperationDisplay {
                    request_id: 0,
                    source: t("origen desconocido", "unknown source").to_string(),
                    target,
                    strategy: git::MergeStrategy::Squash,
                    phase: if pending > 0 {
                        MergeOperationPhase::Conflicts
                    } else {
                        MergeOperationPhase::AwaitingCommit
                    },
                    message: Some(
                        t(
                            "Se detectó un squash preparado en el repositorio.",
                            "A pending squash was detected in the repository.",
                        )
                        .to_string(),
                    ),
                    pending_transition: None,
                    total_conflicts: (pending > 0).then_some(pending),
                });
            }
            if let Some(operation) = self.branches.merge_operation.as_mut()
                && operation.phase == crate::features::branches::MergeOperationPhase::Conflicts
            {
                let pending = self.conflicts.merge_state.conflicted_files.len();
                if pending > 0 {
                    operation.total_conflicts =
                        Some(operation.total_conflicts.unwrap_or(0).max(pending));
                } else if operation.total_conflicts.is_some()
                    && operation.strategy == git::MergeStrategy::Squash
                {
                    operation.phase =
                        crate::features::branches::MergeOperationPhase::AwaitingCommit;
                    operation.message = Some(
                        t(
                            "Conflictos resueltos. Revisa los cambios preparados y crea un commit.",
                            "Conflicts resolved. Review the staged changes and create a commit.",
                        )
                        .to_string(),
                    );
                }
            }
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

            self.search.cached_diff_counts_key = None;
            self.search.preview_cache.clear();
            self.search.active_preview_fallback = None;
            self.search.in_flight_preview_key = None;

            if !self.search.query.trim().is_empty() {
                if self.active_view == MainWorkspaceView::TextSearch
                    && self.search.options.scope == SearchScope::DiffOnly
                {
                    self.execute_text_search(ctx);
                } else {
                    self.ensure_diff_match_counts(Some(ctx));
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
    use crate::features::changes::parser::DiffFileMeta;
    use crate::syntax::SyntaxLang;

    fn dummy_meta(path: &str, is_staged: bool) -> DiffFileMeta {
        DiffFileMeta {
            file_path: path.to_string(),
            old_path: None,
            status: "M".to_string(),
            is_staged,
            is_binary: false,
            is_untracked: false,
            is_conflicted: false,
            additions: 0,
            deletions: 0,
            lang: SyntaxLang::Rust,
            estimated_lines: 0,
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
        let new_metas = vec![
            dummy_meta("src/a.rs", true),
            dummy_meta("src/new.rs", false),
        ];
        migrate_collapse_state_for_refresh(&mut collapsed, &mut expanded, &new_metas);

        assert_eq!(collapsed.get(&(true, "src/a.rs".to_string())), Some(&true));
        assert!(!collapsed.contains_key(&(false, "src/a.rs".to_string())));
        assert!(!collapsed.contains_key(&(false, "src/gone.rs".to_string())));
        assert!(expanded.contains(&(true, "src/a.rs".to_string())));
        assert!(!expanded.contains(&(true, "src/removed_large.rs".to_string())));
    }
}
