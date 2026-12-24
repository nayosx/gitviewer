use std::time::{Duration, Instant};

use eframe::egui::{self, RichText, Stroke};

use crate::app::{APP_NAME, APP_VERSION, GitDiffApp, MainWorkspaceView};
use crate::features::branches::{PullConfirmState, PushConfirmState};
use crate::features::conflicts;
use crate::features::graph;
use crate::features::workspace::parse_hex_color;
use crate::i18n::{self, t};
use crate::icons;
use crate::persistence::{self as db, ToastPosition};
use crate::platform::{self, file_manager_label};
use crate::theme;
use crate::ui;

#[derive(Clone, Copy)]
enum MergeStep {
    Done,
    Active,
    Pending,
    Warning,
    Error,
}

fn preview_started(ctx: &egui::Context, active: bool) -> bool {
    let id = egui::Id::new("merge_preview_progress_active");
    ctx.data_mut(|data| {
        let was_active = data.get_temp::<bool>(id).unwrap_or(false);
        if active {
            data.insert_temp(id, true);
        } else {
            data.remove::<bool>(id);
        }
        active && !was_active
    })
}

fn merge_step_icon(ui: &mut egui::Ui, pal: &theme::ThemePalette, step: MergeStep) -> egui::Pos2 {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui::tokens::ICON, ui::tokens::ICON),
        egui::Sense::hover(),
    );
    let color = match step {
        MergeStep::Done => pal.success_fg,
        MergeStep::Active => pal.accent_blue,
        MergeStep::Pending => pal.text_muted,
        MergeStep::Warning => pal.warn_box_fg,
        MergeStep::Error => pal.error_fg,
    };
    if matches!(step, MergeStep::Active) {
        ui.put(rect, egui::Spinner::new().color(color));
    } else {
        let painter = ui.painter();
        let center = rect.center();
        let size = ui::tokens::ICON;
        let stroke = Stroke::new(1.5_f32, color);
        painter.circle_stroke(center, size * 0.42, stroke);
        match step {
            MergeStep::Done => {
                painter.line_segment(
                    [
                        center + egui::vec2(-size * 0.23, 0.0),
                        center + egui::vec2(-size * 0.06, size * 0.18),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        center + egui::vec2(-size * 0.06, size * 0.18),
                        center + egui::vec2(size * 0.25, -size * 0.19),
                    ],
                    stroke,
                );
            }
            MergeStep::Warning | MergeStep::Error => {
                painter.line_segment(
                    [
                        center + egui::vec2(0.0, -size * 0.22),
                        center + egui::vec2(0.0, size * 0.08),
                    ],
                    stroke,
                );
                painter.circle_filled(center + egui::vec2(0.0, size * 0.22), size * 0.05, color);
            }
            MergeStep::Active | MergeStep::Pending => {}
        }
    }
    rect.center()
}

fn merge_steps(ui: &mut egui::Ui, pal: &theme::ThemePalette, steps: [MergeStep; 4]) {
    let labels = [
        t("Analizar", "Analyze"),
        t("Vista previa", "Preview"),
        "Merge",
        t("Actualizar", "Refresh"),
    ];
    if ui.available_width() < 320.0 {
        ui.horizontal_wrapped(|ui| {
            for (label, step) in labels.into_iter().zip(steps) {
                ui.horizontal(|ui| {
                    merge_step_icon(ui, pal, step);
                    ui.label(RichText::new(label).small());
                });
            }
        });
        return;
    }
    let mut centers = Vec::with_capacity(4);
    ui.columns(4, |columns| {
        for (index, column) in columns.iter_mut().enumerate() {
            column.vertical_centered(|ui| {
                centers.push(merge_step_icon(ui, pal, steps[index]));
                ui.label(RichText::new(labels[index]).small());
            });
        }
    });
    for index in 0..3 {
        let left = centers[index] + egui::vec2(ui::tokens::ICON, 0.0);
        let right = centers[index + 1] - egui::vec2(ui::tokens::ICON, 0.0);
        if right.x > left.x {
            let color = if matches!(steps[index], MergeStep::Done)
                && matches!(steps[index + 1], MergeStep::Done)
            {
                pal.success_fg
            } else {
                pal.divider
            };
            ui.painter()
                .line_segment([left, right], Stroke::new(1.0_f32, color));
        }
    }
}

fn merge_comparison_panel_rects(
    rect: egui::Rect,
    inspector_width: f32,
) -> (egui::Rect, egui::Rect) {
    let gap = ui::tokens::MD;
    let right_width = inspector_width.min((rect.width() - gap).max(0.0));
    let inspector_left = rect.right() - right_width;
    let main_right = (inspector_left - gap).max(rect.left());
    (
        egui::Rect::from_min_max(rect.min, egui::pos2(main_right, rect.bottom())),
        egui::Rect::from_min_max(egui::pos2(inspector_left, rect.top()), rect.max),
    )
}

