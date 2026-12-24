use rusqlite::{OptionalExtension, params};

use crate::i18n::{self, Lang, t};
use crate::persistence::Database;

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
            EditorPreset::None => t("Ninguno (ocultar botón)", "None (hide button)"),
            EditorPreset::VsCode => "VS Code",
            EditorPreset::Cursor => "Cursor",
            EditorPreset::Zed => "Zed",
            EditorPreset::Sublime => "Sublime Text",
            EditorPreset::Custom => t("Personalizado", "Custom"),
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
            TerminalPreset::Auto => t(
                "Automática (terminal del sistema)",
                "Automatic (system terminal)",
            ),
            TerminalPreset::WindowsTerminal => "Windows Terminal",
            TerminalPreset::PowerShell => "PowerShell",
            TerminalPreset::Cmd => t("Símbolo del sistema (cmd)", "Command Prompt (cmd)"),
            TerminalPreset::GitBash => "Git Bash",
            TerminalPreset::MacTerminal => "Terminal (macOS)",
            TerminalPreset::ITerm => "iTerm2",
            TerminalPreset::GnomeTerminal => "GNOME Terminal",
            TerminalPreset::Konsole => "Konsole",
            TerminalPreset::XfceTerminal => "XFCE Terminal",
            TerminalPreset::Kitty => "Kitty",
            TerminalPreset::Alacritty => "Alacritty",
            TerminalPreset::Custom => t("Personalizada", "Custom"),
            TerminalPreset::None => t("Ninguna (ocultar botón)", "None (hide button)"),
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
            ThemeMode::Dark => t("Oscuro", "Dark"),
            ThemeMode::Light => t("Claro", "Light"),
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
            DiffViewMode::Auto => t(
                "Automático (Unificado en laptop)",
                "Automatic (Unified on laptop)",
            ),
            DiffViewMode::SideBySide => t("Lado a lado", "Side by side"),
            DiffViewMode::Unified => t("Unificado (1 columna)", "Unified (1 column)"),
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
            ToolbarDensity::Auto => t("Automático (según ancho)", "Automatic (by width)"),
            ToolbarDensity::Full => t("Completo (iconos y texto)", "Full (icons and text)"),
            ToolbarDensity::Compact => t("Compacto (solo iconos)", "Compact (icons only)"),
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
            ToastPosition::BottomRight => t(
                "Inferior derecha (Predeterminado)",
                "Bottom right (Default)",
            ),
            ToastPosition::BottomCenter => t("Inferior centro", "Bottom center"),
            ToastPosition::BottomLeft => t("Inferior izquierda", "Bottom left"),
            ToastPosition::TopRight => t("Superior derecha", "Top right"),
            ToastPosition::TopCenter => t("Superior centro", "Top center"),
            ToastPosition::TopLeft => t("Superior izquierda", "Top left"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppLanguage {
    Auto,
    Es,
    En,
}

impl AppLanguage {
    pub const ALL: [AppLanguage; 3] = [AppLanguage::Auto, AppLanguage::Es, AppLanguage::En];

    pub fn as_str(&self) -> &'static str {
        match self {
            AppLanguage::Auto => "auto",
            AppLanguage::Es => "es",
            AppLanguage::En => "en",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "es" => AppLanguage::Es,
            "en" => AppLanguage::En,
            _ => AppLanguage::Auto,
        }
    }

    pub fn resolve(self) -> Lang {
        match self {
            AppLanguage::Auto => i18n::detect_os_language(),
            AppLanguage::Es => Lang::Es,
            AppLanguage::En => Lang::En,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            AppLanguage::Auto => t("Automático (idioma del SO)", "Automatic (OS language)"),
            AppLanguage::Es => "Español",
            AppLanguage::En => "English",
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
    pub show_github_cli_account: bool,
    pub remember_session: bool,
    pub last_opened_project_id: Option<i64>,
    pub language: AppLanguage,
    pub theme: ThemeMode,
    pub custom_theme_id: String,
    pub ui_scale_percent: u16,
    pub quick_merge_key: String,
    pub diff_view_mode: DiffViewMode,
    pub merge_comparison_inline: bool,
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
    pub search_exclude_patterns: String,
    pub search_exclude_enabled: bool,
    pub search_file_preview: bool,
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
            show_github_cli_account: false,
            remember_session: true,
            last_opened_project_id: None,
            language: AppLanguage::Auto,
            theme: ThemeMode::Dark,
            custom_theme_id: String::new(),
            ui_scale_percent: 100,
            quick_merge_key: "M".to_string(),
            diff_view_mode: DiffViewMode::SideBySide,
            merge_comparison_inline: false,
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
            search_exclude_patterns: String::new(),
            search_exclude_enabled: true,
            search_file_preview: true,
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

impl Database {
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

    pub(super) fn get_setting(&self, key: &str) -> Option<String> {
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
                "show_github_cli_account" => s.show_github_cli_account = val == "true",
                "last_opened_project_id" => {
                    s.last_opened_project_id = val.trim().parse::<i64>().ok();
                }
                "language" => {
                    s.language = AppLanguage::from_str(&val);
                }
                "theme" => {
                    s.theme = ThemeMode::from_str(&val);
                }
                "custom_theme_id" => {
                    s.custom_theme_id = val.trim().to_string();
                }
                "ui_scale_percent" => {
                    if let Ok(v) = val.trim().parse::<u16>() {
                        s.ui_scale_percent = normalize_ui_scale_percent(v);
                    }
                }
                "quick_merge_key" => {
                    if matches!(val.as_str(), "M" | "G" | "J" | "disabled") {
                        s.quick_merge_key = val;
                    }
                }
                "diff_view_mode" => {
                    s.diff_view_mode = DiffViewMode::from_str(&val);
                }
                "merge_comparison_inline" => s.merge_comparison_inline = val == "true",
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
                "search_exclude_patterns" => s.search_exclude_patterns = val,
                "search_exclude_enabled" => s.search_exclude_enabled = val != "false",
                "search_file_preview" => s.search_file_preview = val != "false",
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

        let pairs: [(&str, String); 35] = [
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
            (
                "show_github_cli_account",
                s.show_github_cli_account.to_string(),
            ),
            ("remember_session", s.remember_session.to_string()),
            ("last_opened_project_id", last_id),
            ("language", s.language.as_str().to_string()),
            ("theme", s.theme.as_str().to_string()),
            ("custom_theme_id", s.custom_theme_id.trim().to_string()),
            (
                "ui_scale_percent",
                normalize_ui_scale_percent(s.ui_scale_percent).to_string(),
            ),
            ("quick_merge_key", s.quick_merge_key.clone()),
            ("diff_view_mode", s.diff_view_mode.as_str().to_string()),
            (
                "merge_comparison_inline",
                s.merge_comparison_inline.to_string(),
            ),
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
            (
                "search_exclude_patterns",
                s.search_exclude_patterns.trim().to_string(),
            ),
            (
                "search_exclude_enabled",
                s.search_exclude_enabled.to_string(),
            ),
            ("search_file_preview", s.search_file_preview.to_string()),
        ];

        for (k, v) in pairs {
            self.set_setting(k, &v)?;
        }
        Ok(())
    }

    pub fn save_search_exclude(&self, patterns: &str, enabled: bool) -> Result<(), String> {
        self.set_setting("search_exclude_patterns", patterns.trim())?;
        self.set_setting("search_exclude_enabled", &enabled.to_string())?;
        Ok(())
    }

    pub fn save_window_geometry(
        &self,
        size: Option<[f32; 2]>,
        maximized: bool,
    ) -> Result<(), String> {
        self.set_setting("window_maximized", &maximized.to_string())?;
        if let Some([w, h]) = size {
            let cw = (w.round() as u32).clamp(800, 7680);
            let ch = (h.round() as u32).clamp(560, 4320);
            self.set_setting("window_width", &cw.to_string())?;
            self.set_setting("window_height", &ch.to_string())?;
        }
        Ok(())
    }
}
