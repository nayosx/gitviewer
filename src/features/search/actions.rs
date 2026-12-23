use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::GitDiffApp;
use crate::features::changes::StageFilter;
use crate::features::search::{
    FilePreviewResult, RepoSearchMessage, SearchOptions, SearchScope, TextSearchResults, engine,
};
use crate::jobs::ReadSlot;

impl GitDiffApp {
    pub(crate) fn ensure_diff_match_counts(&mut self, ctx: Option<&egui::Context>) {
        let trimmed = self.search.query.trim().to_string();
        if trimmed.is_empty() {
            if !self.search.diff_per_file_counts.is_empty() {
                self.search.diff_per_file_counts.clear();
                self.search.diff_counts_gen = self.search.diff_counts_gen.wrapping_add(1);
            }
            self.search.cached_diff_counts_key = None;
            return;
        }
        let exclude_trimmed = self.search.options.exclude_patterns.trim().to_string();
        let key = (
            self.changes.diff_generation,
            trimmed.clone(),
            self.search.options.case_sensitive,
            self.search.options.whole_word,
            self.search.options.diff_line_filter,
            self.search.options.exclude_enabled,
            exclude_trimmed,
        );
        if self.search.cached_diff_counts_key.as_ref() == Some(&key) {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        // Mark key immediately so we don't spawn duplicate background scans every frame.
        self.search.cached_diff_counts_key = Some(key.clone());
        let opts = SearchOptions {
            scope: SearchScope::DiffOnly,
            case_sensitive: self.search.options.case_sensitive,
            whole_word: self.search.options.whole_word,
            diff_line_filter: self.search.options.diff_line_filter,
            exclude_patterns: self.search.options.exclude_patterns.clone(),
            exclude_enabled: self.search.options.exclude_enabled,
        };
        let working_files = self.changes.working_files.clone();
        let ignore_whitespace = self.changes.loaded_ignore_whitespace;
        let diff_generation = self.changes.diff_generation;
        let (request_id, cancel) = self.task_coord.begin_read(ReadSlot::TextSearch, project_id);
        self.search.request_counter = request_id;
        self.search.active_request_id = Some(request_id);
        let tx = self.search.tx.clone();
        let ctx_clone = ctx.cloned();
        let gate = self.task_coord.read_gate();
        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let (_, counts) = engine::search_in_working_diffs_streaming(
                &repo_path,
                &working_files,
                ignore_whitespace,
                &trimmed,
                &opts,
                Some(&cancel),
            );
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(RepoSearchMessage {
                request_id,
                project_id,
                diff_generation,
                counts_key: key,
                results: None,
                diff_per_file_counts: Some(counts),
            });
            if let Some(c) = ctx_clone {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn clear_text_search(&mut self) {
        self.task_coord.cancel_slot(ReadSlot::TextSearch);
        self.task_coord.cancel_slot(ReadSlot::FilePreview);
        self.search.in_flight_preview_key = None;
        self.search.query.clear();
        self.search.pending_at = None;
        self.search.active_request_id = None;
        self.search.is_searching = false;
        self.search.results = TextSearchResults::default();
        self.search.diff_per_file_counts.clear();
        self.search.diff_counts_gen = self.search.diff_counts_gen.wrapping_add(1);
        self.search.cached_diff_counts_key = None;
        self.search.collapsed_groups.clear();
        self.search.active_match_idx = None;
        self.search.preview_cache.clear();
        self.search.active_preview_fallback = None;
        self.search.pending_scroll_preview_line = None;
    }

    pub(crate) fn schedule_text_search(&mut self, ctx: &egui::Context, immediate: bool) {
        if self.search.query.trim().is_empty() {
            self.task_coord.cancel_slot(ReadSlot::TextSearch);
            self.task_coord.cancel_slot(ReadSlot::FilePreview);
            self.search.in_flight_preview_key = None;
            self.search.pending_at = None;
            self.search.active_request_id = None;
            self.search.is_searching = false;
            self.search.results = TextSearchResults::default();
            self.search.diff_per_file_counts.clear();
            self.search.diff_counts_gen = self.search.diff_counts_gen.wrapping_add(1);
            self.search.cached_diff_counts_key = None;
            self.search.collapsed_groups.clear();
            self.search.active_match_idx = None;
            return;
        }

        if immediate {
            self.search.pending_at = None;
            self.execute_text_search(ctx);
            return;
        }

        let delay_ms = match self.search.options.scope {
            SearchScope::DiffOnly => 90,
            SearchScope::WholeRepo => 180,
        };
        let delay = Duration::from_millis(delay_ms);
        self.search.pending_at = Some(Instant::now() + delay);
        self.search.is_searching = true;
        ctx.request_repaint_after(delay);
    }

    pub(crate) fn execute_text_search(&mut self, ctx: &egui::Context) {
        let query = self.search.query.trim().to_string();
        if query.is_empty() {
            self.search.is_searching = false;
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            self.search.is_searching = false;
            return;
        };

        let counts_key = (
            self.changes.diff_generation,
            query.clone(),
            self.search.options.case_sensitive,
            self.search.options.whole_word,
            self.search.options.diff_line_filter,
            self.search.options.exclude_enabled,
            self.search.options.exclude_patterns.trim().to_string(),
        );
        let diff_generation = self.changes.diff_generation;
        let opts = self.search.options.clone();
        let (request_id, cancel) = self.task_coord.begin_read(ReadSlot::TextSearch, project_id);
        self.search.request_counter = request_id;
        self.search.active_request_id = Some(request_id);
        self.search.is_searching = true;
        let tx = self.search.tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();

        match self.search.options.scope {
            SearchScope::DiffOnly => {
                let working_files = self.changes.working_files.clone();
                let ignore_whitespace = self.changes.loaded_ignore_whitespace;
                self.search.cached_diff_counts_key = Some(counts_key.clone());
                std::thread::spawn(move || {
                    let _permit = gate.acquire();
                    if cancel.is_cancelled() {
                        return;
                    }
                    let (results, counts) = engine::search_in_working_diffs_streaming(
                        &repo_path,
                        &working_files,
                        ignore_whitespace,
                        &query,
                        &opts,
                        Some(&cancel),
                    );
                    if cancel.is_cancelled() {
                        return;
                    }
                    let _ = tx.send(RepoSearchMessage {
                        request_id,
                        project_id,
                        diff_generation,
                        counts_key,
                        results: Some(results),
                        diff_per_file_counts: Some(counts),
                    });
                    ctx_clone.request_repaint();
                });
            }
            SearchScope::WholeRepo => {
                let mut diff_files: HashMap<String, bool> = HashMap::new();
                for f in &self.changes.working_file_metas {
                    diff_files
                        .entry(f.file_path.clone())
                        .and_modify(|staged| {
                            if !f.is_staged {
                                *staged = false;
                            }
                        })
                        .or_insert(f.is_staged);
                }
                let working_files = self.changes.working_files.clone();
                let ignore_whitespace = self.changes.loaded_ignore_whitespace;
                let need_diff_counts =
                    self.search.cached_diff_counts_key.as_ref() != Some(&counts_key);
                if need_diff_counts {
                    self.search.cached_diff_counts_key = Some(counts_key.clone());
                }
                std::thread::spawn(move || {
                    let _permit = gate.acquire();
                    if cancel.is_cancelled() {
                        return;
                    }
                    let (results, diff_counts) = std::thread::scope(|scope| {
                        let counts_handle = need_diff_counts.then(|| {
                            scope.spawn(|| {
                                let diff_opts = SearchOptions {
                                    scope: SearchScope::DiffOnly,
                                    ..opts.clone()
                                };
                                engine::search_in_working_diffs_streaming(
                                    &repo_path,
                                    &working_files,
                                    ignore_whitespace,
                                    &query,
                                    &diff_opts,
                                    Some(&cancel),
                                )
                                .1
                            })
                        });
                        let res = engine::search_in_repo_cancellable(
                            &repo_path,
                            &query,
                            &opts,
                            &diff_files,
                            Some(&cancel),
                        );
                        let dc = counts_handle.and_then(|h| h.join().ok());
                        (res, dc)
                    });
                    if cancel.is_cancelled() {
                        return;
                    }
                    let _ = tx.send(RepoSearchMessage {
                        request_id,
                        project_id,
                        diff_generation,
                        counts_key,
                        results: Some(results),
                        diff_per_file_counts: diff_counts,
                    });
                    ctx_clone.request_repaint();
                });
            }
        }
    }

    pub(crate) fn tick_pending_text_search(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(at) = self.search.pending_at
            && now >= at
        {
            self.search.pending_at = None;
            self.execute_text_search(ctx);
        }
        if let Some(at) = self.search.pending_save_exclude_at
            && now >= at
        {
            self.search.pending_save_exclude_at = None;
            let _ = self.db.save_search_exclude(
                &self.settings.search_exclude_patterns,
                self.settings.search_exclude_enabled,
            );
        }
    }

    pub(crate) fn drain_text_searches(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.search.rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::TextSearch,
                msg.request_id,
                self.workspace.selected_project_id,
                msg.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::TextSearch, msg.request_id);
            if msg.diff_generation == self.changes.diff_generation
                && let Some(counts) = msg.diff_per_file_counts
            {
                self.search.diff_per_file_counts = counts;
                self.search.cached_diff_counts_key = Some(msg.counts_key);
                self.search.diff_counts_gen = self.search.diff_counts_gen.wrapping_add(1);
            }
            if let Some(results) = msg.results {
                self.search.is_searching = false;
                self.search.results = results;
                self.search.active_match_idx = if self.search.results.total_matches > 0 {
                    Some(0)
                } else {
                    None
                };
                self.ensure_search_preview_loaded(ctx, true);
            }
        }
    }

    pub(crate) fn active_search_match_info(&self) -> Option<(String, Option<usize>, bool, bool)> {
        let target = self.search.active_match_idx?;
        let mut offset = 0usize;
        for group in &self.search.results.groups {
            if target < offset + group.matches.len() {
                let m = &group.matches[target - offset];
                return Some((m.file_path.clone(), m.line_number, m.in_diff, m.is_staged));
            }
            offset += group.matches.len();
        }
        None
    }

    pub(crate) fn ensure_search_preview_loaded(
        &mut self,
        ctx: &egui::Context,
        scroll_to_match: bool,
    ) {
        let Some((file_path, line_number, _, _)) = self.active_search_match_info() else {
            self.task_coord.cancel_slot(ReadSlot::FilePreview);
            self.search.in_flight_preview_key = None;
            self.search.pending_scroll_preview_line = None;
            return;
        };
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            self.task_coord.cancel_slot(ReadSlot::FilePreview);
            self.search.in_flight_preview_key = None;
            self.search.pending_scroll_preview_line = None;
            return;
        };

        let cache_key = (project_id, self.changes.diff_generation, file_path.clone());
        if self.search.preview_cache.get(&cache_key).is_some()
            || self
                .search
                .active_preview_fallback
                .as_ref()
                .is_some_and(|(k, _)| k == &cache_key)
        {
            if scroll_to_match {
                self.search.pending_scroll_preview_line = Some(line_number.unwrap_or(1));
            }
            return;
        }

        let key = (project_id, file_path.clone());
        if self.search.in_flight_preview_key.as_ref() == Some(&key) {
            if scroll_to_match {
                self.search.pending_scroll_preview_line = Some(line_number.unwrap_or(1));
            }
            return;
        }

        let (request_id, cancel) = self
            .task_coord
            .begin_read(ReadSlot::FilePreview, project_id);
        self.search.in_flight_preview_key = Some(key);
        let diff_generation = self.changes.diff_generation;
        let scroll_to_line = scroll_to_match.then(|| line_number.unwrap_or(1));
        let tx = self.search.preview_tx.clone();
        let ctx_clone = ctx.clone();
        let gate = self.task_coord.read_gate();
        std::thread::spawn(move || {
            let _permit = gate.acquire();
            if cancel.is_cancelled() {
                return;
            }
            let data = engine::load_file_preview(&repo_path, &file_path);
            if cancel.is_cancelled() {
                return;
            }
            let _ = tx.send(FilePreviewResult {
                request_id,
                project_id,
                diff_generation,
                data,
                scroll_to_line,
            });
            ctx_clone.request_repaint();
        });
    }