impl eframe::App for GitDiffApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.persist_session_state();
            platform::hide_macos_app();
            return;
        }

        if self.pending_window_chrome_frames > 0 {
            theme::apply_window_chrome(frame, self.settings.theme);
            self.pending_window_chrome_frames -= 1;
            if self.pending_window_chrome_frames > 0 {
                ctx.request_repaint();
            }
        }
        if self.pending_startup_maximize {
            self.startup_maximize_attempts = self.startup_maximize_attempts.saturating_add(1);
            if theme::try_maximize_visible_window(frame) || self.startup_maximize_attempts >= 20 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                self.pending_startup_maximize = false;
            }
            ctx.request_repaint();
        }
        self.drain_repo_loads(ctx);
        self.drain_diff_batches(ctx);
        self.drain_git_actions(ctx);
        self.drain_conflict_saves(ctx);
        self.drain_conflict_loads();
        self.drain_history_loads();
        self.drain_commit_details();
        self.drain_commit_diffs();
        self.drain_stash_lists();
        self.drain_branch_lists();
        self.drain_branch_actions(ctx);
        self.drain_graph_loads();
        self.drain_rollback_remote_checks();
        self.drain_text_searches(ctx);
        self.drain_search_previews();
        graph::view::update_drag_project(ctx, self.workspace.selected_project_id);

        let title = self.selected_project().map_or_else(
            || APP_NAME.to_owned(),
            |project| format!("{APP_NAME} — {}", project.record.path),
        );
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }

        let now = Instant::now();
        self.tick_github_account(ctx);
        self.tick_pending_text_search(ctx, now);
        if self.copied_until.is_some_and(|t| now >= t) {
            self.copied_path.clear();
            self.copied_until = None;
        }
        if self.toast_until.is_some_and(|t| now >= t) {
            self.toast_message = None;
            self.toast_until = None;
        }

        let mut next_wake: Option<Duration> = None;
        if let Some(until) = self.search.pending_at {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(until) = self.search.pending_save_exclude_at {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(until) = self.copied_until {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(until) = self.toast_until {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(delay) = next_wake {
            ctx.request_repaint_after(delay);
        }

        // Track window size & maximized state for session persistence
        let (vp_minimized, vp_maximized, vp_inner) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.minimized.unwrap_or(false),
                vp.maximized.unwrap_or(false),
                vp.inner_rect,
            )
        });
        if !self.pending_startup_maximize && !vp_minimized {
            self.last_window_maximized = vp_maximized;
            if !vp_maximized && let Some(rect) = vp_inner {
                let zoom = ctx.zoom_factor().max(0.5);
                let w = (rect.width() * zoom).max(800.0);
                let h = (rect.height() * zoom).max(560.0);
                self.last_window_size = Some([w, h]);
            }
        }

        // Global keyboard shortcuts (UI zoom, sidebar collapse, refresh, filters, Esc)
        let (
            zoom_delta,
            zoom_reset,
            toggle_sidebar,
            esc_pressed,
            refresh_pressed,
            focus_file_filter,
            focus_diff_search,
            hide_app_pressed,
        ) = ctx.input(|i| {
            let cmd = i.modifiers.command && !i.modifiers.alt;
            let esc = i.key_pressed(egui::Key::Escape);
            let f5 = i.key_pressed(egui::Key::F5);
            if !cmd {
                return (0i32, false, false, esc, f5, false, false, false);
            }
            let z_in = i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals);
            let z_out = i.key_pressed(egui::Key::Minus);
            let z_reset = i.key_pressed(egui::Key::Num0);
            let b_toggle = i.key_pressed(egui::Key::B);
            let r_refresh = i.key_pressed(egui::Key::R);
            let f_pressed = i.key_pressed(egui::Key::F);
            #[cfg(target_os = "macos")]
            let w_hide = !i.modifiers.shift && i.key_pressed(egui::Key::W);
            #[cfg(not(target_os = "macos"))]
            let w_hide = false;
            let delta = if z_in && !z_out {
                1
            } else if z_out && !z_in {
                -1
            } else {
                0
            };
            (
                delta,
                z_reset,
                b_toggle,
                esc,
                f5 || r_refresh,
                f_pressed && !i.modifiers.shift,
                f_pressed && i.modifiers.shift,
                w_hide,
            )
        });
        #[cfg(target_os = "macos")]
        if hide_app_pressed {
            self.persist_session_state();
            platform::hide_macos_app();
            return;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = hide_app_pressed;
        if esc_pressed {
            self.close_topmost_modal(ctx);
        }
        if zoom_reset {
            self.set_ui_scale_percent(ctx, 100, true);
        } else if zoom_delta != 0 {
            let next = db::step_ui_scale_percent(self.settings.ui_scale_percent, zoom_delta);
            if next != self.settings.ui_scale_percent {
                self.set_ui_scale_percent(ctx, next, true);
            }
        }
        if toggle_sidebar {
            if ctx.screen_rect().width() < ui::sidebar::NARROW_WIDTH {
                ctx.data_mut(|data| {
                    let key = egui::Id::new(ui::sidebar::POPUP_KEY);
                    let open = data.get_temp::<bool>(key).unwrap_or(false);
                    data.insert_temp(key, !open);
                });
            } else {
                self.toggle_sidebar_collapsed();
            }
        }
        if refresh_pressed {
            self.reload_all(ctx);
        }
        if focus_file_filter && self.workspace.selected_project_id.is_some() {
            self.changes.pending_focus_file_filter = true;
        }
        if focus_diff_search && self.workspace.selected_project_id.is_some() {
            self.active_view = MainWorkspaceView::TextSearch;
            self.search.pending_focus = true;
        }
        let quick_merge_key = match self.settings.quick_merge_key.as_str() {
            "M" => Some(egui::Key::M),
            "G" => Some(egui::Key::G),
            "J" => Some(egui::Key::J),
            _ => None,
        };
        if ctx.input(|i| {
            i.modifiers.command
                && i.modifiers.shift
                && !i.modifiers.alt
                && quick_merge_key.is_some_and(|key| i.key_pressed(key))
        }) && self.workspace.selected_project_id.is_some()
        {
            self.branches.confirm_merge_branch = None;
            self.branches.quick_merge = Some(Default::default());
            self.spawn_branch_list(ctx);
            if self.active_view != MainWorkspaceView::BranchGraph {
                self.active_view = MainWorkspaceView::BranchGraph;
                self.spawn_graph_load(ctx);
            }
        }

        // Auto-refresh on window focus
        let focused = ctx.input(|i| i.focused);
        if focused
            && !self.was_focused
            && self.settings.auto_refresh
            && self.workspace.selected_project_id.is_some()
        {
            let can_refresh = self
                .last_focus_refresh
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(2500));
            if can_refresh {
                self.last_focus_refresh = Some(now);
                self.refresh_current_project(false, Some(ctx));
                if self.settings.enable_remote_branch_actions
                    && self.settings.show_github_cli_account
                    && self.branches.sync.has_remote()
                {
                    self.refresh_github_account(ctx);
                }
            }
        }
        self.was_focused = focused;

        if !self.splash_done {
            let elapsed = self.splash_started_at.elapsed();
            let ready_to_fade = !self.pending_startup_maximize
                && elapsed >= Duration::from_millis(420)
                && (!self.is_loading_repo || elapsed >= Duration::from_millis(900));
            if self.splash_fade_started_at.is_none() && ready_to_fade {
                self.splash_fade_started_at = Some(Instant::now());
            }

            if let Some(fade_start) = self.splash_fade_started_at {
                let t = (fade_start.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0);
                self.render_sidebar(ctx);
                if self.workspace.selected_project_id.is_some()
                    && self.settings.show_staged_feature
                    && self.staging.show_panel
                    && self.active_view == MainWorkspaceView::Changes
                {
                    self.render_staged_panel(ctx);
                }
                self.render_main(ctx);
                self.render_modals(ctx);
                self.render_toast(ctx);
                self.changes.pending_scroll_to_file = None;

                self.render_splash_fade_overlay(ctx, 1.0 - t);
                if t >= 1.0 {
                    self.splash_done = true;
                } else {
                    ctx.request_repaint();
                }
            } else {
                self.render_splash_screen(ctx);
                ctx.request_repaint();
            }
            return;
        }

        self.render_sidebar(ctx);
        if self.workspace.selected_project_id.is_some()
            && self.settings.show_staged_feature
            && self.staging.show_panel
            && self.active_view == MainWorkspaceView::Changes
        {
            self.render_staged_panel(ctx);
        }
        self.render_main(ctx);
        self.render_modals(ctx);
        self.render_toast(ctx);
        self.changes.pending_scroll_to_file = None;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist_session_state();
    }
}

impl GitDiffApp {
    fn persist_session_state(&self) {
        if let Some(id) = self.workspace.selected_project_id {
            let _ = self
                .db
                .set_setting("last_opened_project_id", &id.to_string());
        }
        let _ = self.db.save_search_exclude(
            &self.settings.search_exclude_patterns,
            self.settings.search_exclude_enabled,
        );
        let _ = self
            .db
            .save_window_geometry(self.last_window_size, self.last_window_maximized);
    }

