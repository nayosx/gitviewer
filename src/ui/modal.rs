use eframe::egui::{WidgetText, Window};

pub fn dialog(title: impl Into<WidgetText>) -> Window<'static> {
    Window::new(title).collapsible(false)
}
