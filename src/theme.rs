use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use eframe::egui;
use eframe::egui::{Color32, CornerRadius, Shadow, Stroke};

use crate::db::ThemeMode;
use crate::i18n::{self, t};

const MAX_THEME_FILE_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub card_bg: Color32,
    pub card_selected_bg: Color32,
    pub card_header_bg: Color32,
    pub card_border: Color32,
    pub card_selected_border: Color32,
    pub diff_card_bg: Color32,
    pub canvas_bg: Color32,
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
    pub conflict_current_bg: Color32,
    pub conflict_current_fg: Color32,
    pub conflict_current_border: Color32,
    pub conflict_current_hover_bg: Color32,
    pub conflict_current_hover_border: Color32,
    pub conflict_incoming_bg: Color32,
    pub conflict_incoming_fg: Color32,
    pub conflict_incoming_border: Color32,
    pub conflict_incoming_hover_bg: Color32,
    pub conflict_incoming_hover_border: Color32,
    pub conflict_base_bg: Color32,
    pub conflict_base_fg: Color32,
    pub conflict_dim_bg: Color32,
    pub conflict_dim_fg: Color32,
    pub conflict_resolved_bg: Color32,
    pub conflict_resolved_border: Color32,
    pub conflict_resolved_fg: Color32,
    pub syntax_keyword: Color32,
    pub syntax_string: Color32,
    pub syntax_comment: Color32,
    pub syntax_number: Color32,
    pub syntax_type: Color32,
    pub syntax_function: Color32,
    pub syntax_operator: Color32,
}

