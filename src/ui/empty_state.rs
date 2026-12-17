use eframe::egui::{RichText, Ui};

use super::{tokens, typography};
use crate::theme::ThemePalette;

pub fn empty_state(ui: &mut Ui, icon: &str, title: &str, detail: &str, palette: &ThemePalette) {
    let top_space = (ui.available_height() * 0.25).clamp(tokens::SM, tokens::XL * 4.0);
    ui.add_space(top_space);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(icon)
                .size(tokens::XL)
                .color(palette.accent_blue),
        );
        ui.add_space(tokens::SM);
        ui.label(typography::section(title));
        ui.label(RichText::new(detail).color(palette.text_muted));
    });
}
