use eframe::egui::{Frame, Margin, Ui};

use super::{Button, tokens};

pub fn segmented<T: Copy + PartialEq, Label: Into<eframe::egui::WidgetText>>(
    ui: &mut Ui,
    selected: &mut T,
    choices: impl IntoIterator<Item = (T, Label)>,
) -> bool {
    let mut changed = false;
    Frame::NONE
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .corner_radius(tokens::CONTROL_RADIUS)
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal_wrapped(|ui| {
                for (value, label) in choices {
                    let active = *selected == value;
                    if ui.add(Button::toggle(label, active).compact()).clicked() && !active {
                        *selected = value;
                        changed = true;
                    }
                }
            });
        });
    changed
}
