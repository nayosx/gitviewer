use eframe::egui::{Color32, Frame, Label, Margin, Response, RichText, Ui};

use super::tokens;
use crate::theme::ThemePalette;

pub fn badge(ui: &mut Ui, text: impl Into<RichText>, bg: Color32, fg: Color32) -> Response {
    Frame::NONE
        .fill(bg)
        .corner_radius(tokens::CONTROL_RADIUS)
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(Label::new(text.into().small().color(fg)).truncate())
        })
        .inner
}

pub fn file_status(ui: &mut Ui, status: &str, pal: &ThemePalette) -> Response {
    use crate::i18n::t;

    let (label, bg, fg) = if status.contains('U') || matches!(status, "AA" | "DD") {
        (t("Conflicto", "Conflict"), pal.warn_box_bg, pal.warn_box_fg)
    } else if status == "??" || status.contains('A') {
        (t("Agregado", "Added"), pal.diff_add_bg, pal.diff_add_fg)
    } else if status.contains('D') {
        (t("Eliminado", "Deleted"), pal.diff_del_bg, pal.diff_del_fg)
    } else if status.contains('R') {
        (t("Renombrado", "Renamed"), pal.ref_remote_bg, pal.ref_fg)
    } else if status.contains('M') {
        (
            t("Modificado", "Modified"),
            pal.badge_local_bg,
            pal.badge_local_fg,
        )
    } else {
        (status, pal.ref_local_bg, pal.ref_fg)
    };

    badge(ui, label, bg, fg)
}
