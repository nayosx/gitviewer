mod dialogs;
mod github_cli;
mod launcher;
mod terminal;
#[cfg(test)]
mod tests;

pub(crate) use github_cli::active_account as github_cli_active_account;

pub(crate) use dialogs::{
    select_executable_dialog, select_export_shortcuts_path, select_export_theme_path,
    select_folder_dialog, select_import_shortcuts_path, select_import_theme_path,
    select_terminal_executable_dialog, show_missing_git_dialog,
};
#[cfg(target_os = "macos")]
pub(crate) use launcher::hide_macos_app;
pub(crate) use launcher::{
    apply_macos_path, check_editor_available, open_in_editor, open_in_explorer,
};
pub(crate) use terminal::{
    TerminalCommandLaunchMode, check_terminal_available, open_in_terminal,
    open_in_terminal_with_command,
};

#[cfg(target_os = "macos")]
pub(crate) const CMD_KEY: &str = "Cmd";
#[cfg(not(target_os = "macos"))]
pub(crate) const CMD_KEY: &str = "Ctrl";

pub(crate) fn file_manager_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Finder"
    }
    #[cfg(target_os = "windows")]
    {
        crate::i18n::t("Explorador", "Explorer")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        crate::i18n::t("Archivos", "Files")
    }
}
