use eframe::egui::{
    Color32, CornerRadius, Frame, Label, Margin, Response, RichText, Sense, TextStyle,
    TextWrapMode, Ui, WidgetText, vec2,
};

use super::tokens;
use crate::theme::ThemePalette;

/// Compact numeric pill badge painted directly with `allocate_exact_size` so it never
/// expands inside `right_to_left` or `horizontal` layouts.
pub fn count_badge(ui: &mut Ui, count: usize, active: bool, pal: &ThemePalette) -> Response {
    let (bg, fg) = if ui.visuals().dark_mode {
        if active {
            (pal.warn_box_bg, pal.warn_box_fg)
        } else {
            (pal.sub_box_bg, pal.text_muted)
        }
    } else if active {
        // light-tertiary-container (#BC4800) / light-on-tertiary-container (#FFEDE6)
        (
            Color32::from_rgb(188, 72, 0),
            Color32::from_rgb(255, 237, 230),
        )
    } else {
        // light-surface-container-high (#E7E7F3) / light-on-surface-variant (#434655)
        (Color32::from_rgb(231, 231, 243), pal.text_muted)
    };

    let galley = WidgetText::from(RichText::new(count.to_string()).small().strong()).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let height = 18.0_f32.max(galley.size().y + 2.0);
    let width = (galley.size().x + 12.0).max(height);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(tokens::PILL_RADIUS), bg);
        let text_pos = rect.center() - galley.size() * 0.5;
        ui.painter()
            .galley_with_override_text_color(text_pos, galley, fg);
    }
    response
}

pub fn badge(ui: &mut Ui, text: impl Into<RichText>, bg: Color32, fg: Color32) -> Response {
    Frame::NONE
        .fill(bg)
        .corner_radius(tokens::PILL_RADIUS)
        .inner_margin(Margin::symmetric(8, 2))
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

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Pos2, RawInput, Rect};

    use super::count_badge;
    use crate::persistence::ThemeMode;
    use crate::theme::palette;
    use crate::ui::sidebar::project_row;

    #[test]
    fn count_badge_stays_compact_inside_sidebar_row() {
        let ctx = egui::Context::default();
        let pal = palette(ThemeMode::Light);

        for (id, count, active, name) in [
            (1, 8usize, true, "KartaMD"),
            (2, 100usize, false, "banca-digital-web"),
        ] {
            let mut row_rect = Rect::NOTHING;
            let mut badge_rect = Rect::NOTHING;
            let mut title_rect = Rect::NOTHING;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(240.0, 120.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::SidePanel::left("test_sidebar")
                    .exact_width(240.0)
                    .show(ctx, |ui| {
                        let row = project_row(ui, id, name, active, &pal, |ui, _| {
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        badge_rect = count_badge(ui, count, active, &pal).rect;
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                title_rect = ui
                                                    .add(
                                                        egui::Label::new(
                                                            egui::RichText::new(name).strong(),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .rect;
                                            },
                                        );
                                    },
                                );
                            });
                        });
                        row_rect = row.rect;
                    });
            });

            assert!(
                badge_rect.width() <= 45.0,
                "badge too wide for {count}: {badge_rect:?}"
            );
            assert!(
                badge_rect.height() <= 24.0,
                "badge too tall for {count}: {badge_rect:?}"
            );
            assert!(
                title_rect.width() >= 40.0 && title_rect.right() <= badge_rect.left(),
                "title squeezed or overlapping for {name}: title={title_rect:?}, badge={badge_rect:?}"
            );
            assert!(
                badge_rect.right() <= row_rect.right(),
                "badge overflowed row for {name}: badge={badge_rect:?}, row={row_rect:?}"
            );
            assert!(
                row_rect.height() <= 44.0,
                "row expanded vertically for {name}: {row_rect:?}"
            );
        }
    }
}
