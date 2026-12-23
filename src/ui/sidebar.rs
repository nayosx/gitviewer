use eframe::egui::{self, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder};

use super::tokens;
use crate::theme::ThemePalette;

pub const NARROW_WIDTH: f32 = 520.0;
pub const POPUP_KEY: &str = "narrow_project_list_open";

pub fn project_row(
    ui: &mut Ui,
    id: i64,
    title: &str,
    selected: bool,
    palette: &ThemePalette,
    content: impl FnOnce(&mut Ui, bool),
) -> Response {
    let backdrop = ui.painter().add(Shape::Noop);
    let available = ui.available_rect_before_wrap();
    let header = egui::Rect::from_min_size(available.min, egui::vec2(available.width(), 32.0));
    let show_actions = ui.rect_contains_pointer(header);
    let response = ui
        .scope_builder(UiBuilder::new().id_salt(id).sense(Sense::click()), |ui| {
            // Prevent child labels (title, subtitle, branch, badges) from capturing clicks
            // via text selection so the entire project row acts as a single click target,
            // while inner buttons (favorite, edit, remove, relocate) keep their own actions.
            ui.style_mut().interaction.selectable_labels = false;
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    content(ui, show_actions);
                });
        })
        .response;
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            title,
        )
    });
    let hover = response.contains_pointer() || show_actions;
    let fill = if selected || response.is_pointer_button_down_on() {
        palette.card_selected_bg
    } else if hover {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if response.has_focus() {
        Stroke::new(1.0_f32, palette.accent_blue)
    } else if selected && !ui.visuals().dark_mode {
        Stroke::new(1.0_f32, palette.card_selected_border)
    } else if hover && !ui.visuals().dark_mode {
        Stroke::new(1.0_f32, palette.card_border)
    } else {
        Stroke::NONE
    };
    ui.painter().set(
        backdrop,
        egui::epaint::RectShape::new(
            response.rect,
            tokens::CARD_RADIUS,
            fill,
            stroke,
            StrokeKind::Inside,
        ),
    );
    response
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Event, PointerButton, Pos2, RawInput, Rect};

    use crate::persistence::ThemeMode;
    use crate::theme::palette;
    use crate::ui::sidebar::project_row;

    fn run_frame(ctx: &egui::Context, events: Vec<Event>) -> (bool, bool, Rect, Rect) {
        let pal = palette(ThemeMode::Dark);
        let mut row_clicked = false;
        let mut btn_clicked = false;
        let mut label_rect = Rect::NOTHING;
        let mut btn_rect = Rect::NOTHING;

        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 200.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let row = project_row(ui, 1, "demo", false, &pal, |ui, _| {
                    ui.horizontal(|ui| {
                        label_rect = ui
                            .add(egui::Label::new("demo-repo").truncate())
                            .on_hover_text("branch tooltip")
                            .rect;
                        let btn = ui.button("Edit");
                        btn_rect = btn.rect;
                        if btn.clicked() {
                            btn_clicked = true;
                        }
                    });
                });
                if row.clicked() {
                    row_clicked = true;
                }
            });
        });

        (row_clicked, btn_clicked, label_rect, btn_rect)
    }

    #[test]
    fn clicking_label_selects_row_while_inner_button_stays_independent() {
        let ctx = egui::Context::default();
        // Frame 1: layout to discover widget rects.
        let (_, _, label_rect, btn_rect) = run_frame(&ctx, Vec::new());

        // Frames 2–3: click directly on the label text (with hover tooltip).
        let label_pos = label_rect.center();
        let _ = run_frame(
            &ctx,
            vec![
                Event::PointerMoved(label_pos),
                Event::PointerButton {
                    pos: label_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let (row_clicked, btn_clicked, _, _) = run_frame(
            &ctx,
            vec![Event::PointerButton {
                pos: label_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            row_clicked,
            "clicking child label must select the project row"
        );
        assert!(
            !btn_clicked,
            "clicking child label must not click inner button"
        );

        // Frames 4–5: click directly on the inner action button.
        let btn_pos = btn_rect.center();
        let _ = run_frame(
            &ctx,
            vec![
                Event::PointerMoved(btn_pos),
                Event::PointerButton {
                    pos: btn_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let (row_clicked, btn_clicked, _, _) = run_frame(
            &ctx,
            vec![Event::PointerButton {
                pos: btn_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            btn_clicked,
            "clicking inner button must trigger its own action"
        );
        assert!(
            !row_clicked,
            "clicking inner button must not select the project row"
        );
    }
}
