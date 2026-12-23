use crate::i18n::{self, t};

pub fn select_folder_dialog() -> Option<String> {
    rfd::FileDialog::new()
        .set_title(t(
            "Selecciona un repositorio Git",
            "Select a Git repository",
        ))
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn select_executable_dialog() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_title(t(
        "Selecciona el ejecutable del editor",
        "Select editor executable",
    ));
    #[cfg(windows)]
    let dialog = dialog.add_filter(t("Ejecutables", "Executables"), &["exe", "cmd", "bat"]);
    dialog.pick_file().map(|p| p.to_string_lossy().into_owned())
}

pub fn select_terminal_executable_dialog() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_title(t(
        "Selecciona el ejecutable de la terminal",
        "Select terminal executable",
    ));
    #[cfg(windows)]
    let dialog = dialog.add_filter(t("Ejecutables", "Executables"), &["exe", "cmd", "bat"]);
    dialog.pick_file().map(|p| p.to_string_lossy().into_owned())
}

pub fn select_export_shortcuts_path() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Exportar atajos de Git", "Export Git shortcuts"))
        .set_file_name("git-shortcuts.json")
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .save_file()
}

pub fn select_import_shortcuts_path() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Importar atajos de Git", "Import Git shortcuts"))
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .pick_file()
}

pub fn select_import_theme_path() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Importar tema JSON", "Import JSON theme"))
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .pick_file()
}

pub fn select_export_theme_path(suggested_file: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Exportar plantilla de tema", "Export theme template"))
        .set_file_name(suggested_file)
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .save_file()
}

pub fn show_missing_git_dialog(details: &str) {
    let description = if i18n::is_es() {
        format!(
            "GitViewerRust requiere tener Git instalado y disponible en el PATH del sistema para poder abrir y gestionar repositorios.\n\n\
            Instálalo desde: https://git-scm.com/downloads\n\
            (Si ya lo instalaste, reinicia tu equipo o sesión para actualizar el PATH).\n\n\
            Detalle: {details}"
        )
    } else {
        format!(
            "GitViewerRust requires Git to be installed and available in your system PATH to open and manage repositories.\n\n\
            Install it from: https://git-scm.com/downloads\n\
            (If you already installed it, restart your computer or session to refresh PATH).\n\n\
            Details: {details}"
        )
    };

    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(t(
            "Git no encontrado — GitViewerRust",
            "Git not found — GitViewerRust",
        ))
        .set_description(description)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}