pub fn base_palette(mode: ThemeMode) -> ThemePalette {
    match mode {
        ThemeMode::Dark => ThemePalette {
            card_bg: Color32::from_rgb(18, 22, 29),
            card_selected_bg: Color32::from_rgb(24, 34, 48),
            card_header_bg: Color32::from_rgb(22, 27, 34),
            card_border: Color32::from_rgb(33, 38, 45),
            card_selected_border: Color32::from_rgb(88, 166, 255),
            diff_card_bg: Color32::from_rgb(13, 17, 23),
            canvas_bg: Color32::from_rgb(16, 20, 27),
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
            conflict_current_bg: Color32::from_rgb(18, 36, 56),
            conflict_current_fg: Color32::from_rgb(155, 212, 255),
            conflict_current_border: Color32::from_rgb(56, 139, 253),
            conflict_current_hover_bg: Color32::from_rgb(26, 62, 102),
            conflict_current_hover_border: Color32::from_rgb(121, 192, 255),
            conflict_incoming_bg: Color32::from_rgb(42, 24, 62),
            conflict_incoming_fg: Color32::from_rgb(210, 168, 255),
            conflict_incoming_border: Color32::from_rgb(163, 113, 247),
            conflict_incoming_hover_bg: Color32::from_rgb(68, 36, 104),
            conflict_incoming_hover_border: Color32::from_rgb(210, 168, 255),
            conflict_base_bg: Color32::from_rgb(38, 34, 22),
            conflict_base_fg: Color32::from_rgb(218, 196, 138),
            conflict_dim_bg: Color32::from_rgb(16, 19, 24),
            conflict_dim_fg: Color32::from_rgb(92, 100, 110),
            conflict_resolved_bg: Color32::from_rgb(18, 44, 28),
            conflict_resolved_border: Color32::from_rgb(63, 185, 80),
            conflict_resolved_fg: Color32::from_rgb(138, 236, 148),
            syntax_keyword: Color32::from_rgb(255, 123, 114),
            syntax_string: Color32::from_rgb(165, 214, 255),
            syntax_comment: Color32::from_rgb(139, 148, 158),
            syntax_number: Color32::from_rgb(121, 192, 255),
            syntax_type: Color32::from_rgb(255, 166, 87),
            syntax_function: Color32::from_rgb(210, 168, 255),
            syntax_operator: Color32::from_rgb(121, 192, 255),
        },
        ThemeMode::Light => ThemePalette {
            // Mac OS X Lion inspired brushed aluminum / light silver-gray palette
            card_bg: Color32::from_rgb(238, 240, 243),
            card_selected_bg: Color32::from_rgb(213, 228, 247),
            card_header_bg: Color32::from_rgb(220, 223, 229),
            card_border: Color32::from_rgb(194, 199, 208),
            card_selected_border: Color32::from_rgb(74, 137, 220),
            diff_card_bg: Color32::from_rgb(246, 247, 249),
            canvas_bg: Color32::WHITE,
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
            conflict_current_bg: Color32::from_rgb(224, 238, 252),
            conflict_current_fg: Color32::from_rgb(16, 70, 140),
            conflict_current_border: Color32::from_rgb(56, 124, 218),
            conflict_current_hover_bg: Color32::from_rgb(186, 218, 252),
            conflict_current_hover_border: Color32::from_rgb(20, 92, 196),
            conflict_incoming_bg: Color32::from_rgb(238, 228, 252),
            conflict_incoming_fg: Color32::from_rgb(96, 40, 168),
            conflict_incoming_border: Color32::from_rgb(130, 80, 223),
            conflict_incoming_hover_bg: Color32::from_rgb(214, 192, 248),
            conflict_incoming_hover_border: Color32::from_rgb(102, 45, 196),
            conflict_base_bg: Color32::from_rgb(248, 242, 222),
            conflict_base_fg: Color32::from_rgb(110, 86, 28),
            conflict_dim_bg: Color32::from_rgb(232, 234, 238),
            conflict_dim_fg: Color32::from_rgb(148, 154, 164),
            conflict_resolved_bg: Color32::from_rgb(224, 246, 230),
            conflict_resolved_border: Color32::from_rgb(38, 148, 66),
            conflict_resolved_fg: Color32::from_rgb(18, 96, 42),
            syntax_keyword: Color32::from_rgb(207, 34, 46),
            syntax_string: Color32::from_rgb(10, 48, 105),
            syntax_comment: Color32::from_rgb(110, 119, 129),
            syntax_number: Color32::from_rgb(5, 80, 174),
            syntax_type: Color32::from_rgb(149, 56, 0),
            syntax_function: Color32::from_rgb(130, 80, 223),
            syntax_operator: Color32::from_rgb(5, 80, 174),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisualColors {
    pub panel_fill: Color32,
    pub window_fill: Color32,
    pub extreme_bg: Color32,
    pub text_primary: Color32,
    pub selection_bg: Color32,
    pub chrome_caption: Color32,
    pub chrome_text: Color32,
    pub chrome_border: Color32,
}

#[derive(Clone, Debug)]
pub struct CustomThemeDef {
    pub id: String,
    pub name: String,
    pub author: String,
    pub base: ThemeMode,
    pub visuals: VisualColors,
    pub palette: ThemePalette,
    pub source_path: Option<PathBuf>,
}

static ACTIVE_CUSTOM_THEME: RwLock<Option<CustomThemeDef>> = RwLock::new(None);

pub fn base_visual_colors(mode: ThemeMode) -> VisualColors {
    match mode {
        ThemeMode::Dark => VisualColors {
            panel_fill: Color32::from_rgb(13, 17, 23),
            window_fill: Color32::from_rgb(22, 27, 34),
            extreme_bg: Color32::from_rgb(1, 4, 9),
            text_primary: Color32::from_rgb(230, 237, 243),
            selection_bg: Color32::from_rgb(31, 111, 235),
            chrome_caption: Color32::from_rgb(13, 17, 23),
            chrome_text: Color32::from_rgb(230, 237, 243),
            chrome_border: Color32::from_rgb(48, 54, 61),
        },
        ThemeMode::Light => VisualColors {
            panel_fill: Color32::from_rgb(228, 230, 234),
            window_fill: Color32::from_rgb(236, 238, 241),
            extreme_bg: Color32::from_rgb(250, 251, 252),
            text_primary: Color32::from_rgb(31, 36, 43),
            selection_bg: Color32::from_rgb(74, 137, 220),
            chrome_caption: Color32::from_rgb(228, 230, 234),
            chrome_text: Color32::from_rgb(31, 36, 43),
            chrome_border: Color32::from_rgb(176, 182, 192),
        },
    }
}

pub fn set_active_custom_theme(theme: Option<CustomThemeDef>) {
    if let Ok(mut guard) = ACTIVE_CUSTOM_THEME.write() {
        *guard = theme;
    }
}

fn active_custom_theme_snapshot() -> Option<CustomThemeDef> {
    ACTIVE_CUSTOM_THEME.read().ok().and_then(|g| g.clone())
}

pub fn effective_base_mode(fallback: ThemeMode) -> ThemeMode {
    active_custom_theme_snapshot()
        .map(|c| c.base)
        .unwrap_or(fallback)
}

pub fn palette(mode: ThemeMode) -> ThemePalette {
    if let Some(custom) = active_custom_theme_snapshot() {
        return custom.palette;
    }
    base_palette(mode)
}

pub fn resolve_draft_theme<'a>(
    mode: ThemeMode,
    custom_id: &str,
    catalog: &'a [CustomThemeDef],
) -> (ThemeMode, VisualColors, ThemePalette, Option<&'a CustomThemeDef>) {
    let trimmed = custom_id.trim();
    if !trimmed.is_empty()
        && let Some(found) = catalog.iter().find(|c| c.id == trimmed)
    {
        return (found.base, found.visuals, found.palette, Some(found));
    }
    (mode, base_visual_colors(mode), base_palette(mode), None)
}

pub fn parse_hex_color(raw: &str) -> Option<Color32> {
    let s = raw.trim();
    let hex = s.strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            Some(Color32::from_rgb(r * 17, g * 17, b * 17))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Color32::from_rgb(r, g, b))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(Color32::from_rgba_unmultiplied(r, g, b, a))
        }
        _ => None,
    }
}

pub fn format_hex_color(c: Color32) -> String {
    if c.a() == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c.r(), c.g(), c.b(), c.a())
    }
}

fn blend_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) * (1.0 - t) + (y as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()), a.a())
}

