use eframe::egui;
use eframe::egui::{Color32, CornerRadius, Shadow, Stroke};

use crate::db::ThemeMode;

#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub card_bg: Color32,
    pub card_selected_bg: Color32,
    pub card_header_bg: Color32,
    pub card_border: Color32,
    pub card_selected_border: Color32,
    pub diff_card_bg: Color32,
    pub sub_box_bg: Color32,
    pub text_muted: Color32,
    pub accent_blue: Color32,
    pub badge_local_bg: Color32,
    pub badge_local_fg: Color32,
    pub staged_badge_bg: Color32,
    pub staged_badge_fg: Color32,
    pub ref_remote_bg: Color32,
    pub ref_local_bg: Color32,
    pub ref_fg: Color32,
    pub warn_box_bg: Color32,
    pub warn_box_border: Color32,
    pub warn_box_fg: Color32,
    pub error_fg: Color32,
    pub success_fg: Color32,
    pub star_active: Color32,
    pub star_inactive: Color32,
    pub status_added: Color32,
    pub status_deleted: Color32,
    pub status_renamed: Color32,
    pub status_modified: Color32,
    pub commit_btn_enabled: Color32,
    pub commit_btn_disabled: Color32,
    pub commit_btn_fg: Color32,
    pub toast_bg: Color32,
    pub line_num_fg: Color32,
    pub divider: Color32,
    pub search_match_bg: Color32,
    pub search_match_fg: Color32,
    pub diff_del_bg: Color32,
    pub diff_del_fg: Color32,
    pub diff_del_inline: Color32,
    pub diff_add_bg: Color32,
    pub diff_add_fg: Color32,
    pub diff_add_inline: Color32,
    pub diff_hunk_bg: Color32,
    pub diff_hunk_fg: Color32,
    pub diff_empty_bg: Color32,
    pub diff_empty_fg: Color32,
    pub diff_ctx_fg: Color32,
}

