use eframe::egui::{self, Response, RichText, Ui, WidgetText};

use super::{Button, Variant, tokens};

pub fn toolbar_button(label: impl Into<WidgetText>, compact: bool) -> Button {
    let label = label.into();
    let label = if compact {
        let text = label.text();
        if text.chars().count() == 1 {
            RichText::new(text).size(tokens::TOOLBAR_ICON).into()
        } else {
            label
        }
    } else {
        label
    };
    Button::new(label, Variant::Ghost)
}

pub fn toolbar_divider(ui: &mut Ui) -> Response {
    ui.add(egui::Separator::default().vertical().spacing(tokens::SM))
}
