use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorPreset {
    None,
    VsCode,
    Cursor,
    Zed,
    Sublime,
    Custom,
}

impl EditorPreset {
    pub const ALL: [EditorPreset; 6] = [
        EditorPreset::None,
        EditorPreset::VsCode,
        EditorPreset::Cursor,
        EditorPreset::Zed,
        EditorPreset::Sublime,
        EditorPreset::Custom,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            EditorPreset::None => "none",
            EditorPreset::VsCode => "vscode",
            EditorPreset::Cursor => "cursor",
            EditorPreset::Zed => "zed",
            EditorPreset::Sublime => "sublime",
            EditorPreset::Custom => "custom",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "vscode" => EditorPreset::VsCode,
            "cursor" => EditorPreset::Cursor,
            "zed" => EditorPreset::Zed,
            "sublime" => EditorPreset::Sublime,
            "custom" => EditorPreset::Custom,
            _ => EditorPreset::None,
        }
    }

    pub fn default_command(&self) -> &'static str {
        match self {
            EditorPreset::None => "",
            EditorPreset::VsCode => "code",
            EditorPreset::Cursor => "cursor",
            EditorPreset::Zed => "zed",
            EditorPreset::Sublime => "subl",
            EditorPreset::Custom => "",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            EditorPreset::None => "Ninguno (ocultar botón)",
            EditorPreset::VsCode => "VS Code",
            EditorPreset::Cursor => "Cursor",
            EditorPreset::Zed => "Zed",
            EditorPreset::Sublime => "Sublime Text",
            EditorPreset::Custom => "Personalizado",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalPreset {
    Auto,
    WindowsTerminal,
    PowerShell,
    Cmd,
    GitBash,
    MacTerminal,
    ITerm,
    GnomeTerminal,
    Konsole,
    XfceTerminal,
    Kitty,
    Alacritty,
    Custom,
    None,
}

impl TerminalPreset {
    #[cfg(test)]
    pub const ALL: [TerminalPreset; 14] = [
        TerminalPreset::Auto,
        TerminalPreset::WindowsTerminal,
        TerminalPreset::PowerShell,
        TerminalPreset::Cmd,
        TerminalPreset::GitBash,
        TerminalPreset::MacTerminal,
        TerminalPreset::ITerm,
        TerminalPreset::GnomeTerminal,
        TerminalPreset::Konsole,
        TerminalPreset::XfceTerminal,
        TerminalPreset::Kitty,
        TerminalPreset::Alacritty,
        TerminalPreset::Custom,
        TerminalPreset::None,
    ];

    pub fn available_for_os() -> &'static [TerminalPreset] {
        #[cfg(target_os = "windows")]
        {
            &[
                TerminalPreset::Auto,
                TerminalPreset::WindowsTerminal,
                TerminalPreset::PowerShell,
                TerminalPreset::Cmd,
                TerminalPreset::GitBash,
                TerminalPreset::Custom,
                TerminalPreset::None,
            ]
        }
        #[cfg(target_os = "macos")]
        {
            &[
                TerminalPreset::Auto,
                TerminalPreset::MacTerminal,
                TerminalPreset::ITerm,
                TerminalPreset::Kitty,
                TerminalPreset::Alacritty,
                TerminalPreset::Custom,
                TerminalPreset::None,
            ]
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            &[
                TerminalPreset::Auto,
                TerminalPreset::GnomeTerminal,
                TerminalPreset::Konsole,
                TerminalPreset::XfceTerminal,
                TerminalPreset::Kitty,
                TerminalPreset::Alacritty,
                TerminalPreset::Custom,
                TerminalPreset::None,
            ]
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            TerminalPreset::Auto => "auto",
            TerminalPreset::WindowsTerminal => "wt",
            TerminalPreset::PowerShell => "powershell",
            TerminalPreset::Cmd => "cmd",
            TerminalPreset::GitBash => "git_bash",
            TerminalPreset::MacTerminal => "mac_terminal",
            TerminalPreset::ITerm => "iterm",
            TerminalPreset::GnomeTerminal => "gnome_terminal",
            TerminalPreset::Konsole => "konsole",
            TerminalPreset::XfceTerminal => "xfce_terminal",
            TerminalPreset::Kitty => "kitty",
            TerminalPreset::Alacritty => "alacritty",
            TerminalPreset::Custom => "custom",
            TerminalPreset::None => "none",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => TerminalPreset::Auto,
            "wt" => TerminalPreset::WindowsTerminal,
            "powershell" => TerminalPreset::PowerShell,
            "cmd" => TerminalPreset::Cmd,
            "git_bash" => TerminalPreset::GitBash,
            "mac_terminal" => TerminalPreset::MacTerminal,
            "iterm" => TerminalPreset::ITerm,
            "gnome_terminal" => TerminalPreset::GnomeTerminal,
            "konsole" => TerminalPreset::Konsole,
            "xfce_terminal" => TerminalPreset::XfceTerminal,
            "kitty" => TerminalPreset::Kitty,
            "alacritty" => TerminalPreset::Alacritty,
            "custom" => TerminalPreset::Custom,
            "none" => TerminalPreset::None,
            _ => TerminalPreset::Auto,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            TerminalPreset::Auto => "Automática (terminal del sistema)",
            TerminalPreset::WindowsTerminal => "Windows Terminal",
            TerminalPreset::PowerShell => "PowerShell",
            TerminalPreset::Cmd => "Símbolo del sistema (cmd)",
            TerminalPreset::GitBash => "Git Bash",
            TerminalPreset::MacTerminal => "Terminal (macOS)",
            TerminalPreset::ITerm => "iTerm2",
            TerminalPreset::GnomeTerminal => "GNOME Terminal",
            TerminalPreset::Konsole => "Konsole",
            TerminalPreset::XfceTerminal => "XFCE Terminal",
            TerminalPreset::Kitty => "Kitty",
            TerminalPreset::Alacritty => "Alacritty",
            TerminalPreset::Custom => "Personalizada",
            TerminalPreset::None => "Ninguna (ocultar botón)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];

    pub fn as_str(&self) -> &'static str {
        match self {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
    }

    pub fn from_str(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("light") {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ThemeMode::Dark => "Oscuro",
            ThemeMode::Light => "Claro",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffViewMode {
    SideBySide,
    Unified,
    Auto,
}

impl DiffViewMode {
    pub const ALL: [DiffViewMode; 3] = [
        DiffViewMode::Auto,
        DiffViewMode::SideBySide,
        DiffViewMode::Unified,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            DiffViewMode::SideBySide => "side_by_side",
            DiffViewMode::Unified => "unified",
            DiffViewMode::Auto => "auto",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => DiffViewMode::Auto,
            "unified" => DiffViewMode::Unified,
            _ => DiffViewMode::SideBySide,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            DiffViewMode::Auto => "Automático (Unificado en laptop)",
            DiffViewMode::SideBySide => "Lado a lado",
            DiffViewMode::Unified => "Unificado (1 columna)",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            DiffViewMode::Auto => "Auto",
            DiffViewMode::SideBySide => "Lado a lado",
            DiffViewMode::Unified => "Unificado",
        }
    }

    pub fn resolve_unified(self, available_width: f32) -> bool {
        match self {
            DiffViewMode::Unified => true,
            DiffViewMode::SideBySide => false,
            DiffViewMode::Auto => available_width < 920.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarDensity {
    Auto,
    Full,
    Compact,
}

impl ToolbarDensity {
    pub const ALL: [ToolbarDensity; 3] = [
        ToolbarDensity::Auto,
        ToolbarDensity::Full,
        ToolbarDensity::Compact,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ToolbarDensity::Auto => "auto",
            ToolbarDensity::Full => "full",
            ToolbarDensity::Compact => "compact",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" => ToolbarDensity::Full,
            "compact" => ToolbarDensity::Compact,
            _ => ToolbarDensity::Auto,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ToolbarDensity::Auto => "Automático (según ancho)",
            ToolbarDensity::Full => "Completo (iconos y texto)",
            ToolbarDensity::Compact => "Compacto (solo iconos)",
        }
    }

    pub fn resolve_compact_topbar(self, available_width: f32) -> bool {
        match self {
            ToolbarDensity::Auto => available_width < 1080.0,
            ToolbarDensity::Full => false,
            ToolbarDensity::Compact => true,
        }
    }

    pub fn resolve_compact_toolbar(self, available_width: f32) -> bool {
        match self {
            ToolbarDensity::Auto => available_width < 880.0,
            ToolbarDensity::Full => false,
            ToolbarDensity::Compact => true,
        }
    }

    pub fn resolve_compact_cards(self, available_width: f32) -> bool {
        match self {
            ToolbarDensity::Auto => available_width < 820.0,
            ToolbarDensity::Full => false,
            ToolbarDensity::Compact => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl ToastPosition {
    pub const ALL: [ToastPosition; 6] = [
        ToastPosition::BottomRight,
        ToastPosition::BottomCenter,
        ToastPosition::BottomLeft,
        ToastPosition::TopRight,
        ToastPosition::TopCenter,
        ToastPosition::TopLeft,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ToastPosition::TopLeft => "top_left",
            ToastPosition::TopCenter => "top_center",
            ToastPosition::TopRight => "top_right",
            ToastPosition::BottomLeft => "bottom_left",
            ToastPosition::BottomCenter => "bottom_center",
            ToastPosition::BottomRight => "bottom_right",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "top_left" => ToastPosition::TopLeft,
            "top_center" => ToastPosition::TopCenter,
            "top_right" => ToastPosition::TopRight,
            "bottom_left" => ToastPosition::BottomLeft,
            "bottom_center" => ToastPosition::BottomCenter,
            _ => ToastPosition::BottomRight,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ToastPosition::BottomRight => "Inferior derecha (Predeterminado)",
            ToastPosition::BottomCenter => "Inferior centro",
            ToastPosition::BottomLeft => "Inferior izquierda",
            ToastPosition::TopRight => "Superior derecha",
            ToastPosition::TopCenter => "Superior centro",
            ToastPosition::TopLeft => "Superior izquierda",
        }
    }
}

pub const UI_SCALE_PRESETS: [u16; 7] = [85, 90, 100, 110, 125, 150, 200];

pub fn normalize_ui_scale_percent(percent: u16) -> u16 {
    UI_SCALE_PRESETS
        .iter()
        .copied()
        .min_by_key(|&p| p.abs_diff(percent))
        .unwrap_or(100)
}

pub fn step_ui_scale_percent(current: u16, delta: i32) -> u16 {
    let norm = normalize_ui_scale_percent(current);
    let idx = UI_SCALE_PRESETS
        .iter()
        .position(|&p| p == norm)
        .unwrap_or(2) as isize;
    let next_idx = (idx + delta as isize).clamp(0, (UI_SCALE_PRESETS.len() - 1) as isize) as usize;
    UI_SCALE_PRESETS[next_idx]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub diff_page_size: usize,
    pub log_page_size: usize,
    pub ignore_whitespace: bool,
    pub word_wrap: bool,
    pub auto_refresh: bool,
    pub show_staged_feature: bool,
    pub enable_remote_branch_actions: bool,
    pub remember_session: bool,
    pub last_opened_project_id: Option<i64>,
    pub theme: ThemeMode,
    pub ui_scale_percent: u16,
    pub diff_view_mode: DiffViewMode,
    pub toolbar_density: ToolbarDensity,
    pub toast_position: ToastPosition,
    pub toast_color: String,
    pub sidebar_collapsed: bool,
    pub staged_files_collapsed: bool,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub window_maximized: bool,
    pub editor_preset: EditorPreset,
    pub editor_custom_name: String,
    pub editor_custom_command: String,
    pub editor_custom_args: String,
    pub terminal_preset: TerminalPreset,
    pub terminal_custom_command: String,
    pub terminal_custom_args: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            diff_page_size: 10,
            log_page_size: 10,
            ignore_whitespace: false,
            word_wrap: true,
            auto_refresh: true,
            show_staged_feature: false,
            enable_remote_branch_actions: true,
            remember_session: true,
            last_opened_project_id: None,
            theme: ThemeMode::Dark,
            ui_scale_percent: 100,
            diff_view_mode: DiffViewMode::SideBySide,
            toolbar_density: ToolbarDensity::Auto,
            toast_position: ToastPosition::BottomRight,
            toast_color: String::new(),
            sidebar_collapsed: false,
            staged_files_collapsed: false,
            window_width: None,
            window_height: None,
            window_maximized: true,
            editor_preset: EditorPreset::None,
            editor_custom_name: String::new(),
            editor_custom_command: String::new(),
            editor_custom_args: "{path}".to_string(),
            terminal_preset: TerminalPreset::Auto,
            terminal_custom_command: String::new(),
            terminal_custom_args: String::new(),
        }
    }
}

impl AppSettings {
    /// Returns `true` when the topbar terminal button should be shown for the active project.
    pub fn has_terminal_button(&self) -> bool {
        match self.terminal_preset {
            TerminalPreset::None => false,
            TerminalPreset::Custom => !self.terminal_custom_command.trim().is_empty(),
            _ => true,
        }
    }
    /// Returns `(display_name, command, args_template)` when an external editor is active.
    pub fn resolved_editor(&self) -> Option<(String, String, String)> {
        match self.editor_preset {
            EditorPreset::None => None,
            EditorPreset::Custom => {
                let cmd = self.editor_custom_command.trim();
                if cmd.is_empty() {
                    return None;
                }
                let name = if self.editor_custom_name.trim().is_empty() {
                    "Editor".to_string()
                } else {
                    self.editor_custom_name.trim().to_string()
                };
                let args = if self.editor_custom_args.trim().is_empty() {
                    "{path}".to_string()
                } else {
                    self.editor_custom_args.trim().to_string()
                };
                Some((name, cmd.to_string(), args))
            }
            preset => {
                let cmd = preset.default_command();
                if cmd.is_empty() {
                    None
                } else {
                    Some((
                        preset.label().to_string(),
                        cmd.to_string(),
                        "{path}".to_string(),
                    ))
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub alias: String,
    pub tag: String,
    pub color: String,
    pub is_favorite: bool,
    pub added_at: i64,
    pub last_opened_at: Option<i64>,
}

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

fn current_unix_secs() -> i64 {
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

fn db_file_path() -> PathBuf {
    app_data_dir().join("git_diff_ui.sqlite")
}

fn legacy_config_file_path() -> PathBuf {
    app_data_dir().join("config.txt")
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open() -> Result<Self, String> {
        let path = db_file_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("No se pudo crear la carpeta de datos: {e}"))?;
        }
        let conn = Connection::open(&path)
            .map_err(|e| format!("No se pudo abrir la base de datos SQLite: {e}"))?;
        let db = Self { conn };
        db.init_schema()?;
        db.migrate_legacy_config(&legacy_config_file_path())?;
        Ok(db)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("No se pudo crear SQLite en memoria: {e}"))?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS projects (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT UNIQUE NOT NULL,
                    name TEXT NOT NULL,
                    alias TEXT NOT NULL DEFAULT '',
                    tag TEXT NOT NULL DEFAULT '',
                    color TEXT NOT NULL DEFAULT '',
                    is_favorite INTEGER NOT NULL DEFAULT 0,
                    added_at INTEGER NOT NULL,
                    last_opened_at INTEGER
                );
                ",
            )
            .map_err(|e| format!("Error inicializando esquema SQLite: {e}"))
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(|e| format!("Error guardando configuración '{key}': {e}"))?;
        Ok(())
    }

    fn get_setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn load_settings(&self) -> AppSettings {
        let mut s = AppSettings::default();
        let Ok(mut stmt) = self.conn.prepare("SELECT key, value FROM settings") else {
            return s;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) else {
            return s;
        };

        for row in rows.flatten() {
            let (key, val) = row;
            match key.as_str() {
                "diff_page_size" => {
                    if let Ok(v) = val.parse::<usize>() {
                        s.diff_page_size = v.clamp(1, 200);
                    }
                }
                "log_page_size" => {
                    if let Ok(v) = val.parse::<usize>() {
                        s.log_page_size = v.clamp(1, 100);
                    }
                }
                "ignore_whitespace" => s.ignore_whitespace = val == "true",
                "word_wrap" => s.word_wrap = val != "false",
                "auto_refresh" => s.auto_refresh = val != "false",
                "remember_session" => s.remember_session = val != "false",
                "show_staged_feature" => s.show_staged_feature = val == "true",
                "enable_remote_branch_actions" => {
                    s.enable_remote_branch_actions = val != "false";
                }
                "last_opened_project_id" => {
                    s.last_opened_project_id = val.trim().parse::<i64>().ok();
                }
                "theme" => {
                    s.theme = ThemeMode::from_str(&val);
                }
                "ui_scale_percent" => {
                    if let Ok(v) = val.trim().parse::<u16>() {
                        s.ui_scale_percent = normalize_ui_scale_percent(v);
                    }
                }
                "diff_view_mode" => {
                    s.diff_view_mode = DiffViewMode::from_str(&val);
                }
                "toolbar_density" => {
                    s.toolbar_density = ToolbarDensity::from_str(&val);
                }
                "toast_position" => {
                    s.toast_position = ToastPosition::from_str(&val);
                }
                "toast_color" => {
                    s.toast_color = val.trim().to_string();
                }
                "sidebar_collapsed" => s.sidebar_collapsed = val == "true",
                "staged_files_collapsed" => s.staged_files_collapsed = val == "true",
                "window_width" => {
                    s.window_width = val
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|&v| (800..=7680).contains(&v));
                }
                "window_height" => {
                    s.window_height = val
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|&v| (560..=4320).contains(&v));
                }
                "window_maximized" => s.window_maximized = val != "false",
                "editor_preset" => {
                    s.editor_preset = EditorPreset::from_str(&val);
                }
                "editor_custom_name" => s.editor_custom_name = val,
                "editor_custom_command" => s.editor_custom_command = val,
                "editor_custom_args" => {
                    if !val.trim().is_empty() {
                        s.editor_custom_args = val;
                    }
                }
                "terminal_preset" => {
                    s.terminal_preset = TerminalPreset::from_str(&val);
                }
                "terminal_custom_command" => s.terminal_custom_command = val,
                "terminal_custom_args" => s.terminal_custom_args = val,
                _ => {}
            }
        }
        s
    }

    pub fn save_settings(&self, s: &AppSettings) -> Result<(), String> {
        let page_size = s.diff_page_size.clamp(1, 200);
        let log_page_size = s.log_page_size.clamp(1, 100);
        let last_id = s
            .last_opened_project_id
            .map(|id| id.to_string())
            .unwrap_or_default();
        let args = if s.editor_custom_args.trim().is_empty() {
            "{path}"
        } else {
            s.editor_custom_args.trim()
        };

        let pairs: [(&str, String); 27] = [
            ("diff_page_size", page_size.to_string()),
            ("log_page_size", log_page_size.to_string()),
            ("ignore_whitespace", s.ignore_whitespace.to_string()),
            ("word_wrap", s.word_wrap.to_string()),
            ("auto_refresh", s.auto_refresh.to_string()),
            ("show_staged_feature", s.show_staged_feature.to_string()),
            (
                "enable_remote_branch_actions",
                s.enable_remote_branch_actions.to_string(),
            ),
            ("remember_session", s.remember_session.to_string()),
            ("last_opened_project_id", last_id),
            ("theme", s.theme.as_str().to_string()),
            (
                "ui_scale_percent",
                normalize_ui_scale_percent(s.ui_scale_percent).to_string(),
            ),
            ("diff_view_mode", s.diff_view_mode.as_str().to_string()),
            ("toolbar_density", s.toolbar_density.as_str().to_string()),
            ("toast_position", s.toast_position.as_str().to_string()),
            ("toast_color", s.toast_color.trim().to_string()),
            ("sidebar_collapsed", s.sidebar_collapsed.to_string()),
            (
                "staged_files_collapsed",
                s.staged_files_collapsed.to_string(),
            ),
            (
                "window_width",
                s.window_width.map(|w| w.to_string()).unwrap_or_default(),
            ),
            (
                "window_height",
                s.window_height.map(|h| h.to_string()).unwrap_or_default(),
            ),
            ("window_maximized", s.window_maximized.to_string()),
            ("editor_preset", s.editor_preset.as_str().to_string()),
            (
                "editor_custom_name",
                s.editor_custom_name.trim().to_string(),
            ),
            (
                "editor_custom_command",
                s.editor_custom_command.trim().to_string(),
            ),
            ("editor_custom_args", args.to_string()),
            ("terminal_preset", s.terminal_preset.as_str().to_string()),
            (
                "terminal_custom_command",
                s.terminal_custom_command.trim().to_string(),
            ),
            (
                "terminal_custom_args",
                s.terminal_custom_args.trim().to_string(),
            ),
        ];

        for (k, v) in pairs {
            self.set_setting(k, &v)?;
        }
        Ok(())
    }

    pub fn save_window_geometry(&self, size: Option<[f32; 2]>, maximized: bool) -> Result<(), String> {
        self.set_setting("window_maximized", &maximized.to_string())?;
        if let Some([w, h]) = size {
            let cw = (w.round() as u32).clamp(800, 7680);
            let ch = (h.round() as u32).clamp(560, 4320);
            self.set_setting("window_width", &cw.to_string())?;
            self.set_setting("window_height", &ch.to_string())?;
        }
        Ok(())
    }

    pub fn list_projects(&self) -> Vec<ProjectRecord> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, path, name, alias, tag, color, is_favorite, added_at, last_opened_at
             FROM projects
             ORDER BY is_favorite DESC,
                      COALESCE(last_opened_at, added_at) DESC,
                      LOWER(COALESCE(NULLIF(alias, ''), name)) ASC",
        ) else {
            return Vec::new();
        };

        let Ok(rows) = stmt.query_map([], map_project_row) else {
            return Vec::new();
        };

        rows.flatten().collect()
    }

    pub fn find_project_by_path(&self, path: &str) -> Option<ProjectRecord> {
        self.list_projects()
            .into_iter()
            .find(|p| paths_equal(&p.path, path))
    }

    pub fn add_project(
        &self,
        path: &str,
        name: &str,
        alias: &str,
        tag: &str,
        color: &str,
    ) -> Result<ProjectRecord, String> {
        let norm_path = normalize_path(path);
        if norm_path.is_empty() {
            return Err("La ruta del proyecto está vacía.".to_string());
        }
        if self.find_project_by_path(&norm_path).is_some() {
            return Err("Este proyecto ya se encuentra agregado.".to_string());
        }

        let clean_name = name.trim();
        let clean_alias = alias.trim();
        let clean_tag = tag.trim();
        let clean_color = color.trim();
        let now = current_unix_secs();

        self.conn
            .execute(
                "INSERT INTO projects (path, name, alias, tag, color, is_favorite, added_at, last_opened_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, NULL)",
                params![norm_path, clean_name, clean_alias, clean_tag, clean_color, now],
            )
            .map_err(|e| format!("No se pudo agregar el proyecto: {e}"))?;

        let id = self.conn.last_insert_rowid();
        Ok(ProjectRecord {
            id,
            path: norm_path,
            name: clean_name.to_string(),
            alias: clean_alias.to_string(),
            tag: clean_tag.to_string(),
            color: clean_color.to_string(),
            is_favorite: false,
            added_at: now,
            last_opened_at: None,
        })
    }

    pub fn update_project_metadata(
        &self,
        id: i64,
        alias: &str,
        tag: &str,
        color: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE projects SET alias = ?1, tag = ?2, color = ?3 WHERE id = ?4",
                params![alias.trim(), tag.trim(), color.trim(), id],
            )
            .map_err(|e| format!("No se pudo actualizar el proyecto: {e}"))?;
        Ok(())
    }

    pub fn update_project_path(
        &self,
        id: i64,
        new_path: &str,
        new_name: &str,
    ) -> Result<(), String> {
        let norm_path = normalize_path(new_path);
        if norm_path.is_empty() {
            return Err("La ruta del proyecto está vacía.".to_string());
        }
        if let Some(existing) = self.find_project_by_path(&norm_path) {
            if existing.id != id {
                return Err("Ya existe otro proyecto registrado en esa ubicación.".to_string());
            }
        }
        self.conn
            .execute(
                "UPDATE projects SET path = ?1, name = ?2 WHERE id = ?3",
                params![norm_path, new_name.trim(), id],
            )
            .map_err(|e| format!("No se pudo reubicar el proyecto: {e}"))?;
        Ok(())
    }

    pub fn toggle_favorite(&self, id: i64) -> Result<bool, String> {
        let current: i64 = self
            .conn
            .query_row(
                "SELECT is_favorite FROM projects WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(|e| format!("No se encontró el proyecto: {e}"))?;
        let next = if current == 0 { 1 } else { 0 };
        self.conn
            .execute(
                "UPDATE projects SET is_favorite = ?1 WHERE id = ?2",
                params![next, id],
            )
            .map_err(|e| format!("No se pudo cambiar favorito: {e}"))?;
        Ok(next != 0)
    }

    pub fn mark_project_opened(&self, id: i64) -> Result<(), String> {
        let now = current_unix_secs();
        self.conn
            .execute(
                "UPDATE projects SET last_opened_at = ?1 WHERE id = ?2",
                params![now, id],
            )
            .map_err(|e| format!("No se pudo registrar apertura del proyecto: {e}"))?;
        self.set_setting("last_opened_project_id", &id.to_string())
    }

    pub fn delete_project(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map_err(|e| format!("No se pudo quitar el proyecto: {e}"))?;

        if let Some(last_id) = self.get_setting("last_opened_project_id") {
            if last_id.trim().parse::<i64>().ok() == Some(id) {
                self.set_setting("last_opened_project_id", "")?;
            }
        }
        Ok(())
    }

    fn migrate_legacy_config(&self, config_path: &Path) -> Result<(), String> {
        if self.get_setting("migrated_from_txt").as_deref() == Some("true") {
            return Ok(());
        }
        let project_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
            .unwrap_or(0);

        if project_count > 0 || !config_path.is_file() {
            self.set_setting("migrated_from_txt", "true")?;
            return Ok(());
        }

        let Ok(content) = fs::read_to_string(config_path) else {
            self.set_setting("migrated_from_txt", "true")?;
            return Ok(());
        };

        let mut settings = self.load_settings();
        let mut recent_repos: Vec<String> = Vec::new();
        let mut favorite_repos: HashSet<String> = HashSet::new();
        let mut metadata: HashMap<String, (String, String, String)> = HashMap::new();

        for line in content.lines() {
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let val = val.trim();
            match key.trim() {
                "diff_page_size" => {
                    if let Ok(v) = val.parse::<usize>() {
                        settings.diff_page_size = v.clamp(1, 200);
                    }
                }
                "ignore_whitespace" => settings.ignore_whitespace = val == "true",
                "word_wrap" => settings.word_wrap = val != "false",
                "auto_refresh" => settings.auto_refresh = val != "false",
                "recent_repo" => {
                    if !val.is_empty() && !recent_repos.contains(&val.to_string()) {
                        recent_repos.push(val.to_string());
                    }
                }
                "favorite_repo" => {
                    if !val.is_empty() {
                        favorite_repos.insert(normalize_path(val));
                    }
                }
                "repo_meta" => {
                    let parts = split_escaped_pipes(val);
                    if parts.len() == 4 && !parts[0].is_empty() {
                        metadata.insert(
                            normalize_path(&parts[0]),
                            (parts[1].clone(), parts[2].clone(), parts[3].clone()),
                        );
                    }
                }
                _ => {}
            }
        }

        let _ = self.save_settings(&settings);

        let mut candidate_paths: Vec<String> = Vec::new();
        for p in recent_repos {
            let norm = normalize_path(&p);
            if !norm.is_empty() && !candidate_paths.iter().any(|x| paths_equal(x, &norm)) {
                candidate_paths.push(norm);
            }
        }
        for fav in &favorite_repos {
            if !fav.is_empty() && !candidate_paths.iter().any(|x| paths_equal(x, fav)) {
                candidate_paths.push(fav.clone());
            }
        }
        for path in metadata.keys() {
            if !path.is_empty() && !candidate_paths.iter().any(|x| paths_equal(x, path)) {
                candidate_paths.push(path.clone());
            }
        }

        for path in candidate_paths {
            if !Path::new(&path).join(".git").exists() {
                continue;
            }
            let name = Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let (alias, tag, color) = metadata
                .iter()
                .find(|(k, _)| paths_equal(k, &path))
                .map(|(_, v)| v.clone())
                .unwrap_or_default();

            if let Ok(rec) = self.add_project(&path, &name, &alias, &tag, &color) {
                if favorite_repos.iter().any(|f| paths_equal(f, &path)) {
                    let _ = self.toggle_favorite(rec.id);
                }
            }
        }

        self.set_setting("migrated_from_txt", "true")?;
        Ok(())
    }
}

fn map_project_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    Ok(ProjectRecord {
        id: row.get(0)?,
        path: row.get(1)?,
        name: row.get(2)?,
        alias: row.get(3)?,
        tag: row.get(4)?,
        color: row.get(5)?,
        is_favorite: row.get::<_, i64>(6)? != 0,
        added_at: row.get(7)?,
        last_opened_at: row.get(8)?,
    })
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('p') => out.push('|'),
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn split_escaped_pipes(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push('\\');
                cur.push(next);
            }
        } else if c == '|' {
            parts.push(unescape_field(&cur));
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    parts.push(unescape_field(&cur));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_values() {
        let db = Database::open_in_memory().expect("open_in_memory");
        let s = db.load_settings();
        assert!(s.remember_session);
        assert_eq!(s.editor_preset, EditorPreset::None);
        assert!(s.resolved_editor().is_none());
        assert_eq!(s.terminal_preset, TerminalPreset::Auto);
        assert!(s.has_terminal_button());
        assert_eq!(s.diff_page_size, 10);
        assert_eq!(s.log_page_size, 10);
        assert_eq!(s.theme, ThemeMode::Dark);
        assert_eq!(s.ui_scale_percent, 100);
        assert_eq!(s.diff_view_mode, DiffViewMode::SideBySide);
        assert_eq!(s.toolbar_density, ToolbarDensity::Auto);
        assert_eq!(s.toast_position, ToastPosition::BottomRight);
        assert_eq!(s.toast_color, "");
        assert!(!s.sidebar_collapsed);
        assert!(!s.staged_files_collapsed);
        assert_eq!(s.window_width, None);
        assert_eq!(s.window_height, None);
        assert!(s.window_maximized);
        assert!(s.word_wrap);
        assert!(s.auto_refresh);
        assert!(!s.show_staged_feature);
        assert!(s.enable_remote_branch_actions);
        assert_eq!(s.last_opened_project_id, None);
    }

    #[test]
    fn ui_scale_normalization_and_stepping() {
        assert_eq!(normalize_ui_scale_percent(80), 85);
        assert_eq!(normalize_ui_scale_percent(88), 90);
        assert_eq!(normalize_ui_scale_percent(100), 100);
        assert_eq!(normalize_ui_scale_percent(120), 125);
        assert_eq!(normalize_ui_scale_percent(250), 200);

        assert_eq!(step_ui_scale_percent(100, -1), 90);
        assert_eq!(step_ui_scale_percent(90, -1), 85);
        assert_eq!(step_ui_scale_percent(85, -1), 85);
        assert_eq!(step_ui_scale_percent(100, 1), 110);
        assert_eq!(step_ui_scale_percent(150, 1), 200);
        assert_eq!(step_ui_scale_percent(200, 1), 200);
    }

    #[test]
    fn diff_view_mode_and_window_geometry_persistence() {
        assert_eq!(DiffViewMode::from_str("auto"), DiffViewMode::Auto);
        assert_eq!(DiffViewMode::from_str("unified"), DiffViewMode::Unified);
        assert_eq!(DiffViewMode::from_str("other"), DiffViewMode::SideBySide);
        assert!(DiffViewMode::Auto.resolve_unified(860.0));
        assert!(!DiffViewMode::Auto.resolve_unified(1024.0));
        assert!(DiffViewMode::Unified.resolve_unified(1400.0));
        assert!(!DiffViewMode::SideBySide.resolve_unified(700.0));

        assert_eq!(ToolbarDensity::from_str("full"), ToolbarDensity::Full);
        assert_eq!(ToolbarDensity::from_str("compact"), ToolbarDensity::Compact);
        assert_eq!(ToolbarDensity::from_str("other"), ToolbarDensity::Auto);
        assert!(ToolbarDensity::Auto.resolve_compact_topbar(900.0));
        assert!(!ToolbarDensity::Auto.resolve_compact_topbar(1200.0));
        assert!(ToolbarDensity::Auto.resolve_compact_toolbar(800.0));
        assert!(!ToolbarDensity::Auto.resolve_compact_toolbar(960.0));
        assert!(ToolbarDensity::Auto.resolve_compact_cards(760.0));
        assert!(!ToolbarDensity::Auto.resolve_compact_cards(900.0));
        assert!(ToolbarDensity::Compact.resolve_compact_topbar(1600.0));
        assert!(!ToolbarDensity::Full.resolve_compact_cards(600.0));

        for pos in ToastPosition::ALL {
            assert_eq!(ToastPosition::from_str(pos.as_str()), pos);
        }
        assert_eq!(ToastPosition::from_str("unknown"), ToastPosition::BottomRight);

        let db = Database::open_in_memory().expect("open_in_memory");
        db.save_window_geometry(Some([1280.4, 720.6]), true)
            .expect("save geometry");
        let loaded = db.load_settings();
        assert_eq!(loaded.window_width, Some(1280));
        assert_eq!(loaded.window_height, Some(721));
        assert!(loaded.window_maximized);
    }

    #[test]
    fn settings_roundtrip_editor_and_session() {
        let db = Database::open_in_memory().expect("open_in_memory");
        let mut s = db.load_settings();
        s.remember_session = false;
        s.diff_page_size = 25;
        s.log_page_size = 30;
        s.ignore_whitespace = true;
        s.word_wrap = false;
        s.auto_refresh = false;
        s.show_staged_feature = true;
        s.enable_remote_branch_actions = false;
        s.theme = ThemeMode::Light;
        s.ui_scale_percent = 125;
        s.diff_view_mode = DiffViewMode::Auto;
        s.toolbar_density = ToolbarDensity::Compact;
        s.toast_position = ToastPosition::TopRight;
        s.toast_color = "#1f6feb".to_string();
        s.sidebar_collapsed = true;
        s.staged_files_collapsed = true;
        s.window_width = Some(1440);
        s.window_height = Some(900);
        s.window_maximized = true;
        s.editor_preset = EditorPreset::Custom;
        s.editor_custom_name = "Zed Custom".to_string();
        s.editor_custom_command = "C:\\Tools\\zed.exe".to_string();
        s.editor_custom_args = "--reuse {path}".to_string();
        s.terminal_preset = TerminalPreset::Custom;
        s.terminal_custom_command = "wezterm".to_string();
        s.terminal_custom_args = "start --cwd \"{path}\"".to_string();
        db.save_settings(&s).expect("save_settings");

        let loaded = db.load_settings();
        assert_eq!(loaded, s);
        assert!(loaded.has_terminal_button());
        for preset in TerminalPreset::ALL {
            assert_eq!(TerminalPreset::from_str(preset.as_str()), preset);
        }
        assert_eq!(
            loaded.resolved_editor(),
            Some((
                "Zed Custom".to_string(),
                "C:\\Tools\\zed.exe".to_string(),
                "--reuse {path}".to_string()
            ))
        );
    }

    #[test]
    fn project_crud_duplicates_favorites_and_delete() {
        let db = Database::open_in_memory().expect("open_in_memory");

        let p1 = db
            .add_project(r"C:\Repos\app\", "app", "Cliente A", "Trabajo", "#1f6feb")
            .expect("add p1");
        assert_eq!(p1.path, r"C:\Repos\app");
        assert_eq!(p1.alias, "Cliente A");

        // Duplicate rejection (trailing slash / casing on Windows)
        let dup_err = db.add_project(r"C:\Repos\app", "app", "", "", "");
        assert!(dup_err.is_err());

        #[cfg(windows)]
        {
            let case_dup = db.add_project(r"c:\repos\APP\", "app", "", "", "");
            assert!(case_dup.is_err());
        }

        let p2 = db
            .add_project(r"C:\Repos\other\app", "app", "", "Personal", "")
            .expect("add p2");

        // Toggle favorite
        assert!(db.toggle_favorite(p2.id).expect("toggle fav"));
        let list = db.list_projects();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, p2.id); // favorite comes first

        // Update metadata
        db.update_project_metadata(p2.id, "App Personal", "Home", "#2ea043")
            .expect("update meta");
        let updated = db
            .find_project_by_path(r"C:\Repos\other\app")
            .expect("find p2");
        assert_eq!(updated.alias, "App Personal");
        assert_eq!(updated.tag, "Home");

        // Relocate path
        db.update_project_path(p2.id, r"C:\Repos\moved\app2\", "app2")
            .expect("relocate");
        let moved = db
            .find_project_by_path(r"C:\Repos\moved\app2")
            .expect("find moved");
        assert_eq!(moved.name, "app2");

        // Mark opened & delete cleans last_opened_project_id
        db.mark_project_opened(p1.id).expect("mark opened");
        assert_eq!(db.load_settings().last_opened_project_id, Some(p1.id));

        db.delete_project(p1.id).expect("delete p1");
        assert_eq!(db.load_settings().last_opened_project_id, None);
        assert_eq!(db.list_projects().len(), 1);
    }
}