struct ThemeJsonCursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ThemeJsonCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        match self.next_byte() {
            Some(b) if b == expected => Ok(()),
            _ => Err(if i18n::is_es() {
                format!(
                    "JSON de tema inválido: se esperaba '{}' en la posición {}.",
                    expected as char, self.pos
                )
            } else {
                format!(
                    "Invalid theme JSON: expected '{}' at position {}.",
                    expected as char, self.pos
                )
            }),
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = self.next_byte().ok_or_else(|| {
                t(
                    "Secuencia \\u incompleta en JSON de tema.",
                    "Incomplete \\u escape in theme JSON.",
                )
                .to_string()
            })?;
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => {
                    return Err(t(
                        "Dígito hexadecimal inválido en secuencia \\u.",
                        "Invalid hex digit in \\u escape sequence.",
                    )
                    .to_string());
                }
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        loop {
            let b = self.peek().ok_or_else(|| {
                t(
                    "Cadena JSON sin cierre '\"'.",
                    "Unterminated JSON string.",
                )
                .to_string()
            })?;
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self.next_byte().ok_or_else(|| {
                    t("Escape JSON incompleto.", "Incomplete JSON escape.").to_string()
                })?;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(t(
                                    "Par sustituto UTF-16 incompleto en JSON.",
                                    "Incomplete UTF-16 surrogate pair in JSON.",
                                )
                                .to_string());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(t(
                                    "Par sustituto UTF-16 inválido en JSON.",
                                    "Invalid UTF-16 surrogate pair in JSON.",
                                )
                                .to_string());
                            }
                            let cp = 0x10000
                                + ((((code as u32) - 0xD800) << 10) | ((low as u32) - 0xDC00));
                            let ch = char::from_u32(cp).ok_or_else(|| {
                                t("Código Unicode inválido en JSON.", "Invalid Unicode in JSON.")
                                    .to_string()
                            })?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code as u32).ok_or_else(|| {
                                t("Código Unicode inválido en JSON.", "Invalid Unicode in JSON.")
                                    .to_string()
                            })?;
                            out.push(ch);
                        }
                    }
                    _ => {
                        return Err(t(
                            "Secuencia de escape no válida en JSON.",
                            "Invalid JSON escape sequence.",
                        )
                        .to_string());
                    }
                }
                continue;
            }
            if b < 0x20 {
                return Err(t(
                    "Carácter de control sin escapar en cadena JSON.",
                    "Unescaped control character in JSON string.",
                )
                .to_string());
            }
            let rest = &self.src[self.pos..];
            let ch = rest.chars().next().ok_or_else(|| {
                t("UTF-8 inválido en JSON.", "Invalid UTF-8 in JSON.").to_string()
            })?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
    }

    fn skip_value(&mut self, depth: usize) -> Result<(), String> {
        if depth > 32 {
            return Err(t(
                "El archivo JSON supera la profundidad máxima.",
                "JSON exceeds maximum nesting depth.",
            )
            .to_string());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'"') => {
                let _ = self.parse_string()?;
                Ok(())
            }
            Some(b'{') => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_ws();
                    let _ = self.parse_string()?;
                    self.skip_ws();
                    self.expect_byte(b':')?;
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.next_byte() {
                        Some(b',') => continue,
                        Some(b'}') => return Ok(()),
                        _ => {
                            return Err(t(
                                "Se esperaba ',' o '}' en objeto JSON.",
                                "Expected ',' or '}' in JSON object.",
                            )
                            .to_string());
                        }
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.next_byte() {
                        Some(b',') => continue,
                        Some(b']') => return Ok(()),
                        _ => {
                            return Err(t(
                                "Se esperaba ',' o ']' en arreglo JSON.",
                                "Expected ',' or ']' in JSON array.",
                            )
                            .to_string());
                        }
                    }
                }
            }
            Some(b't') if self.bytes[self.pos..].starts_with(b"true") => {
                self.pos += 4;
                Ok(())
            }
            Some(b'f') if self.bytes[self.pos..].starts_with(b"false") => {
                self.pos += 5;
                Ok(())
            }
            Some(b'n') if self.bytes[self.pos..].starts_with(b"null") => {
                self.pos += 4;
                Ok(())
            }
            Some(b'-' | b'0'..=b'9') => {
                while let Some(b) = self.peek() {
                    if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                Ok(())
            }
            _ => Err(t(
                "Valor JSON inesperado en archivo de tema.",
                "Unexpected JSON value in theme file.",
            )
            .to_string()),
        }
    }

    fn parse_colors_object(&mut self) -> Result<HashMap<String, String>, String> {
        self.expect_byte(b'{')?;
        self.skip_ws();
        let mut map = HashMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(map);
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect_byte(b':')?;
            self.skip_ws();
            if self.peek() == Some(b'"') {
                let val = self.parse_string()?;
                map.insert(key.trim().to_ascii_lowercase(), val);
            } else {
                self.skip_value(1)?;
            }
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => return Ok(map),
                _ => {
                    return Err(t(
                        "Se esperaba ',' o '}' dentro de 'colors'.",
                        "Expected ',' or '}' inside 'colors'.",
                    )
                    .to_string());
                }
            }
        }
    }
}

fn parse_color_field(colors: &HashMap<String, String>, key: &str) -> Result<Option<Color32>, String> {
    let Some(raw) = colors.get(key) else {
        return Ok(None);
    };
    parse_hex_color(raw).map(Some).ok_or_else(|| {
        if i18n::is_es() {
            format!("Color hexadecimal inválido en '{key}': '{raw}' (usa #RGB, #RRGGBB o #RRGGBBAA).")
        } else {
            format!("Invalid hex color for '{key}': '{raw}' (use #RGB, #RRGGBB or #RRGGBBAA).")
        }
    })
}