    pub(crate) fn close_topmost_modal(&mut self, ctx: &egui::Context) -> bool {
        if self.branches.quick_merge.take().is_some() {
            return true;
        }
        if self.branches.confirm_push.take().is_some() {
            return true;
        }
        if self.branches.confirm_pull.take().is_some() {
            return true;
        }
        if self.history.confirm_cherry_pick.take().is_some() {
            return true;
        }
        if self.conflicts.confirm_finish_merge.take().is_some() {
            return true;
        }
        if self.conflicts.confirm_abort_merge {
            self.conflicts.confirm_abort_merge = false;
            return true;
        }
        if self.branches.confirm_merge_branch.take().is_some() {
            return true;
        }
        if self.changes.confirm_discard_file.take().is_some() {
            return true;
        }
        if self.shortcuts.confirm_clear {
            self.shortcuts.confirm_clear = false;
            return true;
        }
        if self.shortcuts.confirm_delete.take().is_some() {
            return true;
        }
        if self.branches.confirm_switch_branch.take().is_some() {
            return true;
        }
        if self.shortcuts.form_modal.take().is_some() {
            return true;
        }
        if self.branches.delete_branch_modal.take().is_some() {
            return true;
        }
        if self.branches.confirm_delete_remote.take().is_some() {
            return true;
        }
        if self.branches.remote_form_modal.take().is_some() {
            return true;
        }
        if self.branches.confirm_push_tag.take().is_some() {
            return true;
        }
        if self.branches.delete_tag_modal.take().is_some() {
            return true;
        }
        if self.branches.create_tag_modal.take().is_some() {
            return true;
        }
        if self.branches.rename_branch_modal.take().is_some() {
            return true;
        }
        if self.branches.create_branch_modal.take().is_some() {
            return true;
        }
        if self.history.confirm_drop_stash.take().is_some() {
            return true;
        }
        if self.history.confirm_rollback.take().is_some() {
            return true;
        }
        if self.history.confirm_revert.take().is_some() {
            return true;
        }
        if self.workspace.confirm_delete_project.take().is_some() {
            return true;
        }
        if self.history.show_stash_create_modal {
            self.history.show_stash_create_modal = false;
            return true;
        }
        if self.workspace.project_modal.take().is_some() {
            return true;
        }
        if self.history.selected_commit_detail.take().is_some() {
            return true;
        }
        if self.history.show_modal {
            self.history.show_modal = false;
            return true;
        }
        if self.branches.show_modal {
            self.branches.show_modal = false;
            return true;
        }
        if self.shortcuts.show_modal {
            self.shortcuts.show_modal = false;
            return true;
        }
        if self.settings_ui.show_dialog {
            self.settings_ui.show_dialog = false;
            self.restore_settings_theme_preview();
            self.apply_active_theme(ctx);
            return true;
        }
        if self.changes.show_files_dialog {
            self.changes.show_files_dialog = false;
            return true;
        }
        let width = ctx.screen_rect().width();
        if self.staging.show_panel && width < ui::tokens::STAGE_DIALOG_BREAKPOINT {
            self.staging.show_panel = false;
            return true;
        }
        if width < ui::sidebar::NARROW_WIDTH {
            let closed = ctx.data_mut(|data| {
                let key = egui::Id::new(ui::sidebar::POPUP_KEY);
                let open = data.get_temp::<bool>(key).unwrap_or(false);
                data.insert_temp(key, false);
                open
            });
            if closed {
                return true;
            }
        }
        if self.active_view == MainWorkspaceView::TextSearch {
            self.active_view = MainWorkspaceView::Changes;
            return true;
        }
        false
    }