pub fn palette(mode: ThemeMode) -> ThemePalette {
    match mode {
        ThemeMode::Dark => ThemePalette {
            card_bg: Color32::from_rgb(18, 22, 29),
            card_selected_bg: Color32::from_rgb(24, 34, 48),
            card_header_bg: Color32::from_rgb(22, 27, 34),
            card_border: Color32::from_rgb(33, 38, 45),
            card_selected_border: Color32::from_rgb(88, 166, 255),
            diff_card_bg: Color32::from_rgb(13, 17, 23),
            sub_box_bg: Color32::from_rgb(28, 33, 40),
            text_muted: Color32::from_rgb(139, 148, 158),
            accent_blue: Color32::from_rgb(88, 166, 255),
            badge_local_bg: Color32::from_rgb(24, 38, 56),
            badge_local_fg: Color32::from_rgb(121, 192, 255),
            staged_badge_bg: Color32::from_rgb(22, 54, 32),
            staged_badge_fg: Color32::from_rgb(126, 231, 135),
            ref_remote_bg: Color32::from_rgb(84, 61, 26),
            ref_local_bg: Color32::from_rgb(48, 54, 61),
            ref_fg: Color32::from_rgb(230, 237, 243),
            warn_box_bg: Color32::from_rgb(48, 38, 18),
            warn_box_border: Color32::from_rgb(210, 153, 34),
            warn_box_fg: Color32::from_rgb(248, 200, 96),
            error_fg: Color32::from_rgb(255, 123, 114),
            success_fg: Color32::from_rgb(63, 185, 80),
            star_active: Color32::from_rgb(227, 179, 65),
            star_inactive: Color32::from_rgb(139, 148, 158),
            status_added: Color32::from_rgb(63, 185, 80),
            status_deleted: Color32::from_rgb(248, 81, 73),
            status_renamed: Color32::from_rgb(163, 113, 247),
            status_modified: Color32::from_rgb(210, 153, 34),
            commit_btn_enabled: Color32::from_rgb(35, 134, 54),
            commit_btn_disabled: Color32::from_rgb(33, 38, 45),
            commit_btn_fg: Color32::WHITE,
            toast_bg: Color32::from_rgb(35, 134, 54),
            line_num_fg: Color32::from_rgb(110, 118, 129),
            divider: Color32::from_rgb(48, 54, 61),
            search_match_bg: Color32::from_rgb(158, 106, 3),
            search_match_fg: Color32::from_rgb(255, 248, 220),
            diff_del_bg: Color32::from_rgb(48, 22, 25),
            diff_del_fg: Color32::from_rgb(255, 161, 152),
            diff_del_inline: Color32::from_rgb(110, 35, 40),
            diff_add_bg: Color32::from_rgb(18, 42, 26),
            diff_add_fg: Color32::from_rgb(126, 231, 135),
            diff_add_inline: Color32::from_rgb(32, 92, 48),
            diff_hunk_bg: Color32::from_rgb(28, 36, 48),
            diff_hunk_fg: Color32::from_rgb(121, 192, 255),
            diff_empty_bg: Color32::from_rgb(16, 20, 26),
            diff_empty_fg: Color32::from_rgb(110, 118, 129),
            diff_ctx_fg: Color32::from_rgb(201, 209, 217),
        },
        ThemeMode::Light => ThemePalette {
            // Mac OS X Lion inspired brushed aluminum / light silver-gray palette
            card_bg: Color32::from_rgb(238, 240, 243),
            card_selected_bg: Color32::from_rgb(213, 228, 247),
            card_header_bg: Color32::from_rgb(220, 223, 229),
            card_border: Color32::from_rgb(194, 199, 208),
            card_selected_border: Color32::from_rgb(74, 137, 220),
            diff_card_bg: Color32::from_rgb(246, 247, 249),
            sub_box_bg: Color32::from_rgb(226, 229, 234),
            text_muted: Color32::from_rgb(87, 96, 106),
            accent_blue: Color32::from_rgb(30, 102, 204),
            badge_local_bg: Color32::from_rgb(214, 228, 246),
            badge_local_fg: Color32::from_rgb(26, 86, 173),
            staged_badge_bg: Color32::from_rgb(210, 239, 218),
            staged_badge_fg: Color32::from_rgb(22, 105, 49),
            ref_remote_bg: Color32::from_rgb(246, 229, 193),
            ref_local_bg: Color32::from_rgb(216, 221, 228),
            ref_fg: Color32::from_rgb(31, 36, 43),
            warn_box_bg: Color32::from_rgb(252, 241, 214),
            warn_box_border: Color32::from_rgb(196, 140, 28),
            warn_box_fg: Color32::from_rgb(122, 79, 8),
            error_fg: Color32::from_rgb(185, 28, 28),
            success_fg: Color32::from_rgb(26, 127, 55),
            star_active: Color32::from_rgb(194, 128, 12),
            star_inactive: Color32::from_rgb(122, 130, 142),
            status_added: Color32::from_rgb(26, 127, 55),
            status_deleted: Color32::from_rgb(207, 34, 46),
            status_renamed: Color32::from_rgb(130, 80, 223),
            status_modified: Color32::from_rgb(154, 103, 0),
            commit_btn_enabled: Color32::from_rgb(38, 128, 62),
            commit_btn_disabled: Color32::from_rgb(208, 213, 221),
            commit_btn_fg: Color32::WHITE,
            toast_bg: Color32::from_rgb(38, 128, 62),
            line_num_fg: Color32::from_rgb(120, 128, 138),
            divider: Color32::from_rgb(198, 203, 212),
            search_match_bg: Color32::from_rgb(255, 224, 102),
            search_match_fg: Color32::from_rgb(20, 24, 29),
            diff_del_bg: Color32::from_rgb(253, 232, 234),
            diff_del_fg: Color32::from_rgb(140, 24, 34),
            diff_del_inline: Color32::from_rgb(246, 190, 196),
            diff_add_bg: Color32::from_rgb(228, 247, 233),
            diff_add_fg: Color32::from_rgb(18, 96, 42),
            diff_add_inline: Color32::from_rgb(176, 232, 190),
            diff_hunk_bg: Color32::from_rgb(223, 233, 246),
            diff_hunk_fg: Color32::from_rgb(30, 92, 178),
            diff_empty_bg: Color32::from_rgb(235, 237, 241),
            diff_empty_fg: Color32::from_rgb(128, 136, 146),
            diff_ctx_fg: Color32::from_rgb(36, 41, 47),
        },
    }
}

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) {
    let mut visuals = match mode {
        ThemeMode::Dark => {
            let mut v = egui::Visuals::dark();
            v.panel_fill = Color32::from_rgb(13, 17, 23);
            v.window_fill = Color32::from_rgb(22, 27, 34);
            v.extreme_bg_color = Color32::from_rgb(1, 4, 9);
            v
        }
        ThemeMode::Light => {
            let mut v = egui::Visuals::light();
            v.panel_fill = Color32::from_rgb(228, 230, 234);
            v.window_fill = Color32::from_rgb(236, 238, 241);
            v.extreme_bg_color = Color32::from_rgb(250, 251, 252);
            v.faint_bg_color = Color32::from_rgb(220, 223, 229);
            v.override_text_color = Some(Color32::from_rgb(31, 36, 43));

            v.widgets.noninteractive.bg_fill = Color32::from_rgb(228, 230, 234);
            v.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(220, 223, 229);
            v.widgets.noninteractive.bg_stroke =
                Stroke::new(1.0_f32, Color32::from_rgb(194, 199, 208));
            v.widgets.noninteractive.fg_stroke =
                Stroke::new(1.0_f32, Color32::from_rgb(31, 36, 43));

            v.widgets.inactive.bg_fill = Color32::from_rgb(222, 225, 231);
            v.widgets.inactive.weak_bg_fill = Color32::from_rgb(232, 234, 238);
            v.widgets.inactive.bg_stroke =
                Stroke::new(1.0_f32, Color32::from_rgb(184, 190, 200));
            v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(31, 36, 43));

            v.widgets.hovered.bg_fill = Color32::from_rgb(210, 215, 224);
            v.widgets.hovered.weak_bg_fill = Color32::from_rgb(216, 222, 232);
            v.widgets.hovered.bg_stroke =
                Stroke::new(1.0_f32, Color32::from_rgb(110, 148, 206));
            v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(20, 24, 29));

            v.widgets.active.bg_fill = Color32::from_rgb(196, 208, 226);
            v.widgets.active.weak_bg_fill = Color32::from_rgb(202, 216, 236);
            v.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(74, 137, 220));
            v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(15, 19, 24));

            v.selection.bg_fill = Color32::from_rgb(74, 137, 220);
            v.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(50, 108, 190));
            v.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(176, 182, 192));
            v
        }
    };

    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.window_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(if mode == ThemeMode::Dark { 140 } else { 55 }),
    };

    ctx.set_visuals(visuals);

    let sys_theme = match mode {
        ThemeMode::Dark => egui::SystemTheme::Dark,
        ThemeMode::Light => egui::SystemTheme::Light,
    };
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(sys_theme));
}

