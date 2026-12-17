use eframe::egui::{Align, Margin, TextEdit, vec2};

use super::tokens;

pub fn search_input<'a>(query: &'a mut String, hint: &str) -> TextEdit<'a> {
    TextEdit::singleline(query)
        .hint_text(hint)
        .margin(Margin::symmetric(10, 7))
        .vertical_align(Align::Center)
        .min_size(vec2(0.0, tokens::INPUT_HEIGHT))
        .desired_width(f32::INFINITY)
}