    fn refresh_github_account(&mut self, ctx: &egui::Context) {
        if self.github_account_rx.is_some() {
            self.github_account_refresh_pending = true;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.github_account_rx = Some(rx);
        self.github_account_started = true;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(platform::github_cli_active_account());
            ctx.request_repaint();
        });
    }

    fn tick_github_account(&mut self, ctx: &egui::Context) {
        if !self.settings.enable_remote_branch_actions
            || !self.settings.show_github_cli_account
            || self.workspace.selected_project_id.is_none()
            || !self.branches.sync.has_remote()
        {
            self.github_account = None;
            self.github_account_rx = None;
            self.github_account_started = false;
            self.github_account_project_id = None;
            self.github_account_refresh_pending = false;
            return;
        }
        if self.github_account_project_id != self.workspace.selected_project_id {
            self.github_account_project_id = self.workspace.selected_project_id;
            self.github_account = None;
            self.github_account_rx = None;
            self.github_account_started = false;
            self.github_account_refresh_pending = false;
        }
        if let Some(result) = self
            .github_account_rx
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        {
            self.github_account = Some(result);
            self.github_account_rx = None;
        }
        if self.github_account_rx.is_none()
            && (!self.github_account_started || self.github_account_refresh_pending)
        {
            self.github_account_refresh_pending = false;
            self.refresh_github_account(ctx);
        }
    }

    pub(crate) fn render_github_account_row(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        self.render_github_account(ctx, ui, false);
    }

    pub(crate) fn render_github_account(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        compact: bool,
    ) {
        if !self.settings.enable_remote_branch_actions
            || !self.settings.show_github_cli_account
            || !self.branches.sync.has_remote()
        {
            return;
        }
        let (refresh, copied) = github_account_widget(
            ctx,
            ui,
            compact,
            &self.github_account,
            self.github_account_rx.is_some(),
        );
        if refresh {
            self.refresh_github_account(ctx);
        }
        if copied {
            self.show_toast(t("Usuario de GitHub copiado", "GitHub username copied"));
        }
    }

    pub(crate) fn render_main(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);

        self.render_merge_operation_panel(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(pal.canvas_bg)
                    .inner_margin(ui::tokens::MD as i8),
            )
            .show(ctx, |ui| {
                let Some(item) = self.selected_project().cloned() else {
                    if let Some(err) = &self.error {
                        ui::notice::error(ui, err, &pal);
                    }
                    let (title, detail) = if self.workspace.projects.is_empty() {
                        (
                            t("Sin proyectos", "No projects"),
                            t(
                                "Agrega un repositorio desde la barra lateral.",
                                "Add a repository from the sidebar.",
                            ),
                        )
                    } else {
                        (
                            t("Selecciona un proyecto", "Select a project"),
                            t(
                                "Abre un repositorio para ver sus cambios.",
                                "Open a repository to view its changes.",
                            ),
                        )
                    };
                    ui::empty_state(ui, icons::FOLDER_OPENED, title, detail, &pal);
                    return;
                };

                let avail_w = ui.available_width();
                let compact_topbar = self
                    .settings
                    .toolbar_density
                    .resolve_compact_topbar(avail_w);
                egui::Frame::NONE
                    .fill(pal.toolbar_bg)
                    .inner_margin(egui::Margin::ZERO)
                    .show(ui, |ui| {
                        self.render_topbar_project_info(ctx, ui, &item, &pal, compact_topbar)
                    });

                if let Some(err) = &self.error {
                    ui::notice::error(ui, err, &pal);
                }

                ui.separator();

                if self.active_view != MainWorkspaceView::Changes
                    && self.active_view != MainWorkspaceView::TextSearch
                    && self.active_view != MainWorkspaceView::BranchGraph
                {
                    self.render_github_account_row(ctx, ui);
                }
                self.render_git_activity_banner(ui, &pal);
                self.render_remote_sync_notice(ctx, ui, &pal);
                self.render_merge_banner(ctx, ui, &pal);

                if self.active_view == MainWorkspaceView::MergeConflicts {
                    self.ensure_selected_conflict_loaded(ctx);
                    let word_wrap = self.settings.word_wrap;
                    let busy = self.is_running_git_action;
                    let editor_name = self.settings.resolved_editor().map(|(n, _, _)| n);
                    let action = conflicts::view::render_merge_resolver(
                        ui,
                        &self.conflicts.merge_state,
                        &mut self.conflicts.files_cache,
                        &mut self.conflicts.selected_file,
                        &mut self.conflicts.active_idx,
                        &mut self.conflicts.pending_scroll,
                        &mut self.conflicts.expanded_contexts,
                        &pal,
                        word_wrap,
                        busy,
                        editor_name.as_deref(),
                    );
                    if let Some(act) = action {
                        self.handle_merge_view_action(ctx, act);
                    }
                    return;
                }

                if self.active_view == MainWorkspaceView::BranchGraph {
                    let show_inspector = self.branches.confirm_merge_branch.is_some()
                        || self.branches.quick_merge.is_some();
                    let inspector_collapsed = self
                        .branches
                        .confirm_merge_branch
                        .as_ref()
                        .is_some_and(|state| {
                            state.comparison_open && state.comparison_inspector_collapsed
                        });
                    if inspector_collapsed {
                        self.render_graph_workspace(ctx, ui, &pal);
                    } else if show_inspector && ui.available_width() >= 700.0 {
                        let height = ui.available_height();
                        let inspector_width = (ui.available_width() * 0.27).clamp(220.0, 300.0);
                        let comparison_open = self
                            .branches
                            .confirm_merge_branch
                            .as_ref()
                            .is_some_and(|state| state.comparison_open);
                        if comparison_open {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), height),
                                egui::Sense::hover(),
                            );
                            let (main_rect, inspector_rect) =
                                merge_comparison_panel_rects(rect, inspector_width);
                            let divider_x = (main_rect.right() + inspector_rect.left()) * 0.5;
                            ui.painter().vline(
                                divider_x,
                                rect.y_range(),
                                Stroke::new(1.0_f32, pal.divider),
                            );
                            let mut main_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .id_salt("merge_comparison_workspace")
                                    .max_rect(main_rect)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            main_ui.set_clip_rect(ui.clip_rect().intersect(main_rect));
                            self.render_graph_workspace(ctx, &mut main_ui, &pal);
                            let mut inspector_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .id_salt("merge_comparison_inspector")
                                    .max_rect(inspector_rect)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            inspector_ui.set_clip_rect(ui.clip_rect().intersect(inspector_rect));
                            egui::ScrollArea::vertical()
                                .id_salt("merge_inspector_scroll")
                                .max_height(height)
                                .show(&mut inspector_ui, |ui| self.render_merge_inspector(ctx, ui));
                        } else {
                            ui.horizontal_top(|ui| {
                                let graph_width =
                                    (ui.available_width() - inspector_width - 12.0).max(300.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(graph_width, height),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        self.render_graph_workspace(ctx, ui, &pal);
                                    },
                                );
                                ui.separator();
                                ui.allocate_ui_with_layout(
                                    egui::vec2(inspector_width, height),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        egui::ScrollArea::vertical()
                                            .id_salt("merge_inspector_scroll")
                                            .max_height(height)
                                            .show(ui, |ui| self.render_merge_inspector(ctx, ui));
                                    },
                                );
                            });
                        }
                    } else {
                        if show_inspector {
                            egui::CollapsingHeader::new(t(
                                "Vista previa de merge",
                                "Merge preview",
                            ))
                            .id_salt("compact_merge_preview")
                            .default_open(true)
                            .show(ui, |ui| {
                                let max_height = (ui.available_height() * 0.5)
                                    .max(ui::tokens::BUTTON_HEIGHT * 2.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("compact_merge_inspector_scroll")
                                    .max_height(max_height)
                                    .show(ui, |ui| self.render_merge_inspector(ctx, ui));
                            });
                        }
                        self.render_graph_workspace(ctx, ui, &pal);
                    }
                    return;
                }

                if self.active_view == MainWorkspaceView::TextSearch {
                    self.render_text_search_view(ctx, ui);
                    return;
                }

                self.ensure_diff_match_counts(Some(ctx));
                let mut filtered_indices = Some(self.filtered_diff_indices());
                if ui.available_height() < 200.0 {
                    egui::CollapsingHeader::new(t("Filtros y vista", "Filters and view"))
                        .id_salt("diff_controls_compact_height")
                        .open(self.changes.pending_focus_file_filter.then_some(true))
                        .show(ui, |ui| {
                            self.render_diff_toolbar_surface(
                                ctx,
                                ui,
                                &pal,
                                avail_w,
                                &mut filtered_indices,
                            )
                        });
                } else {
                    self.render_diff_toolbar_surface(ctx, ui, &pal, avail_w, &mut filtered_indices);
                }

                ui.separator();

                let indices = filtered_indices.unwrap_or_else(|| self.filtered_diff_indices());
                self.render_working_tab(ctx, ui, &indices);
            });
    }

    fn render_merge_inspector(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        if self.branches.quick_merge.is_some() {
            self.render_quick_merge_panel(ctx, ui);
        } else {
            self.render_merge_preview_panel(ctx, ui);
        }
    }

    fn render_graph_workspace(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
    ) {
        if self
            .branches
            .confirm_merge_branch
            .as_ref()
            .is_some_and(|state| state.comparison_open)
        {
            self.render_merge_comparison(ctx, ui, pal);
            return;
        }
        let compact_buttons = self
            .settings
            .toolbar_density
            .resolve_compact_cards(ui.available_width());
        let github_enabled = self.settings.enable_remote_branch_actions
            && self.settings.show_github_cli_account
            && self.branches.sync.has_remote();
        let account = self.github_account.clone();
        let loading = self.github_account_rx.is_some();
        let mut account_action = (false, false);
        let preview_refs = self.branches.confirm_merge_branch.as_ref().map(|state| {
            let target = state
                .requested_target
                .clone()
                .or_else(|| {
                    self.selected_project()
                        .and_then(|project| project.branch.clone())
                })
                .unwrap_or_default();
            let target = if target.starts_with("refs/") {
                target
            } else {
                format!("refs/heads/{target}")
            };
            (state.source_ref.clone(), target)
        });
        let action = graph::view::render_branch_graph(
            ui,
            &self.graph.commits,
            &self.graph.layout,
            &self.graph.hash_to_idx,
            self.graph.generation,
            &mut self.graph.cached_filter_key,
            &mut self.graph.cached_filtered_indices,
            &mut self.graph.scope,
            &mut self.graph.search,
            &mut self.graph.show_remote_bookmarks,
            &mut self.graph.selected_hash,
            &mut self.graph.pending_scroll_hash,
            self.graph.has_more,
            self.graph.is_loading,
            self.graph.error.as_deref(),
            self.branches
                .confirm_merge_branch
                .as_ref()
                .and_then(|state| {
                    state
                        .analysis
                        .as_ref()
                        .and_then(|result| result.as_ref().ok())
                        .map(|analysis| (analysis, state.strategy))
                }),
            self.branches.confirm_merge_branch.is_some(),
            preview_refs,
            pal,
            self.is_running_git_action,
            compact_buttons,
            |ui| {
                if github_enabled {
                    account_action = github_account_widget(ctx, ui, false, &account, loading);
                }
            },
        );
        self.tick_merge_drag_hover(ctx);
        if account_action.0 {
            self.refresh_github_account(ctx);
        }
        if account_action.1 {
            self.show_toast(t("Usuario de GitHub copiado", "GitHub username copied"));
        }
        if let Some(act) = action {
            self.handle_graph_view_action(ctx, act);
        }
    }

    fn render_merge_operation_panel(&mut self, ctx: &egui::Context) {
        use crate::features::branches::MergeOperationPhase as Phase;
        use crate::git::MergeStrategy;
        if let Some(preview) = self.branches.confirm_merge_branch.as_ref()
            && self
                .branches
                .merge_operation
                .as_ref()
                .is_none_or(|operation| {
                    matches!(
                        operation.phase,
                        Phase::Completed | Phase::Aborted | Phase::Failed
                    )
                })
        {
            let new_preview = preview_started(ctx, true);
            let heading = match &preview.analysis {
                None => t("Merge · Analizando", "Merge · Analyzing"),
                Some(Ok(_)) => t("Merge · Vista previa lista", "Merge · Preview ready"),
                Some(Err(_)) => t(
                    "Merge · Análisis no disponible",
                    "Merge · Analysis unavailable",
                ),
            };
            egui::TopBottomPanel::bottom("merge_preview_progress").show(ctx, |ui| {
                egui::CollapsingHeader::new(heading)
                    .id_salt("merge_preview_progress_details")
                    .default_open(true)
                    .open(new_preview.then_some(true))
                    .show(ui, |ui| {
                        let pal = theme::palette(self.settings.theme);
                        let analysis_step = match &preview.analysis {
                            None => MergeStep::Active,
                            Some(Ok(_)) => MergeStep::Done,
                            Some(Err(_)) => MergeStep::Error,
                        };
                        let preview_step = if matches!(&preview.analysis, Some(Ok(_))) {
                            MergeStep::Done
                        } else {
                            MergeStep::Pending
                        };
                        merge_steps(
                            ui,
                            &pal,
                            [
                                analysis_step,
                                preview_step,
                                MergeStep::Pending,
                                MergeStep::Pending,
                            ],
                        );
                        match &preview.analysis {
                            None => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(t("Analizando referencias", "Analyzing references"));
                                });
                            }
                            Some(Ok(_)) => {
                                ui.label(t(
                                    "Análisis terminado · Vista previa disponible",
                                    "Analysis complete · Preview available",
                                ));
                            }
                            Some(Err(error)) => {
                                ui.label(format!(
                                    "{}: {error}",
                                    t("Análisis no disponible", "Analysis unavailable")
                                ));
                            }
                        }
                    });
            });
            return;
        }
        preview_started(ctx, false);
        let Some(operation) = self.branches.merge_operation.as_ref() else {
            return;
        };
        if operation.phase == Phase::Completed
            && self.active_view == MainWorkspaceView::BranchGraph
            && self.graph.is_loading
        {
            egui::TopBottomPanel::bottom("merge_refresh_progress").show(ctx, |ui| {
                let pal = theme::palette(self.settings.theme);
                merge_steps(
                    ui,
                    &pal,
                    [
                        MergeStep::Done,
                        MergeStep::Done,
                        MergeStep::Done,
                        MergeStep::Active,
                    ],
                );
                ui.horizontal(|ui| {
                    ui.label(t(
                        "Merge completado · Actualizando grafo",
                        "Merge complete · Refreshing graph",
                    ));
                });
            });
            return;
        }
        if matches!(
            operation.phase,
            Phase::Completed | Phase::Aborted | Phase::Failed
        ) {
            return;
        }
        let mut open_resolver = false;
        let mut open_staging = false;
        let open_id = egui::Id::new("merge_operation_open_request");
        let new_operation = ctx.data_mut(|data| {
            let previous = data.get_temp::<u64>(open_id);
            data.insert_temp(open_id, operation.request_id);
            previous != Some(operation.request_id)
        });
        egui::TopBottomPanel::bottom("merge_operation_panel").show(ctx, |ui| {
            let title = match operation.phase {
                Phase::Executing => t(
                    "Operación de merge · Ejecutando",
                    "Merge operation · Executing",
                ),
                Phase::Conflicts => t(
                    "Operación de merge · Conflictos",
                    "Merge operation · Conflicts",
                ),
                Phase::AwaitingCommit => t(
                    "Operación de merge · Commit pendiente",
                    "Merge operation · Commit pending",
                ),
                Phase::Completed => t(
                    "Operación de merge · Completada",
                    "Merge operation · Completed",
                ),
                Phase::Aborted => t(
                    "Operación de merge · Cancelada",
                    "Merge operation · Cancelled",
                ),
                Phase::Failed => t("Operación de merge · Error", "Merge operation · Error"),
            };
            egui::CollapsingHeader::new(title)
                .id_salt("merge_operation_details")
                .default_open(true)
                .open(new_operation.then_some(true))
                .show(ui, |ui| {
                    let pal = theme::palette(self.settings.theme);
                    ui.label(
                        RichText::new(format!("{} → {}", operation.source, operation.target))
                            .small()
                            .color(pal.text_muted),
                    );
                    let merge_step = match operation.phase {
                        Phase::Executing => MergeStep::Active,
                        Phase::Conflicts | Phase::AwaitingCommit => MergeStep::Warning,
                        Phase::Completed => MergeStep::Done,
                        Phase::Aborted => MergeStep::Pending,
                        Phase::Failed => MergeStep::Error,
                    };
                    merge_steps(
                        ui,
                        &pal,
                        [
                            MergeStep::Done,
                            MergeStep::Done,
                            merge_step,
                            MergeStep::Pending,
                        ],
                    );
                    let strategy = match operation.strategy {
                        MergeStrategy::Automatic => t("Automática", "Automatic"),
                        MergeStrategy::FastForwardOnly => "Fast-forward only",
                        MergeStrategy::MergeCommit => t("Commit de merge", "Merge commit"),
                        MergeStrategy::Squash => "Squash",
                    };
                    let phase = match operation.phase {
                        Phase::Executing => t("Ejecutando", "Executing"),
                        Phase::Conflicts => t("Conflictos", "Conflicts"),
                        Phase::AwaitingCommit => t("Esperando commit", "Awaiting commit"),
                        Phase::Completed => t("Merge completado", "Merge completed"),
                        Phase::Aborted => t("Merge abortado", "Merge aborted"),
                        Phase::Failed => t("Falló el merge", "Merge failed"),
                    };
                    ui.horizontal_wrapped(|ui| {
                        if operation.phase == Phase::Executing {
                            ui.spinner();
                        }
                        ui.label(format!("{strategy} · {phase}"));
                        if operation.phase == Phase::Conflicts
                            && ui
                                .button(t("Resolver conflictos", "Resolve conflicts"))
                                .clicked()
                        {
                            open_resolver = true;
                        }
                        if operation.phase == Phase::AwaitingCommit
                            && ui
                                .button(t("Revisar cambios preparados", "Review staged changes"))
                                .clicked()
                        {
                            open_staging = true;
                        }
                    });
                    if let Some(message) = &operation.message {
                        ui.label(message);
                    }
                    if operation.phase == Phase::Conflicts {
                        let pending = self.conflicts.merge_state.conflicted_files.len();
                        if let Some(total) = operation.total_conflicts
                            && total >= pending
                            && total > 0
                        {
                            ui.label(format!(
                                "{} / {} {}",
                                total - pending,
                                total,
                                t("archivos resueltos", "files resolved")
                            ));
                        }
                    }
                });
        });
        if open_resolver {
            self.active_view = MainWorkspaceView::MergeConflicts;
        }
        if open_staging {
            self.active_view = MainWorkspaceView::Changes;
            self.staging.show_panel = true;
        }
    }

    pub(crate) fn render_git_activity_banner(&self, ui: &mut egui::Ui, pal: &theme::ThemePalette) {
        if !self.is_running_git_action {
            return;
        }
        let label = self
            .running_git_action_label
            .as_deref()
            .unwrap_or_else(|| t("Ejecutando operación Git...", "Running Git operation..."));
        egui::Frame::NONE
            .fill(pal.card_selected_bg)
            .stroke(Stroke::new(1.0_f32, pal.card_selected_border))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(label).strong().color(pal.accent_blue));
                });
            });
        ui.add_space(4.0);
    }

    pub(crate) fn render_topbar_actions(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        repo_path: &str,
        compact: bool,
    ) {
        #[derive(Clone, Copy)]
        enum TopbarActionKind {
            Refresh,
            Explorer,
            Terminal,
            Shortcuts,
            Editor,
            Stash,
            Fetch,
            Pull,
            Push,
            Graph,
            History,
            Staged,
        }

        const ORDER: [TopbarActionKind; 12] = [
            TopbarActionKind::Refresh,
            TopbarActionKind::Explorer,
            TopbarActionKind::Terminal,
            TopbarActionKind::Shortcuts,
            TopbarActionKind::Editor,
            TopbarActionKind::Stash,
            TopbarActionKind::Graph,
            TopbarActionKind::History,
            TopbarActionKind::Staged,
            TopbarActionKind::Fetch,
            TopbarActionKind::Pull,
            TopbarActionKind::Push,
        ];

        use TopbarActionKind::*;
        let has_remote_actions =
            self.settings.enable_remote_branch_actions && self.branches.sync.has_remote();
        let has_terminal = self.settings.has_terminal_button();
        let has_editor = self.settings.resolved_editor().is_some();
        let mut previous_group = None;
        for kind in ORDER.into_iter().rev() {
            let group = match kind {
                Refresh | Explorer | Terminal | Shortcuts | Editor => 0,
                Stash | Graph | History | Staged => 1,
                Fetch | Pull | Push => 2,
            };
            let visible = match kind {
                Terminal => has_terminal,
                Editor => has_editor,
                Fetch | Pull | Push => has_remote_actions,
                Staged => self.settings.show_staged_feature,
                _ => true,
            };
            if !visible {
                continue;
            }
            if previous_group.is_some_and(|previous| previous != group) {
                ui::toolbar::toolbar_divider(ui);
            }
            previous_group = Some(group);

            match kind {
                TopbarActionKind::Staged => {
                    if self.settings.show_staged_feature {
                        let staged_count = self
                            .changes
                            .working_files
                            .iter()
                            .filter(|f| f.is_staged())
                            .count();
                        let label = if compact {
                            format!("{} {staged_count}", icons::GIT_COMMIT)
                        } else {
                            format!(
                                "{} {} ({staged_count})",
                                icons::GIT_COMMIT,
                                t("Preparados", "Staged")
                            )
                        };
                        if ui
                            .add(ui::Button::toggle(label, self.staging.show_panel))
                            .on_hover_text(t(
                                "Mostrar u ocultar lista de archivos preparados y commit",
                                "Show or hide staged files list and commit panel",
                            ))
                            .clicked()
                        {
                            self.staging.show_panel = !self.staging.show_panel;
                        }
                    }
                }
                TopbarActionKind::Fetch => {
                    if self.settings.enable_remote_branch_actions && self.branches.sync.has_remote()
                    {
                        let label = if compact {
                            icons::CLOUD_DOWNLOAD.to_string()
                        } else {
                            format!("{} Fetch", icons::CLOUD_DOWNLOAD)
                        };
                        let enabled = !self.is_running_git_action;
                        let resp =
                            ui.add_enabled(enabled, ui::toolbar::toolbar_button(label, compact));
                        let clicked = if enabled {
                            resp.on_hover_text(t(
                                "Actualizar todos los remotos (git fetch --all --prune)",
                                "Fetch all remotes (git fetch --all --prune)",
                            ))
                            .clicked()
                        } else {
                            resp.on_disabled_hover_text(t(
                                "Operación Git en curso...",
                                "Git action in progress...",
                            ));
                            false
                        };
                        if clicked {
                            self.spawn_fetch_remote_prune(ctx, true);
                        }
                    }
                }
                TopbarActionKind::Pull => {
                    if self.settings.enable_remote_branch_actions && self.branches.sync.has_remote()
                    {
                        let behind = self.branches.sync.behind;
                        let label = if compact {
                            if behind > 0 {
                                format!("{} {behind}", icons::ARROW_DOWN)
                            } else {
                                icons::ARROW_DOWN.to_string()
                            }
                        } else if behind > 0 {
                            format!("{} Pull ({behind})", icons::ARROW_DOWN)
                        } else {
                            format!("{} Pull", icons::ARROW_DOWN)
                        };
                        let enabled = !self.is_running_git_action
                            && !self.conflicts.merge_state.is_active()
                            && !self.branches.sync.branch.is_empty();
                        let disabled_reason = if self.branches.sync.branch.is_empty() {
                            t(
                                "HEAD separado (detached HEAD): cambia a una rama para hacer Pull",
                                "Detached HEAD: switch to a branch to Pull",
                            )
                            .to_string()
                        } else if self.conflicts.merge_state.is_active() {
                            t(
                                "Resuelve o aborta el merge/rebase en curso antes de hacer Pull",
                                "Resolve or abort the active merge/rebase before pulling",
                            )
                            .to_string()
                        } else {
                            t("Operación Git en curso...", "Git action in progress...").to_string()
                        };
                        let target_desc = self
                            .branches
                            .sync
                            .upstream
                            .as_deref()
                            .or(self.branches.sync.default_remote.as_deref())
                            .unwrap_or("remote");
                        let hover_tip = if behind > 0 {
                            if i18n::is_es() {
                                format!(
                                    "Descargar {behind} commit(s) pendiente(s) desde {target_desc} (git pull)"
                                )
                            } else {
                                format!(
                                    "Download {behind} incoming commit(s) from {target_desc} (git pull)"
                                )
                            }
                        } else if i18n::is_es() {
                            format!("Descargar cambios desde {target_desc} (git pull)")
                        } else {
                            format!("Pull changes from {target_desc} (git pull)")
                        };
                        let resp =
                            ui.add_enabled(enabled, ui::toolbar::toolbar_button(label, compact));
                        let clicked = if enabled {
                            resp.on_hover_text(hover_tip).clicked()
                        } else {
                            resp.on_disabled_hover_text(disabled_reason);
                            false
                        };
                        if clicked {
                            self.branches.confirm_pull = Some(PullConfirmState { rebase: false });
                        }
                    }
                }
                TopbarActionKind::Push => {
                    if self.settings.enable_remote_branch_actions && self.branches.sync.has_remote()
                    {
                        let ahead = self.branches.sync.ahead;
                        let label = if compact {
                            if ahead > 0 {
                                format!("{} {ahead}", icons::ARROW_UP)
                            } else {
                                icons::ARROW_UP.to_string()
                            }
                        } else if ahead > 0 {
                            format!("{} Push ({ahead})", icons::ARROW_UP)
                        } else {
                            format!("{} Push", icons::ARROW_UP)
                        };
                        let enabled = !self.is_running_git_action
                            && !self.conflicts.merge_state.is_active()
                            && !self.branches.sync.branch.is_empty();
                        let disabled_reason = if self.branches.sync.branch.is_empty() {
                            t(
                                "HEAD separado (detached HEAD): cambia a una rama para hacer Push",
                                "Detached HEAD: switch to a branch to Push",
                            )
                            .to_string()
                        } else if self.conflicts.merge_state.is_active() {
                            t(
                                "Resuelve o aborta el merge/rebase en curso antes de hacer Push",
                                "Resolve or abort the active merge/rebase before pushing",
                            )
                            .to_string()
                        } else {
                            t("Operación Git en curso...", "Git action in progress...").to_string()
                        };
                        let target_desc = self
                            .branches
                            .sync
                            .upstream
                            .as_deref()
                            .or(self.branches.sync.default_remote.as_deref())
                            .unwrap_or("remote");
                        let hover_tip = if self.branches.sync.upstream.is_none() {
                            if i18n::is_es() {
                                format!(
                                    "Publicar rama '{}' en {target_desc} (git push -u)",
                                    self.branches.sync.branch
                                )
                            } else {
                                format!(
                                    "Publish branch '{}' to {target_desc} (git push -u)",
                                    self.branches.sync.branch
                                )
                            }
                        } else if ahead > 0 {
                            if i18n::is_es() {
                                format!(
                                    "Subir {ahead} commit(s) local(es) a {target_desc} (git push)"
                                )
                            } else {
                                format!("Push {ahead} local commit(s) to {target_desc} (git push)")
                            }
                        } else if i18n::is_es() {
                            format!("Subir cambios a {target_desc} (git push)")
                        } else {
                            format!("Push changes to {target_desc} (git push)")
                        };
                        let resp =
                            ui.add_enabled(enabled, ui::toolbar::toolbar_button(label, compact));
                        let clicked = if enabled {
                            resp.on_hover_text(hover_tip).clicked()
                        } else {
                            resp.on_disabled_hover_text(disabled_reason);
                            false
                        };
                        if clicked {
                            let set_up = if self.branches.sync.upstream.is_none() {
                                self.branches.sync.default_remote.clone()
                            } else {
                                None
                            };
                            self.branches.confirm_push = Some(PushConfirmState {
                                set_upstream_remote: set_up,
                                follow_tags: false,
                            });
                        }
                    }
                }
                TopbarActionKind::Graph => {
                    let is_active = self.active_view == MainWorkspaceView::BranchGraph;
                    let label = if compact {
                        icons::GIT_BRANCH.to_string()
                    } else {
                        format!("{} {}", icons::GIT_BRANCH, t("Grafo", "Graph"))
                    };
                    if ui
                        .add(ui::Button::toggle(label, is_active))
                        .on_hover_text(t(
                            "Modo visual de ramas y commits (Grafo Git)",
                            "Visual branch and commit graph",
                        ))
                        .clicked()
                    {
                        if is_active {
                            self.active_view = MainWorkspaceView::Changes;
                        } else {
                            self.active_view = MainWorkspaceView::BranchGraph;
                            self.spawn_graph_load(ctx);
                        }
                    }
                }
                TopbarActionKind::History => {
                    let label = if compact {
                        icons::HISTORY.to_string()
                    } else {
                        format!("{} {}", icons::HISTORY, t("Historial", "History"))
                    };
                    if ui
                        .add(ui::Button::toggle(label, self.history.show_modal))
                        .on_hover_text(t(
                            "Ver historial de commits (Git Log), rollback y respaldos",
                            "View commit history (Git Log), rollback, and backups",
                        ))
                        .clicked()
                    {
                        self.open_history_modal(ctx);
                    }
                }
                TopbarActionKind::Stash => {
                    if !self.changes.working_files.is_empty() {
                        let label = if compact {
                            icons::ARCHIVE.to_string()
                        } else {
                            format!("{} Stash", icons::ARCHIVE)
                        };
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::toolbar::toolbar_button(label, compact),
                            )
                            .on_hover_text(t(
                                "Guardar cambios locales en un respaldo (Stash)",
                                "Save local changes to a backup (Stash)",
                            ))
                            .clicked()
                        {
                            self.history.draft_stash_message.clear();
                            self.history.draft_stash_include_untracked = true;
                            self.history.show_stash_create_modal = true;
                        }
                    }
                }
                TopbarActionKind::Editor => {
                    if let Some((editor_name, editor_cmd, editor_args)) =
                        self.settings.resolved_editor()
                    {
                        let label = if compact {
                            icons::LINK_EXTERNAL.to_string()
                        } else if i18n::is_es() {
                            format!("{} Abrir en {editor_name}", icons::LINK_EXTERNAL)
                        } else {
                            format!("{} Open in {editor_name}", icons::LINK_EXTERNAL)
                        };
                        let hover = if i18n::is_es() {
                            format!("Abrir en {editor_name} ({editor_cmd})")
                        } else {
                            format!("Open in {editor_name} ({editor_cmd})")
                        };
                        if ui
                            .add(ui::toolbar::toolbar_button(label, compact))
                            .on_hover_text(hover)
                            .clicked()
                            && let Err(e) =
                                platform::open_in_editor(&editor_cmd, &editor_args, repo_path)
                        {
                            self.error = Some(e);
                        }
                    }
                }
                TopbarActionKind::Terminal => {
                    if self.settings.has_terminal_button() {
                        let term_hint = t("Abrir en terminal", "Open in terminal");
                        let label = if compact {
                            icons::TERMINAL.to_string()
                        } else {
                            format!("{} Terminal", icons::TERMINAL)
                        };
                        if ui
                            .add(ui::toolbar::toolbar_button(label, compact))
                            .on_hover_text(term_hint)
                            .clicked()
                            && let Err(e) = platform::open_in_terminal(
                                self.settings.terminal_preset,
                                &self.settings.terminal_custom_command,
                                &self.settings.terminal_custom_args,
                                repo_path,
                            )
                        {
                            self.error = Some(e);
                        }
                    }
                }
                TopbarActionKind::Shortcuts => {
                    let label = if compact {
                        icons::ZAP.to_string()
                    } else {
                        format!("{} {}", icons::ZAP, t("Atajos", "Shortcuts"))
                    };
                    if ui
                        .add(ui::Button::toggle(label, self.shortcuts.show_modal))
                        .on_hover_text(t(
                            "Atajos de comandos Git guardados",
                            "Saved Git command shortcuts",
                        ))
                        .clicked()
                    {
                        self.shortcuts.show_modal = !self.shortcuts.show_modal;
                        if self.shortcuts.show_modal {
                            self.shortcuts.items = self.db.list_git_shortcuts();
                            self.shortcuts.error = None;
                        }
                    }
                }
                TopbarActionKind::Explorer => {
                    let fm = file_manager_label();
                    let label = if compact {
                        icons::FOLDER_OPENED.to_string()
                    } else {
                        format!("{} {fm}", icons::FOLDER_OPENED)
                    };
                    let hover = if i18n::is_es() {
                        format!("Abrir carpeta del proyecto en {fm}")
                    } else {
                        format!("Open project folder in {fm}")
                    };
                    if ui
                        .add(ui::toolbar::toolbar_button(label, compact))
                        .on_hover_text(hover)
                        .clicked()
                    {
                        platform::open_in_explorer(repo_path);
                    }
                }
                TopbarActionKind::Refresh => {
                    if ui
                        .add(ui::toolbar::toolbar_button(icons::REFRESH, true))
                        .on_hover_text(t("Refrescar cambios", "Refresh changes"))
                        .clicked()
                    {
                        self.refresh_current_project(true, Some(ctx));
                        if self.active_view == MainWorkspaceView::BranchGraph {
                            self.spawn_graph_load(ctx);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn render_modals(&mut self, ctx: &egui::Context) {
        self.render_files_modal(ctx);
        self.render_settings_modal(ctx);
        self.render_project_modal(ctx);
        self.render_confirm_delete_modal(ctx);
        self.render_history_modal(ctx);
        self.render_commit_detail_modal(ctx);
        self.render_rollback_confirm_modal(ctx);
        self.render_revert_confirm_modal(ctx);
        self.render_cherry_pick_confirm_modal(ctx);
        self.render_drop_stash_confirm_modal(ctx);
        self.render_discard_confirm_modal(ctx);
        self.render_stash_create_modal(ctx);
        self.render_switch_branch_confirm_modal(ctx);
        self.render_pull_confirm_modal(ctx);
        self.render_push_confirm_modal(ctx);
        self.render_finish_merge_modal(ctx);
        self.render_abort_merge_confirm_modal(ctx);
        self.render_branches_modal(ctx);
        self.render_create_branch_modal(ctx);
        self.render_rename_branch_modal(ctx);
        self.render_delete_branch_modal(ctx);
        self.render_create_tag_modal(ctx);
        self.render_delete_tag_modal(ctx);
        self.render_push_tag_confirm_modal(ctx);
        self.render_remote_form_modal(ctx);
        self.render_delete_remote_confirm_modal(ctx);
        self.render_shortcuts_modal(ctx);
        self.render_shortcut_form_modal(ctx);
        self.render_delete_shortcut_confirm_modal(ctx);
        self.render_clear_shortcuts_confirm_modal(ctx);
    }

    pub(crate) fn render_splash_screen(&self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);
        egui::CentralPanel::default().show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(avail), |ui| {
                ui.vertical_centered(|ui| {
                    let top_pad = ((avail.height() - 180.0) * 0.44).max(24.0);
                    ui.add_space(top_pad);

                    if let Some(tex) = &self.splash_icon {
                        ui.add(
                            egui::Image::from_texture((tex.id(), egui::vec2(88.0, 88.0)))
                                .corner_radius(16.0),
                        );
                        ui.add_space(12.0);
                    }

                    ui.label(RichText::new(APP_NAME).size(26.0).strong());
                    ui.label(
                        RichText::new(format!("v{APP_VERSION}"))
                            .small()
                            .color(pal.text_muted),
                    );
                    ui.add_space(14.0);

                    let status = if self.is_loading_repo {
                        i18n::t("Cargando proyecto...", "Loading project...")
                    } else {
                        i18n::t("Iniciando espacio de trabajo...", "Starting workspace...")
                    };
                    ui.horizontal(|ui| {
                        let content_w = 185.0;
                        let pad = ((ui.available_width() - content_w) * 0.5).max(0.0);
                        ui.add_space(pad);
                        ui.spinner();
                        ui.label(RichText::new(status).small().color(pal.text_muted));
                    });
                });
            });
        });
    }

    pub(crate) fn render_splash_fade_overlay(&self, ctx: &egui::Context, alpha: f32) {
        let bg = ctx.style().visuals.panel_fill;
        let overlay = bg.gamma_multiply(alpha.clamp(0.0, 1.0));
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("splash_fade_overlay"),
        ));
        painter.rect_filled(ctx.screen_rect(), 0.0, overlay);
    }

    pub(crate) fn render_toast(&mut self, ctx: &egui::Context) {
        let Some(msg) = self.toast_message.as_deref() else {
            return;
        };

        let (pos, color_hex, theme_mode) = if self.settings_ui.show_dialog {
            (
                self.settings_ui.draft_toast_position,
                self.settings_ui.draft_toast_color.as_str(),
                self.settings_ui.draft_theme,
            )
        } else {
            (
                self.settings.toast_position,
                self.settings.toast_color.as_str(),
                self.settings.theme,
            )
        };

        let pal = theme::palette(theme_mode);
        let bg = parse_hex_color(color_hex).unwrap_or(pal.toast_bg);
        let fg = theme::readable_on(bg);

        let (anchor, offset) = match pos {
            ToastPosition::TopLeft => (egui::Align2::LEFT_TOP, egui::vec2(16.0, 16.0)),
            ToastPosition::TopCenter => (egui::Align2::CENTER_TOP, egui::vec2(0.0, 16.0)),
            ToastPosition::TopRight => (egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 16.0)),
            ToastPosition::BottomLeft => (egui::Align2::LEFT_BOTTOM, egui::vec2(16.0, -16.0)),
            ToastPosition::BottomCenter => (egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0)),
            ToastPosition::BottomRight => (egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0)),
        };

        let max_toast_w = (ctx.screen_rect().width() - ui::tokens::XL * 2.0).clamp(80.0, 480.0);
        let text_width = ctx.fonts(|fonts| {
            fonts
                .layout_no_wrap(
                    msg.to_owned(),
                    egui::FontId::proportional(ui::typography::BODY),
                    fg,
                )
                .size()
                .x
        });
        let content_w = (text_width + 48.0).min(max_toast_w);

        let mut dismiss = false;
        egui::Area::new(egui::Id::new(("toast_area", pos.as_str())))
            .order(egui::Order::Foreground)
            .anchor(anchor, offset)
            .show(ctx, |ui| {
                ui::notice::toast_frame(ui, bg, &pal).show(ui, |ui| {
                    ui.set_width(content_w);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        if ui
                            .add(
                                ui::Button::new(
                                    RichText::new(icons::CLOSE).size(ui::tokens::ICON).color(fg),
                                    ui::Variant::Ghost,
                                )
                                .compact(),
                            )
                            .on_hover_text(i18n::t("Cerrar notificación", "Dismiss notification"))
                            .clicked()
                        {
                            dismiss = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(msg).color(fg)).wrap());
                        });
                    });
                });
            });

        if dismiss {
            self.toast_message = None;
            self.toast_until = None;
        }
    }
}

