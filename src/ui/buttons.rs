use eframe::egui::{
    self, Color32, Rect, Response, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, Widget,
    WidgetInfo, WidgetText, WidgetType, vec2,
};

use super::tokens;
use crate::theme::{ThemePalette, blend_color, readable_on};

#[derive(Clone, Copy)]
pub enum Variant {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Icon,
    Toggle,
}

pub struct Button {
    text: WidgetText,
    accessible_label: Option<String>,
    variant: Variant,
    selected: bool,
    compact: bool,
    loading: bool,
    reveal: bool,
    emphasis: Option<Color32>,
    primary_colors: Option<(Color32, Color32)>,
}

impl Button {
    pub fn new(text: impl Into<WidgetText>, variant: Variant) -> Self {
        Self {
            text: text.into(),
            accessible_label: None,
            variant,
            selected: false,
            compact: false,
            loading: false,
            reveal: true,
            emphasis: None,
            primary_colors: None,
        }
    }

    pub fn icon(glyph: &str, tooltip: impl Into<String>) -> Self {
        let mut button = Self::new(egui::RichText::new(glyph).size(tokens::ICON), Variant::Icon);
        button.accessible_label = Some(tooltip.into());
        button
    }

    pub fn toggle(text: impl Into<WidgetText>, selected: bool) -> Self {
        let mut button = Self::new(text, Variant::Toggle);
        button.selected = selected;
        button
    }

    pub fn primary(text: impl Into<WidgetText>, palette: &ThemePalette) -> Self {
        let mut button = Self::new(text, Variant::Primary);
        button.emphasis = Some(palette.commit_btn_enabled);
        button.primary_colors = Some((palette.commit_btn_fg, palette.commit_btn_disabled));
        button
    }

