use eframe::egui;

use crate::app::GitDiffApp;
use crate::i18n::{self, t};
use crate::persistence as db;
use crate::platform::{self, TerminalCommandLaunchMode};

impl GitDiffApp {
    pub(crate) fn copy_and_open_terminal_with_command(
        &mut self,
        ctx: &egui::Context,
        command: &str,
    ) {
        ctx.copy_text(command.to_string());
        if let Some(proj) = self.selected_project() {
            if let Err(e) = platform::open_in_terminal(
                self.settings.terminal_preset,
                &self.settings.terminal_custom_command,
                &self.settings.terminal_custom_args,
                &proj.record.path,
            ) {
                self.branches.error = Some(e);
                return;
            }
        }
        self.show_toast(t(
            "Comando copiado — pégalo en la terminal",
            "Command copied — paste it in the terminal",
        ));
    }

    pub(crate) fn launch_shortcut_in_terminal(&mut self, ctx: &egui::Context, command: &str) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        ctx.copy_text(trimmed.to_string());
        self.shortcuts.error = None;

        let Some(proj) = self.selected_project() else {
            self.shortcuts.error = Some(
                t(
                    "No hay ningún proyecto activo seleccionado. El comando se copió al portapapeles.",
                    "No active project is selected. The command was copied to the clipboard.",
                )
                .to_string(),
            );
            self.show_toast(t(
                "Comando copiado al portapapeles",
                "Command copied to clipboard",
            ));
            return;
        };

        match platform::open_in_terminal_with_command(
            self.settings.terminal_preset,
            &self.settings.terminal_custom_command,
            &self.settings.terminal_custom_args,
            &proj.record.path,
            trimmed,
        ) {
            Ok(TerminalCommandLaunchMode::ReadyToConfirm) => {
                self.show_toast(t(
                    "Terminal abierta con el comando listo para confirmar (y copiado)",
                    "Terminal opened with the command ready to confirm (and copied)",
                ));
            }
            Ok(TerminalCommandLaunchMode::ClipboardFallback) => {
                self.show_toast(t(
                    "Terminal abierta y comando copiado — pégalo para probar",
                    "Terminal opened and command copied — paste to test",
                ));
            }
            Err(e) => {
                self.shortcuts.error = Some(if i18n::is_es() {
                    format!("{e} (El comando se copió al portapapeles.)")
                } else {
                    format!("{e} (Command was copied to the clipboard.)")
                });
                self.show_toast(t(
                    "Comando copiado al portapapeles",
                    "Command copied to clipboard",
                ));
            }
        }
    }

    pub(crate) fn export_git_shortcuts(&mut self) {
        let shortcuts = self.db.list_git_shortcuts();
        if shortcuts.is_empty() {
            self.shortcuts.error = Some(
                t(
                    "No hay atajos guardados para exportar.",
                    "There are no saved shortcuts to export.",
                )
                .to_string(),
            );
            return;
        }
        let Some(path) = platform::select_export_shortcuts_path() else {
            return;
        };
        let json = db::export_git_shortcuts_json(&shortcuts);
        match std::fs::write(&path, json) {
            Ok(()) => {
                self.shortcuts.error = None;
                self.show_toast(if i18n::is_es() {
                    format!("Se exportaron {} atajo(s)", shortcuts.len())
                } else {
                    format!("Exported {} shortcut(s)", shortcuts.len())
                });
            }
            Err(e) => {
                self.shortcuts.error = Some(if i18n::is_es() {
                    format!(
                        "No se pudo guardar el archivo de atajos '{}': {e}",
                        path.display()
                    )
                } else {
                    format!("Could not save shortcuts file '{}': {e}", path.display())
                });
            }
        }
    }

    pub(crate) fn import_git_shortcuts(&mut self) {
        const MAX_IMPORT_BYTES: u64 = 5 * 1024 * 1024;
        let Some(path) = platform::select_import_shortcuts_path() else {
            return;
        };
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_IMPORT_BYTES => {
                self.shortcuts.error = Some(
                    t(
                        "El archivo seleccionado excede el tamaño máximo permitido (5 MB).",
                        "The selected file exceeds the maximum allowed size (5 MB).",
                    )
                    .to_string(),
                );
                return;
            }
            Err(e) => {
                self.shortcuts.error = Some(if i18n::is_es() {
                    format!("No se pudo acceder al archivo '{}': {e}", path.display())
                } else {
                    format!("Could not access file '{}': {e}", path.display())
                });
                return;
            }
            Ok(_) => {}
        }

        let raw = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.shortcuts.error = Some(if i18n::is_es() {
                    format!("No se pudo leer el archivo '{}': {e}", path.display())
                } else {
                    format!("Could not read file '{}': {e}", path.display())
                });
                return;
            }
        };

        let items = match db::parse_git_shortcuts_json(&raw) {
            Ok(parsed) => parsed,
            Err(e) => {
                self.shortcuts.error = Some(e);
                return;
            }
        };

        match self.db.import_git_shortcuts(&items) {
            Ok(summary) => {
                self.shortcuts.items = self.db.list_git_shortcuts();
                if summary.imported > 0 {
                    self.shortcuts.error = None;
                    let mut details = Vec::new();
                    if summary.skipped_duplicates > 0 {
                        details.push(if i18n::is_es() {
                            format!("{} duplicado(s) omitido(s)", summary.skipped_duplicates)
                        } else {
                            format!("{} duplicate(s) skipped", summary.skipped_duplicates)
                        });
                    }
                    if summary.skipped_invalid > 0 {
                        details.push(if i18n::is_es() {
                            format!("{} inválido(s) omitido(s)", summary.skipped_invalid)
                        } else {
                            format!("{} invalid skipped", summary.skipped_invalid)
                        });
                    }
                    let msg = if details.is_empty() {
                        if i18n::is_es() {
                            format!("Importados: {} atajo(s)", summary.imported)
                        } else {
                            format!("Imported: {} shortcut(s)", summary.imported)
                        }
                    } else if i18n::is_es() {
                        format!(
                            "Importados: {} atajo(s) ({})",
                            summary.imported,
                            details.join(", ")
                        )
                    } else {
                        format!(
                            "Imported: {} shortcut(s) ({})",
                            summary.imported,
                            details.join(", ")
                        )
                    };
                    self.show_toast(msg);
                } else if summary.skipped_duplicates > 0 {
                    self.shortcuts.error = None;
                    self.show_toast(if i18n::is_es() {
                        format!(
                            "Todos los atajos del archivo ya existían ({} duplicado(s))",
                            summary.skipped_duplicates
                        )
                    } else {
                        format!(
                            "All shortcuts in the file already existed ({} duplicate(s))",
                            summary.skipped_duplicates
                        )
                    });
                } else {
                    self.shortcuts.error = Some(if i18n::is_es() {
                        format!(
                            "No se importó ningún atajo ({} registro(s) inválido(s) o vacío(s)).",
                            summary.skipped_invalid
                        )
                    } else {
                        format!(
                            "No shortcuts were imported ({} invalid or empty entry/entries).",
                            summary.skipped_invalid
                        )
                    });
                }
            }
            Err(e) => {
                self.shortcuts.error = Some(e);
            }
        }
    }
}