pub fn parse_theme_json(
    id: &str,
    raw: &str,
    source_path: Option<PathBuf>,
) -> Result<CustomThemeDef, String> {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut cursor = ThemeJsonCursor::new(trimmed);
    cursor.skip_ws();
    cursor.expect_byte(b'{')?;
    cursor.skip_ws();

    let mut name: Option<String> = None;
    let mut author: Option<String> = None;
    let mut base_str: Option<String> = None;
    let mut colors: HashMap<String, String> = HashMap::new();

    if cursor.peek() == Some(b'}') {
        cursor.pos += 1;
    } else {
        loop {
            cursor.skip_ws();
            let key = cursor.parse_string()?;
            cursor.skip_ws();
            cursor.expect_byte(b':')?;
            cursor.skip_ws();
            match key.as_str() {
                "name" if cursor.peek() == Some(b'"') => name = Some(cursor.parse_string()?),
                "author" if cursor.peek() == Some(b'"') => author = Some(cursor.parse_string()?),
                "base" if cursor.peek() == Some(b'"') => base_str = Some(cursor.parse_string()?),
                "colors" if cursor.peek() == Some(b'{') => colors = cursor.parse_colors_object()?,
                _ => cursor.skip_value(1)?,
            }
            cursor.skip_ws();
            match cursor.next_byte() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => {
                    return Err(t(
                        "Se esperaba ',' o '}' en la raíz del JSON de tema.",
                        "Expected ',' or '}' in theme JSON root.",
                    )
                    .to_string());
                }
            }
        }
    }

    cursor.skip_ws();
    if cursor.pos < cursor.src.len() {
        return Err(t(
            "El archivo de tema contiene caracteres extra al final.",
            "Theme JSON file contains trailing characters.",
        )
        .to_string());
    }

    let name = name.map(|s| s.trim().to_string()).unwrap_or_default();
    if name.is_empty() {
        return Err(t(
            "El tema JSON debe incluir un campo 'name' no vacío.",
            "Theme JSON must include a non-empty 'name' field.",
        )
        .to_string());
    }

    let base = base_str
        .as_deref()
        .map(ThemeMode::from_str)
        .unwrap_or(ThemeMode::Dark);
    let author = author
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| t("Personalizado", "Custom").to_string());

    let mut visuals = base_visual_colors(base);
    let mut pal = base_palette(base);

    // Pass 1: shorthand cascade keys
    if let Some(c) = parse_color_field(&colors, "panel_bg")? {
        visuals.panel_fill = c;
        visuals.chrome_caption = c;
    }
    if let Some(c) = parse_color_field(&colors, "window_bg")? {
        visuals.window_fill = c;
    }
    if let Some(c) = parse_color_field(&colors, "extreme_bg")? {
        visuals.extreme_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "text")? {
        visuals.text_primary = c;
        visuals.chrome_text = c;
        pal.diff_ctx_fg = c;
        pal.ref_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "accent")? {
        pal.accent_blue = c;
        pal.card_selected_border = c;
        visuals.selection_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "border")? {
        pal.card_border = c;
        pal.divider = c;
        visuals.chrome_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "card_bg")? {
        pal.card_bg = c;
        pal.diff_card_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "surface_bg")? {
        pal.canvas_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "canvas_bg")? {
        pal.canvas_bg = c;
    }

    // Pass 2: fine-grained VisualColors & ThemePalette keys
    if let Some(c) = parse_color_field(&colors, "panel_fill")? {
        visuals.panel_fill = c;
    }
    if let Some(c) = parse_color_field(&colors, "window_fill")? {
        visuals.window_fill = c;
    }
    if let Some(c) = parse_color_field(&colors, "text_primary")? {
        visuals.text_primary = c;
    }
    if let Some(c) = parse_color_field(&colors, "selection_bg")? {
        visuals.selection_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "chrome_caption")? {
        visuals.chrome_caption = c;
    }
    if let Some(c) = parse_color_field(&colors, "chrome_text")? {
        visuals.chrome_text = c;
    }
    if let Some(c) = parse_color_field(&colors, "chrome_border")? {
        visuals.chrome_border = c;
    }

    if let Some(c) = parse_color_field(&colors, "card_selected_bg")? {
        pal.card_selected_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "card_header_bg")? {
        pal.card_header_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "card_border")? {
        pal.card_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "card_selected_border")? {
        pal.card_selected_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_card_bg")? {
        pal.diff_card_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "sub_box_bg")? {
        pal.sub_box_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "text_muted")? {
        pal.text_muted = c;
    }
    if let Some(c) = parse_color_field(&colors, "accent_blue")? {
        pal.accent_blue = c;
    }
    if let Some(c) = parse_color_field(&colors, "badge_local_bg")? {
        pal.badge_local_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "badge_local_fg")? {
        pal.badge_local_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "staged_badge_bg")? {
        pal.staged_badge_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "staged_badge_fg")? {
        pal.staged_badge_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "ref_remote_bg")? {
        pal.ref_remote_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "ref_local_bg")? {
        pal.ref_local_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "ref_fg")? {
        pal.ref_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "warn_box_bg")? {
        pal.warn_box_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "warn_box_border")? {
        pal.warn_box_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "warn_box_fg")? {
        pal.warn_box_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "error_fg")? {
        pal.error_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "success_fg")? {
        pal.success_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "star_active")? {
        pal.star_active = c;
    }
    if let Some(c) = parse_color_field(&colors, "star_inactive")? {
        pal.star_inactive = c;
    }
    if let Some(c) = parse_color_field(&colors, "status_added")? {
        pal.status_added = c;
    }
    if let Some(c) = parse_color_field(&colors, "status_deleted")? {
        pal.status_deleted = c;
    }
    if let Some(c) = parse_color_field(&colors, "status_renamed")? {
        pal.status_renamed = c;
    }
    if let Some(c) = parse_color_field(&colors, "status_modified")? {
        pal.status_modified = c;
    }
    if let Some(c) = parse_color_field(&colors, "commit_btn_enabled")? {
        pal.commit_btn_enabled = c;
    }
    if let Some(c) = parse_color_field(&colors, "commit_btn_disabled")? {
        pal.commit_btn_disabled = c;
    }
    if let Some(c) = parse_color_field(&colors, "commit_btn_fg")? {
        pal.commit_btn_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "toast_bg")? {
        pal.toast_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "line_num_fg")? {
        pal.line_num_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "divider")? {
        pal.divider = c;
    }
    if let Some(c) = parse_color_field(&colors, "search_match_bg")? {
        pal.search_match_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "search_match_fg")? {
        pal.search_match_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_del_bg")? {
        pal.diff_del_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_del_fg")? {
        pal.diff_del_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_del_inline")? {
        pal.diff_del_inline = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_add_bg")? {
        pal.diff_add_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_add_fg")? {
        pal.diff_add_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_add_inline")? {
        pal.diff_add_inline = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_hunk_bg")? {
        pal.diff_hunk_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_hunk_fg")? {
        pal.diff_hunk_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_empty_bg")? {
        pal.diff_empty_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_empty_fg")? {
        pal.diff_empty_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "diff_ctx_fg")? {
        pal.diff_ctx_fg = c;
    }

    if let Some(c) = parse_color_field(&colors, "conflict_current_bg")? {
        pal.conflict_current_bg = c;
        pal.conflict_current_hover_bg = blend_color(c, pal.accent_blue, 0.28);
    }
    if let Some(c) = parse_color_field(&colors, "conflict_current_fg")? {
        pal.conflict_current_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_current_border")? {
        pal.conflict_current_border = c;
        pal.conflict_current_hover_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_current_hover_bg")? {
        pal.conflict_current_hover_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_current_hover_border")? {
        pal.conflict_current_hover_border = c;
    }

    if let Some(c) = parse_color_field(&colors, "conflict_incoming_bg")? {
        pal.conflict_incoming_bg = c;
        pal.conflict_incoming_hover_bg = blend_color(c, pal.status_renamed, 0.28);
    }
    if let Some(c) = parse_color_field(&colors, "conflict_incoming_fg")? {
        pal.conflict_incoming_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_incoming_border")? {
        pal.conflict_incoming_border = c;
        pal.conflict_incoming_hover_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_incoming_hover_bg")? {
        pal.conflict_incoming_hover_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_incoming_hover_border")? {
        pal.conflict_incoming_hover_border = c;
    }

    if let Some(c) = parse_color_field(&colors, "conflict_base_bg")? {
        pal.conflict_base_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_base_fg")? {
        pal.conflict_base_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_dim_bg")? {
        pal.conflict_dim_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_dim_fg")? {
        pal.conflict_dim_fg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_resolved_bg")? {
        pal.conflict_resolved_bg = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_resolved_border")? {
        pal.conflict_resolved_border = c;
    }
    if let Some(c) = parse_color_field(&colors, "conflict_resolved_fg")? {
        pal.conflict_resolved_fg = c;
    }

    if let Some(c) = parse_color_field(&colors, "syntax_keyword")? {
        pal.syntax_keyword = c;
    }
    if let Some(c) = parse_color_field(&colors, "syntax_string")? {
        pal.syntax_string = c;
    }
    if let Some(c) = parse_color_field(&colors, "syntax_comment")? {
        pal.syntax_comment = c;
    }
    if let Some(c) = parse_color_field(&colors, "syntax_number")? {
        pal.syntax_number = c;
    }
    if let Some(c) = parse_color_field(&colors, "syntax_type")? {
        pal.syntax_type = c;
    }
    if let Some(c) = parse_color_field(&colors, "syntax_function")? {
        pal.syntax_function = c;
    }
    if let Some(c) = parse_color_field(&colors, "syntax_operator")? {
        pal.syntax_operator = c;
    }

    Ok(CustomThemeDef {
        id: id.to_string(),
        name,
        author,
        base,
        visuals,
        palette: pal,
        source_path,
    })
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