fn github_account_widget(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    compact: bool,
    account: &Option<Result<String, ()>>,
    loading: bool,
) -> (bool, bool) {
    let mut refresh = false;
    let mut copied = false;
    let width = if compact {
        260.0_f32.min(ui.max_rect().width())
    } else {
        (ui.available_size_before_wrap().x - ui.spacing().item_spacing.x)
            .max(260.0)
            .min(ui.max_rect().width())
    };
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui::tokens::COMPACT_HEIGHT),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let refresh_label = t("Actualizar cuenta de GitHub", "Refresh GitHub account");
            if ui
                .add_enabled(
                    !loading,
                    ui::Button::icon(icons::REFRESH, refresh_label).compact(),
                )
                .on_hover_text(refresh_label)
                .clicked()
            {
                refresh = true;
            }
            match account {
                Some(Ok(name)) => {
                    let name = name.clone();
                    let display = abbreviated_github_account(&name);
                    let tip = format!(
                        "@{name}\n{}\n{}",
                        t("Clic para copiar", "Click to copy"),
                        t(
                            "Git puede usar otras credenciales, como SSH.",
                            "Git may use other credentials, such as SSH."
                        )
                    );
                    if ui
                        .add(egui::Button::new(format!("GH CLI: @{display}")).frame(false))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        ctx.copy_text(name);
                        copied = true;
                    }
                }
                Some(Err(())) => {
                    ui.label(t(
                        "GH CLI: cuenta no disponible",
                        "GH CLI: account unavailable",
                    ));
                }
                None => {
                    ui.label(t("GH CLI: consultando…", "GH CLI: checking…"));
                }
            }
        },
    );
    (refresh, copied)
}

