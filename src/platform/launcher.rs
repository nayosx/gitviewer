use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::i18n::{self, t};

#[cfg(windows)]
pub(super) const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(target_os = "macos")]
pub(crate) fn apply_macos_path(cmd: &mut Command) {
    let cur = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    for extra in ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"] {
        if !cur.split(':').any(|p| p == extra) {
            parts.push(extra.to_string());
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let local_bin = format!("{home}/.local/bin");
        if !cur.split(':').any(|p| p == local_bin) {
            parts.push(local_bin);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    if !parts.is_empty() {
        cmd.env("PATH", parts.join(":"));
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn apply_macos_path(_cmd: &mut Command) {}

pub fn open_in_explorer(target_path: &str) {
    #[cfg(windows)]
    {
        let p = Path::new(target_path);
        if p.is_file() {
            let _ = Command::new("explorer")
                .arg(format!("/select,{target_path}"))
                .spawn();
        } else {
            let _ = Command::new("explorer").arg(target_path).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let p = Path::new(target_path);
        if p.is_file() {
            let _ = Command::new("open").arg("-R").arg(target_path).spawn();
        } else {
            let _ = Command::new("open").arg(target_path).spawn();
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let p = Path::new(target_path);
        let dir_to_open = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        let _ = Command::new("xdg-open").arg(dir_to_open).spawn();
    }
}

fn split_command_args(args_template: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;

    for ch in args_template.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                current.push(ch);
                has_token = true;
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has_token = true;
            }
            None if ch.is_whitespace() => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            None => {
                current.push(ch);
                has_token = true;
            }
        }
    }
    if has_token {
        tokens.push(current);
    }
    tokens
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn parse_editor_args(args_template: &str, target_path: &str) -> Vec<String> {
    let mut tokens = split_command_args(args_template);
    let mut replaced = false;
    for tok in &mut tokens {
        if tok.contains("{path}") {
            *tok = tok.replace("{path}", target_path);
            replaced = true;
        }
    }
    if !replaced {
        tokens.push(target_path.to_string());
    }
    tokens
}

pub(super) fn parse_terminal_args(args_template: &str, target_path: &str) -> Vec<String> {
    let mut tokens = split_command_args(args_template);
    for tok in &mut tokens {
        if tok.contains("{path}") {
            *tok = tok.replace("{path}", target_path);
        }
    }
    tokens
}

pub(super) fn resolve_command_path(command: &str) -> Option<String> {
    let trimmed = command.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed).is_file() {
        return Some(trimmed.to_string());
    }

    #[cfg(windows)]
    {
        let mut cmd = Command::new("where.exe");
        cmd.arg(trimmed);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let candidates: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if let Some(exe) = candidates
            .iter()
            .find(|c| c.to_ascii_lowercase().ends_with(".exe"))
        {
            return Some((*exe).to_string());
        }
        if let Some(script) = candidates.iter().find(|c| {
            let low = c.to_ascii_lowercase();
            low.ends_with(".cmd") || low.ends_with(".bat")
        }) {
            return Some((*script).to_string());
        }
        candidates.first().map(|s| (*s).to_string())
    }

    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("which");
        apply_macos_path(&mut cmd);
        if let Ok(out) = cmd.arg(trimmed).output() {
            if out.status.success() {
                if let Some(found) = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                {
                    return Some(found.to_string());
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
                let candidate = Path::new(dir).join(trimmed);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
            if let Ok(home) = std::env::var("HOME") {
                let candidate = Path::new(&home).join(".local").join("bin").join(trimmed);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
            let bundle_cli = match trimmed {
                "code" => {
                    Some("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code")
                }
                "cursor" => Some("/Applications/Cursor.app/Contents/Resources/app/bin/cursor"),
                "subl" => Some("/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl"),
                "zed" => Some("/Applications/Zed.app/Contents/MacOS/cli"),
                _ => None,
            };
            if let Some(path) = bundle_cli {
                if Path::new(path).is_file() {
                    return Some(path.to_string());
                }
            }
        }

        None
    }
}

pub fn check_editor_available(command: &str) -> bool {
    resolve_command_path(command).is_some()
}

pub fn open_in_editor(command: &str, args_template: &str, target_path: &str) -> Result<(), String> {
    let resolved = resolve_command_path(command).ok_or_else(|| {
        if i18n::is_es() {
            format!("No se encontró el editor '{command}' en el sistema.")
        } else {
            format!("Editor '{command}' was not found on the system.")
        }
    })?;
    let args = parse_editor_args(args_template, target_path);

    #[cfg(windows)]
    {
        let low = resolved.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/C").arg(&resolved).args(&args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn().map_err(|e| {
                format!(
                    "{}: {e}",
                    t("No se pudo abrir el editor", "Could not open editor")
                )
            })?;
        } else {
            let mut cmd = Command::new(&resolved);
            cmd.args(&args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn().map_err(|e| {
                format!(
                    "{}: {e}",
                    t("No se pudo abrir el editor", "Could not open editor")
                )
            })?;
        }
    }

    #[cfg(not(windows))]
    {
        Command::new(&resolved).args(&args).spawn().map_err(|e| {
            format!(
                "{}: {e}",
                t("No se pudo abrir el editor", "Could not open editor")
            )
        })?;
    }

    Ok(())
}

/// Hides the macOS application (`[[NSApplication sharedApplication] hide:nil]`) so
/// closing the window keeps the app active in the Dock until explicitly quit (`Cmd+Q`).
#[cfg(target_os = "macos")]
pub(crate) fn hide_macos_app() {
    use std::ffi::{c_char, c_void};

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe {
        let cls = objc_getClass(c"NSApplication".as_ptr());
        if cls.is_null() {
            return;
        }
        let shared_sel = sel_registerName(c"sharedApplication".as_ptr());
        let hide_sel = sel_registerName(c"hide:".as_ptr());
        if shared_sel.is_null() || hide_sel.is_null() {
            return;
        }
        let msg_shared: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let app = msg_shared(cls, shared_sel);
        if app.is_null() {
            return;
        }
        let msg_hide: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg_hide(app, hide_sel, std::ptr::null_mut());
    }
}
