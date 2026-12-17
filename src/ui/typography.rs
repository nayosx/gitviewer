use eframe::egui::{Context, FontId, RichText, TextStyle};

pub const TITLE: f32 = 21.0;
pub const SECTION: f32 = 15.0;
pub const BODY: f32 = 13.0;
pub const BUTTON: f32 = 12.5;
pub const META: f32 = 11.5;
pub const CODE: f32 = 12.0;

pub fn install(ctx: &Context) {
    ctx.style_mut(|style| {
        style.text_styles.extend([
            (TextStyle::Heading, FontId::proportional(TITLE)),
            (TextStyle::Body, FontId::proportional(BODY)),
            (TextStyle::Button, FontId::proportional(BUTTON)),
            (TextStyle::Small, FontId::proportional(META)),
            (TextStyle::Monospace, FontId::monospace(CODE)),
        ]);
    });
}

pub fn section(text: impl Into<String>) -> RichText {
    RichText::new(text).size(SECTION).strong()
}
