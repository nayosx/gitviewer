use std::sync::Arc;

use eframe::egui;

const CODICON_TTF: &[u8] = include_bytes!("../assets/codicon.ttf");

pub const ADD: &str = "\u{ea60}";
pub const REMOVE: &str = "\u{eb3b}";
pub const REFRESH: &str = "\u{eb37}";
pub const GEAR: &str = "\u{eaf8}";
pub const CLOSE: &str = "\u{ea76}";
pub const EDIT: &str = "\u{ea73}";
pub const STAR_EMPTY: &str = "\u{ea6a}";
pub const STAR_FULL: &str = "\u{eb59}";
pub const GIT_BRANCH: &str = "\u{ec6f}";
pub const GIT_COMMIT: &str = "\u{eafc}";
pub const HISTORY: &str = "\u{ea82}";
pub const DISCARD: &str = "\u{eae2}";
pub const ARCHIVE: &str = "\u{ea98}";
pub const DIFF: &str = "\u{eae1}";
pub const COPY: &str = "\u{ebcc}";
pub const CHECK: &str = "\u{eab2}";
pub const INFO: &str = "\u{ea74}";
pub const WARNING: &str = "\u{ea6c}";
pub const CHEVRON_LEFT: &str = "\u{eab5}";
pub const CHEVRON_RIGHT: &str = "\u{eab6}";
pub const CHEVRON_DOWN: &str = "\u{eab4}";
pub const FOLDER: &str = "\u{ea83}";
pub const FOLDER_OPENED: &str = "\u{eaf7}";
pub const LINK_EXTERNAL: &str = "\u{eb14}";
pub const COLOR_MODE: &str = "\u{eac6}";
pub const SEARCH: &str = "\u{ea6d}";
pub const TERMINAL: &str = "\u{ea85}";
pub const ARROW_UP: &str = "\u{eaa1}";
pub const ARROW_DOWN: &str = "\u{ea9a}";
pub const CASE_SENSITIVE: &str = "\u{eab1}";
pub const WHOLE_WORD: &str = "\u{eb7e}";
pub const ZAP: &str = "\u{ea86}";
pub const TRASH: &str = "\u{ea81}";
pub const EXPORT: &str = "\u{ebac}";
pub const IMPORT: &str = "\u{ea78}";
pub const CLOUD_DOWNLOAD: &str = "\u{eaac}";
pub const CLOUD_UPLOAD: &str = "\u{eac3}";
pub const TAG: &str = "\u{ea66}";
pub const GLOBE: &str = "\u{eb01}";

/// Registers `codicon.ttf` as a fallback font for proportional and monospace text.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "codicon".to_string(),
        Arc::new(egui::FontData::from_static(CODICON_TTF)),
    );

    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.push("codicon".to_string());
    }
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        family.push("codicon".to_string());
    }

    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::CODICON_TTF;

    #[test]
    fn codicon_font_is_embedded_and_valid_ttf() {
        assert!(CODICON_TTF.len() > 100_000);
        assert_eq!(&CODICON_TTF[0..4], &[0x00, 0x01, 0x00, 0x00]);
    }
}
