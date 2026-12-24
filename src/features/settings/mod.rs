pub(crate) mod actions;
pub(crate) mod modal;

use crate::persistence::{
    AppLanguage, AppSettings, DiffViewMode, EditorPreset, TerminalPreset, ThemeMode, ToastPosition,
    ToolbarDensity,
};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsModalTab {
    Ui,
    General,
    Github,
    Tools,
}

pub(crate) struct SettingsState {
    pub(crate) show_dialog: bool,
    pub(crate) tab: SettingsModalTab,
    pub(crate) draft_page_size: usize,
    pub(crate) draft_log_page_size: usize,
    pub(crate) draft_auto_refresh: bool,
    pub(crate) draft_show_staged_feature: bool,
    pub(crate) draft_enable_remote_branch_actions: bool,
    pub(crate) draft_show_github_cli_account: bool,
    pub(crate) draft_remember_session: bool,
    pub(crate) draft_language: AppLanguage,
    pub(crate) draft_theme: ThemeMode,
    pub(crate) draft_custom_theme_id: String,
    pub(crate) theme_before_preview: Option<(ThemeMode, String)>,
    pub(crate) available_custom_themes: Vec<theme::CustomThemeDef>,
    pub(crate) theme_loader_feedback: Option<(bool, String)>,
    pub(crate) draft_ui_scale_percent: u16,
    pub(crate) draft_quick_merge_key: String,
    pub(crate) draft_diff_view_mode: DiffViewMode,
    pub(crate) draft_toolbar_density: ToolbarDensity,
    pub(crate) draft_search_file_preview: bool,
    pub(crate) draft_toast_position: ToastPosition,
    pub(crate) draft_toast_color: String,
    pub(crate) draft_editor_preset: EditorPreset,
    pub(crate) draft_editor_custom_name: String,
    pub(crate) draft_editor_custom_command: String,
    pub(crate) draft_editor_custom_args: String,
    pub(crate) editor_check_status: Option<(bool, String)>,
    pub(crate) draft_terminal_preset: TerminalPreset,
    pub(crate) draft_terminal_custom_command: String,
    pub(crate) draft_terminal_custom_args: String,
    pub(crate) terminal_check_status: Option<(bool, String)>,
}

impl SettingsState {
    pub(crate) fn new(
        settings: &AppSettings,
        available_custom_themes: Vec<theme::CustomThemeDef>,
    ) -> Self {
        Self {
            show_dialog: false,
            tab: SettingsModalTab::Ui,
            draft_page_size: settings.diff_page_size,
            draft_log_page_size: settings.log_page_size,
            draft_auto_refresh: settings.auto_refresh,
            draft_show_staged_feature: settings.show_staged_feature,
            draft_enable_remote_branch_actions: settings.enable_remote_branch_actions,
            draft_show_github_cli_account: settings.show_github_cli_account,
            draft_remember_session: settings.remember_session,
            draft_language: settings.language,
            draft_theme: settings.theme,
            draft_custom_theme_id: settings.custom_theme_id.clone(),
            theme_before_preview: None,
            available_custom_themes,
            theme_loader_feedback: None,
            draft_ui_scale_percent: settings.ui_scale_percent,
            draft_quick_merge_key: settings.quick_merge_key.clone(),
            draft_diff_view_mode: settings.diff_view_mode,
            draft_toolbar_density: settings.toolbar_density,
            draft_search_file_preview: settings.search_file_preview,
            draft_toast_position: settings.toast_position,
            draft_toast_color: settings.toast_color.clone(),
            draft_editor_preset: settings.editor_preset,
            draft_editor_custom_name: settings.editor_custom_name.clone(),
            draft_editor_custom_command: settings.editor_custom_command.clone(),
            draft_editor_custom_args: settings.editor_custom_args.clone(),
            editor_check_status: None,
            draft_terminal_preset: settings.terminal_preset,
            draft_terminal_custom_command: settings.terminal_custom_command.clone(),
            draft_terminal_custom_args: settings.terminal_custom_args.clone(),
            terminal_check_status: None,
        }
    }
}