pub fn export_theme_template_json(
    name: &str,
    author: &str,
    base: ThemeMode,
    visuals: &VisualColors,
    pal: &ThemePalette,
) -> String {
    let entries: [(&str, Color32); 82] = [
        ("panel_bg", visuals.panel_fill),
        ("window_bg", visuals.window_fill),
        ("extreme_bg", visuals.extreme_bg),
        ("text", visuals.text_primary),
        ("accent", pal.accent_blue),
        ("border", pal.card_border),
        ("selection_bg", visuals.selection_bg),
        ("chrome_caption", visuals.chrome_caption),
        ("chrome_text", visuals.chrome_text),
        ("chrome_border", visuals.chrome_border),
        ("card_bg", pal.card_bg),
        ("card_selected_bg", pal.card_selected_bg),
        ("card_header_bg", pal.card_header_bg),
        ("card_border", pal.card_border),
        ("card_selected_border", pal.card_selected_border),
        ("diff_card_bg", pal.diff_card_bg),
        ("canvas_bg", pal.canvas_bg),
        ("sub_box_bg", pal.sub_box_bg),
        ("text_muted", pal.text_muted),
        ("accent_blue", pal.accent_blue),
        ("badge_local_bg", pal.badge_local_bg),
        ("badge_local_fg", pal.badge_local_fg),
        ("staged_badge_bg", pal.staged_badge_bg),
        ("staged_badge_fg", pal.staged_badge_fg),
        ("ref_remote_bg", pal.ref_remote_bg),
        ("ref_local_bg", pal.ref_local_bg),
        ("ref_fg", pal.ref_fg),
        ("warn_box_bg", pal.warn_box_bg),
        ("warn_box_border", pal.warn_box_border),
        ("warn_box_fg", pal.warn_box_fg),
        ("error_fg", pal.error_fg),
        ("success_fg", pal.success_fg),
        ("star_active", pal.star_active),
        ("star_inactive", pal.star_inactive),
        ("status_added", pal.status_added),
        ("status_deleted", pal.status_deleted),
        ("status_renamed", pal.status_renamed),
        ("status_modified", pal.status_modified),
        ("commit_btn_enabled", pal.commit_btn_enabled),
        ("commit_btn_disabled", pal.commit_btn_disabled),
        ("commit_btn_fg", pal.commit_btn_fg),
        ("toast_bg", pal.toast_bg),
        ("line_num_fg", pal.line_num_fg),
        ("divider", pal.divider),
        ("search_match_bg", pal.search_match_bg),
        ("search_match_fg", pal.search_match_fg),
        ("diff_del_bg", pal.diff_del_bg),
        ("diff_del_fg", pal.diff_del_fg),
        ("diff_del_inline", pal.diff_del_inline),
        ("diff_add_bg", pal.diff_add_bg),
        ("diff_add_fg", pal.diff_add_fg),
        ("diff_add_inline", pal.diff_add_inline),
        ("diff_hunk_bg", pal.diff_hunk_bg),
        ("diff_hunk_fg", pal.diff_hunk_fg),
        ("diff_empty_bg", pal.diff_empty_bg),
        ("diff_empty_fg", pal.diff_empty_fg),
        ("diff_ctx_fg", pal.diff_ctx_fg),
        ("conflict_current_bg", pal.conflict_current_bg),
        ("conflict_current_fg", pal.conflict_current_fg),
        ("conflict_current_border", pal.conflict_current_border),
        ("conflict_current_hover_bg", pal.conflict_current_hover_bg),
        ("conflict_current_hover_border", pal.conflict_current_hover_border),
        ("conflict_incoming_bg", pal.conflict_incoming_bg),
        ("conflict_incoming_fg", pal.conflict_incoming_fg),
        ("conflict_incoming_border", pal.conflict_incoming_border),
        ("conflict_incoming_hover_bg", pal.conflict_incoming_hover_bg),
        ("conflict_incoming_hover_border", pal.conflict_incoming_hover_border),
        ("conflict_base_bg", pal.conflict_base_bg),
        ("conflict_base_fg", pal.conflict_base_fg),
        ("conflict_dim_bg", pal.conflict_dim_bg),
        ("conflict_dim_fg", pal.conflict_dim_fg),
        ("conflict_resolved_bg", pal.conflict_resolved_bg),
        ("conflict_resolved_border", pal.conflict_resolved_border),
        ("conflict_resolved_fg", pal.conflict_resolved_fg),
        ("syntax_keyword", pal.syntax_keyword),
        ("syntax_string", pal.syntax_string),
        ("syntax_comment", pal.syntax_comment),
        ("syntax_number", pal.syntax_number),
        ("syntax_type", pal.syntax_type),
        ("syntax_function", pal.syntax_function),
        ("syntax_operator", pal.syntax_operator),
        ("panel_fill", visuals.panel_fill),
    ];

    let mut out = format!(
        "{{\n  \"name\": \"{}\",\n  \"author\": \"{}\",\n  \"base\": \"{}\",\n  \"colors\": {{\n",
        escape_json_str(name),
        escape_json_str(author),
        base.as_str()
    );
    for (idx, (k, col)) in entries.iter().enumerate() {
        out.push_str("    \"");
        out.push_str(k);
        out.push_str("\": \"");
        out.push_str(&format_hex_color(*col));
        out.push('"');
        if idx + 1 < entries.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  }\n}\n");
    out
}

