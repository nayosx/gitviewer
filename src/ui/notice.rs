use eframe::egui::{self, Frame, Margin, RichText, Stroke, Ui};

use super::tokens;
use crate::{icons, theme::ThemePalette};

pub fn error(ui: &mut Ui, message: &str, palette: &ThemePalette) {
    Frame::NONE
        .fill(palette.diff_del_bg)
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::WARNING)
                        .size(tokens::ICON)
                        .color(palette.diff_del_fg),
                );
                ui.add(egui::Label::new(RichText::new(message).color(palette.diff_del_fg)).wrap());
            });
        });
}

pub fn toast_frame(ui: &Ui, background: egui::Color32, palette: &ThemePalette) -> Frame {
    Frame::NONE
        .fill(background)
        .stroke(Stroke::new(1.0_f32, palette.card_border))
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(Margin::symmetric(12, 8))
        .shadow(ui.visuals().popup_shadow)
}
