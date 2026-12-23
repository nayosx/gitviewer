mod empty_state;
mod modal;
pub mod notice;
pub use empty_state::empty_state;
pub use modal::dialog;
mod badges;
mod buttons;
mod search_input;
mod segmented_control;
pub mod sidebar;
pub mod toolbar;

pub use badges::{badge, count_badge, file_status};
pub use buttons::{Button, Variant};
pub use search_input::{search_input, search_input_with_icon};
pub use segmented_control::segmented;

pub mod tokens;
pub mod typography;

use eframe::egui::{self, Margin, vec2};

pub fn install(ctx: &egui::Context) {
    typography::install(ctx);
    ctx.style_mut(|style| {
        style.animation_time = tokens::ANIMATION_TIME;
        style.spacing.item_spacing = vec2(tokens::SM, tokens::XS);
        style.spacing.button_padding = vec2(tokens::SM, tokens::XS);
        style.spacing.interact_size.y = tokens::COMPACT_HEIGHT;
        style.spacing.window_margin = Margin::same(tokens::LG as i8);
        style.spacing.menu_margin = Margin::same(tokens::SM as i8);
        style.spacing.text_edit_width = 220.0;
    });
}