const BUILTIN_THEME_SOURCES: [(&str, &str); 6] = [
    ("builtin:tokyo-night", include_str!("../themes/tokyo-night.json")),
    ("builtin:dracula", include_str!("../themes/dracula.json")),
    ("builtin:nord", include_str!("../themes/nord.json")),
    (
        "builtin:catppuccin-mocha",
        include_str!("../themes/catppuccin-mocha.json"),
    ),
    ("builtin:gruvbox-dark", include_str!("../themes/gruvbox-dark.json")),
    (
        "builtin:catppuccin-latte",
        include_str!("../themes/catppuccin-latte.json"),
    ),
];

pub fn builtin_custom_themes() -> Vec<CustomThemeDef> {
    BUILTIN_THEME_SOURCES
        .iter()
        .filter_map(|(id, raw)| parse_theme_json(id, raw, None).ok())
        .collect()
}

fn read_theme_file_bounded(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    file.take((MAX_THEME_FILE_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > MAX_THEME_FILE_BYTES {
        return Err(t(
            "El archivo de tema supera el límite de 256 KB.",
            "Theme file exceeds the 256 KB limit.",
        )
        .to_string());
    }
    String::from_utf8(buf).map_err(|_| {
        t(
            "El archivo de tema debe estar codificado en UTF-8.",
            "Theme file must be UTF-8 encoded.",
        )
        .to_string()
    })
}

pub fn load_themes_from_dir(dir: &Path) -> Vec<CustomThemeDef> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut loaded = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_json || !path.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(raw) = read_theme_file_bounded(&path) else {
            continue;
        };
        let id = format!("file:{file_name}");
        if let Ok(parsed) = parse_theme_json(&id, &raw, Some(path.clone())) {
            loaded.push(parsed);
        }
    }
    loaded.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    loaded
}

