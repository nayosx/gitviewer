use std::env;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn normalize_path(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    #[cfg(windows)]
    {
        s = s.replace('/', "\\");
    }

    loop {
        #[cfg(windows)]
        let is_root = s == "\\" || (s.len() == 3 && s.as_bytes()[1] == b':' && s.ends_with('\\'));
        #[cfg(not(windows))]
        let is_root = s == "/";

        if is_root || s.is_empty() {
            break;
        }
        if s.ends_with('\\') || s.ends_with('/') {
            s.pop();
        } else {
            break;
        }
    }
    s
}

pub fn paths_equal(a: &str, b: &str) -> bool {
    let na = normalize_path(a);
    let nb = normalize_path(b);
    #[cfg(windows)]
    {
        na.eq_ignore_ascii_case(&nb)
    }
    #[cfg(not(windows))]
    {
        na == nb
    }
}

pub(super) fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn app_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = env::var("APPDATA")
            .or_else(|_| env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string());
        PathBuf::from(base).join("git_diff_ui")
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("git_diff_ui");
            }
        }
        PathBuf::from(".").join("git_diff_ui")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("git_diff_ui");
            }
        }
        if let Ok(home) = env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".config").join("git_diff_ui");
            }
        }
        PathBuf::from(".").join("git_diff_ui")
    }
}

pub(super) fn db_file_path() -> PathBuf {
    app_data_dir().join("git_diff_ui.sqlite")
}

pub fn themes_dir() -> PathBuf {
    app_data_dir().join("themes")
}

pub(super) fn legacy_config_file_path() -> PathBuf {
    app_data_dir().join("config.txt")
}