    pub fn danger(text: impl Into<WidgetText>, palette: &ThemePalette) -> Self {
        let mut button = Self::new(text, Variant::Danger);
        button.emphasis = Some(palette.error_fg);
        button
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn reveal(mut self, reveal: bool) -> Self {
        self.reveal = reveal;
        self
    }
}

impl Widget for Button {
    fn ui(self, ui: &mut Ui) -> Response {
        let pad = tokens::SM;
        let spinner_width = if self.loading {
            tokens::ICON + tokens::XS
        } else {
            0.0
        };
        let galley = self.text.into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (ui.available_width() - pad * 2.0 - spinner_width).max(0.0),
            TextStyle::Button,
        );
        let height = if self.compact {
            tokens::COMPACT_HEIGHT
        } else {
            tokens::BUTTON_HEIGHT
        };
        let min_width = if matches!(self.variant, Variant::Icon) {
            height
        } else {
            0.0
        };
        let width = (galley.size().x + pad * 2.0 + spinner_width).max(min_width);
        let sense = if self.loading {
            Sense::hover()
        } else {
            Sense::click()
        };
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, height.max(galley.size().y)), sense);
        let label = self
            .accessible_label
            .as_deref()
            .unwrap_or_else(|| galley.text());
        response.widget_info(|| {
            if matches!(self.variant, Variant::Toggle) {
                WidgetInfo::selected(
                    WidgetType::SelectableLabel,
                    response.enabled(),
                    self.selected,
                    label,
                )
            } else {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    response.enabled() && !self.loading,
                    label,
                )
            }
        });

        if ui.is_rect_visible(rect) && (self.reveal || response.has_focus()) {
            let visuals = ui.visuals();
            let widget = ui.style().interact(&response);
            let selected_fill = visuals.selection.bg_fill;
            let base = idle_fill(self.variant, self.selected, self.emphasis, visuals);
            let hover = visuals.widgets.hovered.weak_bg_fill;
            let fill = if self.loading || !response.enabled() {
                self.primary_colors
                    .map_or(visuals.widgets.inactive.weak_bg_fill, |(_, disabled)| {
                        disabled
                    })
            } else if response.is_pointer_button_down_on() {
                if self.emphasis.is_some() {
                    blend_color(base, selected_fill, 0.24)
                } else {
                    selected_fill
                }
            } else {
                let amount = ui.ctx().animate_bool_with_time(
                    response.id,
                    response.hovered(),
                    tokens::ANIMATION_TIME,
                );
                let target = if self.emphasis.is_some() || self.selected {
                    blend_color(base, hover, 0.22)
                } else {
                    hover
                };
                if base == Color32::TRANSPARENT {
                    target.gamma_multiply(amount)
                } else {
                    blend_color(base, target, amount)
                }
            };
            let stroke = if response.has_focus() {
                visuals.widgets.active.bg_stroke
            } else if matches!(self.variant, Variant::Secondary) {
                widget.bg_stroke
            } else if matches!(self.variant, Variant::Toggle) && self.selected && !visuals.dark_mode
            {
                visuals.widgets.active.bg_stroke
            } else {
                Stroke::NONE
            };
            ui.painter().rect(
                rect,
                tokens::CONTROL_RADIUS,
                fill,
                stroke,
                StrokeKind::Inside,
            );
            let use_emphasis_color = self.emphasis.is_some() && response.enabled() && !self.loading;
            let foreground = if use_emphasis_color {
                self.primary_colors
                    .map_or_else(|| readable_on(fill), |(foreground, _)| foreground)
            } else {
                widget.text_color()
            };
            let text_rect = Rect::from_min_max(rect.min + vec2(spinner_width, 0.0), rect.max);
            let pos = text_rect.center() - galley.size() * 0.5;
            if use_emphasis_color {
                ui.painter()
                    .galley_with_override_text_color(pos, galley, foreground);
            } else {
                ui.painter().galley(pos, galley, foreground);
            }
            if self.loading {
                let center = egui::pos2(rect.left() + pad + tokens::ICON / 2.0, rect.center().y);
                egui::Spinner::new().color(foreground).paint_at(
                    ui,
                    Rect::from_center_size(center, vec2(tokens::ICON, tokens::ICON)),
                );
            }
        }

        if let Some(tooltip) = self.accessible_label {
            response.on_hover_text(tooltip)
        } else {
            response
        }
    }
}

fn idle_fill(
    variant: Variant,
    selected: bool,
    emphasis: Option<Color32>,
    visuals: &egui::Visuals,
) -> Color32 {
    emphasis.unwrap_or_else(|| {
        if selected {
            visuals.selection.bg_fill
        } else if matches!(variant, Variant::Secondary) {
            if visuals.dark_mode {
                visuals.widgets.inactive.weak_bg_fill
            } else {
                visuals.widgets.inactive.bg_fill
            }
        } else {
            Color32::TRANSPARENT
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghost_icon_and_unselected_toggle_are_transparent_in_light_and_dark() {
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            assert_eq!(
                idle_fill(Variant::Ghost, false, None, &visuals),
                Color32::TRANSPARENT
            );
            assert_eq!(
                idle_fill(Variant::Icon, false, None, &visuals),
                Color32::TRANSPARENT
            );
            assert_eq!(
                idle_fill(Variant::Toggle, false, None, &visuals),
                Color32::TRANSPARENT
            );
        }
    }

    #[test]
    fn selected_toggle_uses_selection_bg_fill() {
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            assert_eq!(
                idle_fill(Variant::Toggle, true, None, &visuals),
                visuals.selection.bg_fill
            );
        }
    }

    #[test]
    fn secondary_keeps_inactive_fill_per_mode() {
        let light = egui::Visuals::light();
        assert_eq!(
            idle_fill(Variant::Secondary, false, None, &light),
            light.widgets.inactive.bg_fill
        );

        let dark = egui::Visuals::dark();
        assert_eq!(
            idle_fill(Variant::Secondary, false, None, &dark),
            dark.widgets.inactive.weak_bg_fill
        );
    }
}
