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
