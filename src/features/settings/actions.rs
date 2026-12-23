use eframe::egui;

use crate::app::GitDiffApp;
use crate::i18n;
use crate::persistence::{self as db, ThemeMode};
use crate::theme;

impl GitDiffApp {
    pub(crate) fn apply_ui_scale(&self, ctx: &egui::Context) {
        let norm = db::normalize_ui_scale_percent(self.settings.ui_scale_percent);
        ctx.set_zoom_factor(norm as f32 / 100.0);
    }

    pub(crate) fn set_ui_scale_percent(
        &mut self,
        ctx: &egui::Context,
        percent: u16,
        show_toast: bool,
    ) {
        let norm = db::normalize_ui_scale_percent(percent);
        self.settings.ui_scale_percent = norm;
        self.settings_ui.draft_ui_scale_percent = norm;
        self.apply_ui_scale(ctx);
        if let Err(e) = self.db.set_setting("ui_scale_percent", &norm.to_string()) {
            self.error = Some(e);
        }
        ctx.request_repaint();
        if show_toast {
            self.show_toast(if i18n::is_es() {
                format!("Escala de interfaz: {norm}%")
            } else {
                format!("UI scale: {norm}%")
            });
        }
    }

    pub(crate) fn apply_theme_selection(
        &mut self,
        ctx: &egui::Context,
        base_mode: ThemeMode,
        custom_id: &str,
    ) {
        let trimmed = custom_id.trim();
        let found = if trimmed.is_empty() {
            None
        } else {
            self.settings_ui
                .available_custom_themes
                .iter()
                .find(|c| c.id == trimmed)
                .cloned()
        };
        let effective_mode = found.as_ref().map(|c| c.base).unwrap_or(base_mode);
        theme::set_active_custom_theme(found);
        theme::apply_theme(ctx, effective_mode);
        self.pending_window_chrome_frames = 2;
        ctx.request_repaint();
    }

    pub(crate) fn apply_active_theme(&mut self, ctx: &egui::Context) {
        let trimmed = self.settings.custom_theme_id.trim().to_string();
        if !trimmed.is_empty()
            && let Some(found) = self
                .settings_ui
                .available_custom_themes
                .iter()
                .find(|c| c.id == trimmed)
        {
            self.settings.theme = found.base;
        }
        self.apply_theme_selection(ctx, self.settings.theme, &trimmed);
    }

    pub(crate) fn restore_settings_theme_preview(&mut self) {
        if let Some((mode, custom_theme_id)) = self.settings_ui.theme_before_preview.take() {
            self.settings.theme = mode;
            self.settings.custom_theme_id = custom_theme_id;
        }
    }
}
