use eframe::egui::{
    self, Align, Align2, CornerRadius, FontId, Id, Margin, Response, Stroke, TextEdit, Ui, pos2,
    vec2,
};

use super::tokens;
use crate::icons;
use crate::theme::ThemePalette;

pub fn search_input<'a>(query: &'a mut String, hint: &str) -> TextEdit<'a> {
    TextEdit::singleline(query)
        .hint_text(hint)
        .margin(Margin::symmetric(10, 7))
        .vertical_align(Align::Center)
        .min_size(vec2(0.0, tokens::INPUT_HEIGHT))
        .desired_width(f32::INFINITY)
}

/// Native singleline `TextEdit` with a leading painted search glyph and optional right-side
/// keyboard shortcut pill (no wrapper `Frame`, no nested `horizontal` layout).
///
/// Accounts for egui 0.31's `TextEdit::show` contract where `desired_width` is the inner text
/// width and `response.rect` equals `outer_rect - margin`.
#[allow(clippy::too_many_arguments)]
pub fn search_input_with_icon(
    ui: &mut Ui,
    id: Id,
    query: &mut String,
    hint: &str,
    width: f32,
    height: f32,
    shortcut_hint: Option<&str>,
    pal: &ThemePalette,
) -> Response {
    let kbd = shortcut_hint.filter(|s| !s.is_empty());
    let has_focus = ui.memory(|m| m.has_focus(id));
    let show_kbd = query.is_empty() && !has_focus && kbd.is_some();
    let v_pad = ((height - 16.0) * 0.5).clamp(2.0, 7.0) as i8;
    let margin = Margin {
        left: 26,
        right: if show_kbd { 38 } else { 8 },
        top: v_pad,
        bottom: v_pad,
    };
    let inner_w = (width - margin.sum().x).max(40.0);

    let resp = ui.add(
        TextEdit::singleline(query)
            .id(id)
            .hint_text(hint)
            .vertical_align(Align::Center)
            .min_size(vec2(width, height))
            .desired_width(inner_w)
            .margin(margin),
    );

    if ui.is_rect_visible(resp.rect) {
        // egui 0.31 sets `resp.rect = outer_rect - margin`; reconstruct outer_rect so painted
        // decorations stay strictly inside the left/right margins and never overlap text.
        let outer_rect = resp.rect + margin;
        ui.painter().text(
            pos2(outer_rect.left() + 13.0, outer_rect.center().y),
            Align2::CENTER_CENTER,
            icons::SEARCH,
            FontId::proportional(13.0),
            pal.text_muted,
        );

        if show_kbd && let Some(kbd_text) = kbd {
            let galley = ui.painter().layout_no_wrap(
                kbd_text.to_string(),
                FontId::monospace(10.5),
                pal.text_muted,
            );
            let pill_size = vec2((galley.size().x + 8.0).max(22.0), (height - 8.0).max(15.0));
            let pill_rect = egui::Rect::from_center_size(
                pos2(
                    outer_rect.right() - 5.0 - pill_size.x * 0.5,
                    outer_rect.center().y,
                ),
                pill_size,
            );
            ui.painter()
                .rect_filled(pill_rect, CornerRadius::same(4), pal.sub_box_bg);
            ui.painter().rect_stroke(
                pill_rect,
                CornerRadius::same(4),
                Stroke::new(1.0_f32, pal.card_border),
                egui::StrokeKind::Inside,
            );
            let text_pos = pill_rect.center() - galley.size() * 0.5;
            ui.painter().galley(text_pos, galley, pal.text_muted);
        }
    }

    resp
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Id, Margin, Pos2, RawInput, Rect};

    use super::search_input_with_icon;
    use crate::persistence::ThemeMode;
    use crate::theme::palette;
    use crate::ui::{Button, Variant, segmented, tokens};

    #[test]
    fn compact_toolbar_stays_single_row_and_aligned_at_1000px() {
        let ctx = egui::Context::default();
        let pal = palette(ThemeMode::Light);
        let mut stage = 0u8;
        let mut layout = 0u8;
        let mut filter = String::new();

        let mut bar_rect = Rect::NOTHING;
        let mut input_rect = Rect::NOTHING;
        let mut search_btn_rect = Rect::NOTHING;
        let mut collapse_rect = Rect::NOTHING;
        let mut options_rect = Rect::NOTHING;

        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 200.0))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                bar_rect = ui
                    .horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        segmented(
                            ui,
                            &mut stage,
                            [(0, "All (8)"), (1, "Unstaged"), (2, "Staged")],
                        );
                        input_rect = search_input_with_icon(
                            ui,
                            Id::new("test_file_filter"),
                            &mut filter,
                            "Filter file...",
                            148.0,
                            tokens::COMPACT_HEIGHT,
                            Some("⌘F"),
                            &pal,
                        )
                        .rect;
                        search_btn_rect =
                            ui.add(Button::new("S", Variant::Secondary).compact()).rect;
                        collapse_rect = ui
                            .add(Button::new("Collapse", Variant::Secondary).compact())
                            .rect;
                        segmented(ui, &mut layout, [(0, "Side by side"), (1, "Unified")]);
                        options_rect = ui
                            .add(Button::new("Options", Variant::Secondary).compact())
                            .rect;
                    })
                    .response
                    .rect;
            });
        });

        let expected_margin = Margin {
            left: 26,
            right: 38,
            top: 4,
            bottom: 4,
        };
        let outer_rect = input_rect + expected_margin;
        assert!(
            outer_rect.width() <= 152.0,
            "outer input width too large: {outer_rect:?}"
        );
        assert!(
            outer_rect.height() <= 30.0,
            "outer input height too large: {outer_rect:?}"
        );
        assert!(
            outer_rect.left() + 13.0 + 6.0 < input_rect.left(),
            "search icon overlaps text rect: outer={outer_rect:?}, inner={input_rect:?}"
        );
        assert!(bar_rect.height() <= 40.0, "bar wrapped: {bar_rect:?}");

        let center_y = bar_rect.center().y;
        for (label, r) in [
            ("input", outer_rect),
            ("search", search_btn_rect),
            ("collapse", collapse_rect),
            ("options", options_rect),
        ] {
            let delta = (r.center().y - center_y).abs();
            assert!(
                delta <= 4.0,
                "{label} misaligned: rect={r:?}, bar_center_y={center_y}, delta={delta}"
            );
        }
    }
}