pub fn window_chrome_colors(mode: ThemeMode) -> (Color32, Color32, Color32) {
    match mode {
        ThemeMode::Dark => (
            Color32::from_rgb(13, 17, 23),
            Color32::from_rgb(230, 237, 243),
            Color32::from_rgb(48, 54, 61),
        ),
        ThemeMode::Light => (
            Color32::from_rgb(228, 230, 234),
            Color32::from_rgb(31, 36, 43),
            Color32::from_rgb(176, 182, 192),
        ),
    }
}

#[cfg(any(windows, test))]
fn color32_to_colorref(c: Color32) -> u32 {
    (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16)
}

#[cfg(windows)]
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut std::ffi::c_void,
        dw_attribute: u32,
        pv_attribute: *const std::ffi::c_void,
        cb_attribute: u32,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn ShowWindow(hwnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
    fn IsZoomed(hwnd: *mut std::ffi::c_void) -> i32;
    fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
pub fn apply_window_chrome<W: raw_window_handle::HasWindowHandle>(window: &W, mode: ThemeMode) {
    use raw_window_handle::RawWindowHandle;

    const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: u32 = 19;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as *mut std::ffi::c_void;

    let dark: i32 = if mode == ThemeMode::Dark { 1 } else { 0 };
    let (caption, text, border) = window_chrome_colors(mode);
    let caption_ref = color32_to_colorref(caption);
    let text_ref = color32_to_colorref(text);
    let border_ref = color32_to_colorref(border);

    unsafe {
        let hr = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        if hr != 0 {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1,
                (&raw const dark).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
        // Windows 11 attributes (gracefully ignored on Windows 10)
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption_ref).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text_ref).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border_ref).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn apply_window_chrome<W>(_window: &W, _mode: ThemeMode) {}

#[cfg(windows)]
pub fn try_maximize_visible_window<W: raw_window_handle::HasWindowHandle>(window: &W) -> bool {
    use raw_window_handle::RawWindowHandle;

    const SW_MAXIMIZE: i32 = 3;

    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return false;
    };
    let hwnd = win32.hwnd.get() as *mut std::ffi::c_void;

    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return false;
        }
        if IsZoomed(hwnd) == 0 {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
        true
    }
}

#[cfg(not(windows))]
pub fn try_maximize_visible_window<W>(_window: &W) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_palettes_have_distinct_backgrounds() {
        let dark = palette(ThemeMode::Dark);
        let light = palette(ThemeMode::Light);
        assert_ne!(dark.card_bg, light.card_bg);
        assert_ne!(dark.diff_card_bg, light.diff_card_bg);
        assert!(light.diff_card_bg.r() > 200);
        assert!(dark.diff_card_bg.r() < 40);
    }

    #[test]
    fn window_chrome_colorref_and_modes() {
        assert_eq!(
            color32_to_colorref(Color32::from_rgb(0x12, 0x34, 0x56)),
            0x0056_3412
        );
        let dark = window_chrome_colors(ThemeMode::Dark);
        let light = window_chrome_colors(ThemeMode::Light);
        assert_eq!(dark.0, Color32::from_rgb(13, 17, 23));
        assert_eq!(light.0, Color32::from_rgb(228, 230, 234));
        assert_ne!(dark, light);
    }
}