fn abbreviated_github_account(name: &str) -> String {
    if name.chars().count() > 16 {
        format!("{}...", name.chars().take(16).collect::<String>())
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod merge_progress_tests {
    use super::{merge_comparison_panel_rects, preview_started};
    use eframe::egui;

    #[test]
    fn new_previews_expand_once_and_reopen_after_cancellation() {
        let ctx = egui::Context::default();
        assert!(!preview_started(&ctx, false));
        assert!(preview_started(&ctx, true));
        assert!(!preview_started(&ctx, true));
        assert!(!preview_started(&ctx, false));
        assert!(preview_started(&ctx, true));
    }

    #[test]
    fn comparison_panels_stay_inside_workspace_at_multiple_widths() {
        for width in [700.0, 1000.0, 1800.0] {
            let workspace =
                egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(width, 600.0));
            let inspector_width = (width * 0.27_f32).clamp(220.0, 300.0);
            let (main, inspector) = merge_comparison_panel_rects(workspace, inspector_width);
            assert!(workspace.contains_rect(main));
            assert!(workspace.contains_rect(inspector));
            assert!(main.right() < inspector.left());
            assert_eq!(inspector.right(), workspace.right());
            assert!((inspector.width() - inspector_width).abs() < 0.01);
        }
    }
}

#[cfg(test)]
mod github_account_tests {
    use super::abbreviated_github_account;

    #[test]
    fn abbreviates_only_names_longer_than_sixteen_characters() {
        assert_eq!(
            abbreviated_github_account("1234567890123456"),
            "1234567890123456"
        );
        assert_eq!(
            abbreviated_github_account("12345678901234567"),
            "1234567890123456..."
        );
    }
}