pub fn load_all_themes(dir: &Path) -> Vec<CustomThemeDef> {
    let mut all = builtin_custom_themes();
    all.extend(load_themes_from_dir(dir));
    all
}

fn sanitize_theme_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "custom-theme".to_string()
    } else {
        slug
    }
}

pub fn import_theme_file_to_dir(src: &Path, themes_dir: &Path) -> Result<CustomThemeDef, String> {
    let raw = read_theme_file_bounded(src)?;
    let parsed = parse_theme_json("pending", &raw, None)?;
    fs::create_dir_all(themes_dir).map_err(|e| e.to_string())?;
    let file_name = format!("{}.json", sanitize_theme_slug(&parsed.name));
    let dest = themes_dir.join(&file_name);
    fs::write(&dest, raw.as_bytes()).map_err(|e| e.to_string())?;
    Ok(CustomThemeDef {
        id: format!("file:{file_name}"),
        source_path: Some(dest),
        ..parsed
    })
}

fn build_custom_visuals(base: ThemeMode, vc: &VisualColors, pal: &ThemePalette) -> egui::Visuals {
    let mut v = match base {
        ThemeMode::Dark => egui::Visuals::dark(),
        ThemeMode::Light => egui::Visuals::light(),
    };
    v.panel_fill = vc.panel_fill;
    v.window_fill = vc.window_fill;
    v.extreme_bg_color = vc.extreme_bg;
    v.faint_bg_color = pal.sub_box_bg;
    v.override_text_color = Some(vc.text_primary);
    v.window_stroke = Stroke::new(1.0_f32, vc.chrome_border);

    v.widgets.noninteractive.bg_fill = vc.panel_fill;
    v.widgets.noninteractive.weak_bg_fill = pal.card_header_bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.card_border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, vc.text_primary);

    v.widgets.inactive.bg_fill = pal.sub_box_bg;
    v.widgets.inactive.weak_bg_fill = pal.card_bg;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.card_border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, vc.text_primary);

    v.widgets.hovered.bg_fill = pal.card_selected_bg;
    v.widgets.hovered.weak_bg_fill = blend_color(pal.sub_box_bg, pal.accent_blue, 0.22);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent_blue);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, vc.text_primary);

    v.widgets.active.bg_fill = blend_color(pal.card_selected_bg, pal.accent_blue, 0.30);
    v.widgets.active.weak_bg_fill = blend_color(pal.card_selected_bg, pal.accent_blue, 0.35);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent_blue);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, vc.text_primary);

    v.selection.bg_fill = vc.selection_bg;
    v.selection.stroke = Stroke::new(1.0_f32, pal.accent_blue);
    v
}

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) {
    let (effective_mode, mut visuals) = if let Some(custom) = active_custom_theme_snapshot() {
        (
            custom.base,
            build_custom_visuals(custom.base, &custom.visuals, &custom.palette),
        )
    } else {
        let v = match mode {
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
        (mode, v)
    };

    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.window_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(if effective_mode == ThemeMode::Dark {
            140
        } else {
            55
        }),
    };

    ctx.set_visuals(visuals);

    let sys_theme = match effective_mode {
        ThemeMode::Dark => egui::SystemTheme::Dark,
        ThemeMode::Light => egui::SystemTheme::Light,
    };
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(sys_theme));
}