    pub(crate) fn drain_search_previews(&mut self) {
        while let Ok(res) = self.search.preview_rx.try_recv() {
            if !self.task_coord.is_read_current(
                ReadSlot::FilePreview,
                res.request_id,
                self.workspace.selected_project_id,
                res.project_id,
            ) {
                continue;
            }
            self.task_coord
                .complete_read(ReadSlot::FilePreview, res.request_id);
            self.search.in_flight_preview_key = None;
            if res.diff_generation == self.changes.diff_generation {
                let bytes = res.data.estimated_heap_bytes();
                let key = (
                    res.project_id,
                    res.diff_generation,
                    res.data.rel_path.clone(),
                );
                let arc = Arc::new(res.data);
                if self
                    .search
                    .preview_cache
                    .insert(key.clone(), arc.clone(), bytes)
                {
                    self.search.active_preview_fallback = None;
                } else {
                    // Retain oversize active preview without triggering an infinite reload loop.
                    self.search.active_preview_fallback = Some((key, arc));
                }
            }
            if let Some(line) = res.scroll_to_line {
                self.search.pending_scroll_preview_line = Some(line);
            }
        }
    }

    pub(crate) fn jump_to_diff_card(&mut self, is_staged: bool, file_path: &str) {
        let q = self.changes.file_filter.trim().to_lowercase();
        if !q.is_empty() && !file_path.to_lowercase().contains(&q) {
            self.changes.file_filter.clear();
        }
        if let Some(target) = self
            .changes
            .working_file_metas
            .iter()
            .find(|d| d.is_staged == is_staged && d.file_path == file_path)
        {
            if self.changes.status_filter != "ALL" && target.status != self.changes.status_filter {
                self.changes.status_filter = "ALL".to_string();
            }
            if self.settings.show_staged_feature {
                match self.changes.stage_filter {
                    StageFilter::Unstaged if target.is_staged => {
                        self.changes.stage_filter = StageFilter::All;
                    }
                    StageFilter::Staged if !target.is_staged => {
                        self.changes.stage_filter = StageFilter::All;
                    }
                    _ => {}
                }
            }
        }
        if !self.filtered_diff_indices().iter().any(|&idx| {
            let d = &self.changes.working_file_metas[idx];
            d.is_staged == is_staged && d.file_path == file_path
        }) {
            self.search.filter_diff_cards = false;
        }

        let key = (is_staged, file_path.to_string());
        self.changes.collapsed_files.insert(key.clone(), false);
        let filtered = self.filtered_diff_indices();
        if let Some(pos) = filtered.iter().position(|&idx| {
            let d = &self.changes.working_file_metas[idx];
            d.is_staged == is_staged && d.file_path == file_path
        }) && pos >= self.changes.visible_working_count
        {
            self.changes.visible_working_count = pos + 1;
        }
        self.changes.pending_scroll_to_file = Some(key);
    }

    pub(crate) fn navigate_search_match(&mut self, ctx: &egui::Context, delta: isize) {
        let total = self.search.results.total_matches;
        if total == 0 {
            self.search.active_match_idx = None;
            return;
        }
        let next = match self.search.active_match_idx {
            Some(cur) => (cur as isize + delta).rem_euclid(total as isize) as usize,
            None if delta >= 0 => 0,
            None => total - 1,
        };
        self.search.active_match_idx = Some(next);
        self.search.pending_scroll_panel = true;

        let mut offset = 0usize;
        for group in &self.search.results.groups {
            if next < offset + group.matches.len() {
                self.search
                    .collapsed_groups
                    .remove(&(group.is_staged, group.file_path.clone()));
                break;
            }
            offset += group.matches.len();
        }
        self.ensure_search_preview_loaded(ctx, true);
    }
}
