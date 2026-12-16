use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    pub fn is_es(self) -> bool {
        matches!(self, Lang::Es)
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Es => "Español",
            Lang::En => "English",
        }
    }
}

static CURRENT_LANG: AtomicU8 = AtomicU8::new(0);
static DETECTED_OS_LANG: OnceLock<Lang> = OnceLock::new();

pub fn current_lang() -> Lang {
    match CURRENT_LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        _ => Lang::Es,
    }
}

pub fn set_current_lang(lang: Lang) {
    let val = match lang {
        Lang::Es => 0,
        Lang::En => 1,
    };
    CURRENT_LANG.store(val, Ordering::Relaxed);
}

#[inline]
pub fn is_es() -> bool {
    current_lang().is_es()
}

#[inline]
pub const fn tr(lang: Lang, es: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Es => es,
        Lang::En => en,
    }
}

#[inline]
pub fn t(es: &'static str, en: &'static str) -> &'static str {
    tr(current_lang(), es, en)
}

pub fn parse_locale_tag(raw: &str) -> Option<Lang> {
    let cleaned = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim();
    if cleaned.is_empty() {
        return None;
    }

    let without_encoding = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .split('@')
        .next()
        .unwrap_or("")
        .trim();

    let primary = without_encoding
        .split(['_', '-'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if primary.is_empty() || primary == "c" || primary == "posix" {
        return None;
    }
    if !primary.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }

    if primary == "es" {
        Some(Lang::Es)
    } else {
        Some(Lang::En)
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn parse_macos_apple_languages(raw: &str) -> Option<Lang> {
    for line in raw.lines() {
        let item = line
            .trim()
            .trim_matches(|c| matches!(c, '(' | ')' | ',' | '"' | '\''))
            .trim();
        if item.is_empty() {
            continue;
        }
        if let Some(lang) = parse_locale_tag(item) {
            return Some(lang);
        }
    }
    None
}

fn detect_from_env_vars() -> Option<Lang> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key) {
            if let Some(lang) = parse_locale_tag(&val) {
                return Some(lang);
            }
        }
    }
    if let Ok(val) = std::env::var("LANGUAGE") {
        for part in val.split(':') {
            if let Some(lang) = parse_locale_tag(part) {
                return Some(lang);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_os_language_uncached() -> Lang {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }

    let lgid = unsafe { GetUserDefaultUILanguage() };
    if lgid != 0 {
        let primary_lang = lgid & 0x03FF;
        return if primary_lang == 0x0A {
            Lang::Es
        } else {
            Lang::En
        };
    }

    detect_from_env_vars().unwrap_or(Lang::En)
}

#[cfg(target_os = "macos")]
fn detect_os_language_uncached() -> Lang {
    if let Some(lang) = detect_from_env_vars() {
        return lang;
    }
    if let Ok(output) = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(lang) = parse_macos_apple_languages(&stdout) {
                return lang;
            }
        }
    }
    Lang::En
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn detect_os_language_uncached() -> Lang {
    detect_from_env_vars().unwrap_or(Lang::En)
}

pub fn detect_os_language() -> Lang {
    *DETECTED_OS_LANG.get_or_init(detect_os_language_uncached)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_tag_parsing_and_english_fallback() {
        assert_eq!(parse_locale_tag("es_MX.UTF-8"), Some(Lang::Es));
        assert_eq!(parse_locale_tag("es-419"), Some(Lang::Es));
        assert_eq!(parse_locale_tag("ES"), Some(Lang::Es));
        assert_eq!(parse_locale_tag("en_US.UTF-8"), Some(Lang::En));
        assert_eq!(parse_locale_tag("fr_FR@euro"), Some(Lang::En));
        assert_eq!(parse_locale_tag("pt-BR"), Some(Lang::En));
        assert_eq!(parse_locale_tag("C"), None);
        assert_eq!(parse_locale_tag("POSIX"), None);
        assert_eq!(parse_locale_tag("   "), None);
    }

    #[test]
    fn macos_apple_languages_parsing() {
        let es_out = "(\n    \"es-MX\",\n    \"en-US\"\n)\n";
        assert_eq!(parse_macos_apple_languages(es_out), Some(Lang::Es));

        let fr_out = "(\n    \"fr-FR\",\n    \"es-ES\"\n)\n";
        assert_eq!(parse_macos_apple_languages(fr_out), Some(Lang::En));

        assert_eq!(parse_macos_apple_languages("(\n)\n"), None);
    }

    #[test]
    fn tr_returns_expected_variant() {
        assert_eq!(tr(Lang::Es, "Hola", "Hello"), "Hola");
        assert_eq!(tr(Lang::En, "Hola", "Hello"), "Hello");
    }
}