#[cfg(any(windows, test))]
pub fn window_chrome_colors(mode: ThemeMode) -> (Color32, Color32, Color32) {
    if let Some(custom) = active_custom_theme_snapshot() {
        return (
            custom.visuals.chrome_caption,
            custom.visuals.chrome_text,
            custom.visuals.chrome_border,
        );
    }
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

    let dark_mode = effective_base_mode(mode) == ThemeMode::Dark;
    let dark: i32 = if dark_mode { 1 } else { 0 };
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

    #[test]
    fn builtin_creator_themes_all_parse_validly() {
        let builtins = builtin_custom_themes();
        assert_eq!(builtins.len(), 6);
        assert!(builtins.iter().any(|t| t.name == "Tokyo Night" && t.base == ThemeMode::Dark));
        assert!(builtins.iter().any(|t| t.name == "Dracula" && t.base == ThemeMode::Dark));
        assert!(builtins.iter().any(|t| t.name == "Nord" && t.base == ThemeMode::Dark));
        assert!(builtins.iter().any(|t| t.name == "Catppuccin Mocha" && t.base == ThemeMode::Dark));
        assert!(builtins.iter().any(|t| t.name == "Gruvbox Dark" && t.base == ThemeMode::Dark));
        assert!(builtins.iter().any(|t| t.name == "Catppuccin Latte" && t.base == ThemeMode::Light));
    }

    #[test]
    fn parse_theme_json_supports_partial_overrides_and_rejects_bad_hex() {
        let raw = r##"{
            "name": "Midnight Minimal",
            "author": "Dev",
            "base": "dark",
            "colors": {
                "panel_bg": "#112233",
                "accent": "#ffaa00",
                "canvas_bg": "#101520",
                "syntax_keyword": "#ee88cc"
            }
        }"##;
        let parsed = parse_theme_json("test:min", raw, None).expect("parse partial");
        assert_eq!(parsed.name, "Midnight Minimal");
        assert_eq!(parsed.author, "Dev");
        assert_eq!(parsed.base, ThemeMode::Dark);
        assert_eq!(parsed.visuals.panel_fill, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(parsed.visuals.chrome_caption, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(parsed.palette.accent_blue, Color32::from_rgb(0xff, 0xaa, 0x00));
        assert_eq!(parsed.palette.canvas_bg, Color32::from_rgb(0x10, 0x15, 0x20));
        assert_eq!(parsed.palette.syntax_keyword, Color32::from_rgb(0xee, 0x88, 0xcc));
        // Unspecified fields inherit cleanly from base dark palette
        assert_eq!(parsed.palette.diff_add_fg, base_palette(ThemeMode::Dark).diff_add_fg);
        assert_eq!(parsed.palette.syntax_string, base_palette(ThemeMode::Dark).syntax_string);

        let bad_hex = r##"{ "name": "Broken", "colors": { "accent": "#12345" } }"##;
        assert!(parse_theme_json("bad", bad_hex, None).is_err());

        let missing_name = r#"{ "base": "light", "colors": {} }"#;
        assert!(parse_theme_json("no-name", missing_name, None).is_err());
    }

    #[test]
    fn export_theme_template_json_roundtrips_cleanly() {
        let base = ThemeMode::Light;
        let vc = base_visual_colors(base);
        let pal = base_palette(base);
        let json = export_theme_template_json("My Custom Light", "Tester", base, &vc, &pal);
        let reparsed = parse_theme_json("test:rt", &json, None).expect("roundtrip parse");
        assert_eq!(reparsed.name, "My Custom Light");
        assert_eq!(reparsed.author, "Tester");
        assert_eq!(reparsed.base, ThemeMode::Light);
        assert_eq!(reparsed.palette.canvas_bg, pal.canvas_bg);
        assert_eq!(reparsed.palette.accent_blue, pal.accent_blue);
        assert_eq!(reparsed.palette.syntax_keyword, pal.syntax_keyword);
        assert_eq!(reparsed.palette.syntax_string, pal.syntax_string);
        assert_eq!(reparsed.visuals, vc);
    }

    #[test]
    fn load_themes_from_dir_reads_valid_json_and_skips_invalid() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(303);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_themes_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp themes dir");

        fs::write(
            dir.join("valid.json"),
            r##"{"name": "Valid User Theme", "base": "dark", "colors": {"accent": "#5af"}}"##,
        )
        .expect("write valid");
        fs::write(dir.join("broken.json"), r#"{ not json"#).expect("write broken");
        fs::write(dir.join("notes.txt"), "ignore me").expect("write txt");

        let loaded = load_themes_from_dir(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "file:valid.json");
        assert_eq!(loaded[0].name, "Valid User Theme");
        assert_eq!(
            loaded[0].palette.accent_blue,
            Color32::from_rgb(0x55, 0xaa, 0xff)
        );

        let src_import = dir.join("source_export.json");
        fs::write(
            &src_import,
            r##"{"name": "Ocean Breeze!", "base": "light", "colors": {"accent": "#0077cc"}}"##,
        )
        .expect("write src import");
        let dest_dir = dir.join("installed");
        let imported = import_theme_file_to_dir(&src_import, &dest_dir).expect("import theme");
        assert_eq!(imported.id, "file:ocean-breeze.json");
        assert!(dest_dir.join("ocean-breeze.json").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
