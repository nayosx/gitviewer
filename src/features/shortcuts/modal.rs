use eframe::egui::{self, RichText, ScrollArea, Stroke};

use crate::app::GitDiffApp;
use crate::features::shortcuts::{
    ShortcutFormModalState, ShortcutSortField, filter_and_sort_shortcuts,
};
use crate::i18n::{self, t};
use crate::icons;
use crate::persistence::GitShortcutRecord;
use crate::theme;
use crate::ui;

impl GitDiffApp {
    pub(crate) fn render_shortcuts_modal(&mut self, ctx: &egui::Context) {
        if !self.shortcuts.show_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.shortcuts.show_modal;
        let mut open_new_form = false;
        let mut export_clicked = false;
        let mut import_clicked = false;
        let mut clear_all_clicked = false;
        let mut clear_search = false;
        let mut clear_error = false;
        let mut test_shortcut_cmd: Option<String> = None;
        let mut copy_shortcut_cmd: Option<String> = None;
        let mut edit_shortcut: Option<GitShortcutRecord> = None;
        let mut delete_shortcut: Option<GitShortcutRecord> = None;

        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(280.0);
        let max_h = (screen.height() - 44.0).max(220.0);
        let list_scroll_h = (max_h - 175.0).clamp(130.0, 430.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        let filtered = filter_and_sort_shortcuts(
            &self.shortcuts.items,
            &self.shortcuts.search,
            self.shortcuts.sort_field,
            self.shortcuts.sort_asc,
        );
        let total_count = self.shortcuts.items.len();
        let shown_count = filtered.len();

        ui::dialog(format!("{} {}", icons::ZAP, t("Atajos de Git", "Git Shortcuts")))
            .id(egui::Id::new("git_shortcuts_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .default_width(740.0_f32.min(max_w))
            .default_height(520.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let search_w = (ui.available_width() - if compact_modal { 215.0 } else { 420.0 })
                        .max(110.0);
                    ui.add_sized(
                        [search_w, 24.0],
                        egui::TextEdit::singleline(&mut self.shortcuts.search)
                            .hint_text(t(
                                "Filtrar por título, descripción o comando...",
                                "Filter by title, description, or command...",
                            )),
                    );
                    if !self.shortcuts.search.is_empty()
                        && ui
                            .small_button(icons::CLOSE)
                            .on_hover_text(t("Limpiar búsqueda", "Clear search"))
                            .clicked()
                    {
                        clear_search = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let new_label = if compact_modal {
                            format!("{} {}", icons::ADD, t("Nuevo", "New"))
                        } else {
                            format!("{} {}", icons::ADD, t("Nuevo atajo", "New shortcut"))
                        };
                        if ui.button(new_label).clicked() {
                            open_new_form = true;
                        }
                        let clear_label = if compact_modal {
                            icons::TRASH.to_string()
                        } else {
                            format!("{} {}", icons::TRASH, t("Limpiar", "Clear"))
                        };
                        let clear_hint = if total_count == 0 {
                            t("No hay atajos para eliminar", "No shortcuts to clear")
                        } else {
                            t(
                                "Eliminar todos los atajos guardados",
                                "Delete all saved shortcuts",
                            )
                        };
                        if ui
                            .add_enabled(
                                total_count > 0,
                                egui::Button::new(RichText::new(clear_label).color(pal.error_fg)),
                            )
                            .on_hover_text(clear_hint)
                            .clicked()
                        {
                            clear_all_clicked = true;
                        }
                        let export_label = if compact_modal {
                            icons::EXPORT.to_string()
                        } else {
                            format!("{} {}", icons::EXPORT, t("Exportar", "Export"))
                        };
                        let export_hint = if total_count == 0 {
                            t("No hay atajos para exportar", "No shortcuts to export")
                        } else {
                            t(
                                "Exportar todos los atajos a un archivo JSON",
                                "Export all shortcuts to a JSON file",
                            )
                        };
                        if ui
                            .add_enabled(total_count > 0, egui::Button::new(export_label))
                            .on_hover_text(export_hint)
                            .clicked()
                        {
                            export_clicked = true;
                        }
                        let import_label = if compact_modal {
                            icons::IMPORT.to_string()
                        } else {
                            format!("{} {}", icons::IMPORT, t("Importar", "Import"))
                        };
                        if ui
                            .button(import_label)
                            .on_hover_text(t(
                                "Importar atajos desde un archivo JSON (omite duplicados)",
                                "Import shortcuts from a JSON file (skips duplicates)",
                            ))
                            .clicked()
                        {
                            import_clicked = true;
                        }
                    });
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let count_text = if total_count == shown_count {
                        if i18n::is_es() {
                            format!("{total_count} atajo(s) guardados")
                        } else {
                            format!("{total_count} saved shortcut(s)")
                        }
                    } else if i18n::is_es() {
                        format!("Mostrando {shown_count} de {total_count} atajos")
                    } else {
                        format!("Showing {shown_count} of {total_count} shortcuts")
                    };
                    ui.label(RichText::new(count_text).small().color(pal.text_muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let dir_icon = if self.shortcuts.sort_asc {
                            icons::ARROW_UP
                        } else {
                            icons::ARROW_DOWN
                        };
                        let dir_hint = if self.shortcuts.sort_asc {
                            t(
                                "Orden ascendente (A–Z). Clic para invertir",
                                "Ascending order (A–Z). Click to reverse",
                            )
                        } else {
                            t(
                                "Orden descendente (Z–A). Clic para invertir",
                                "Descending order (Z–A). Click to reverse",
                            )
                        };
                        if ui
                            .small_button(dir_icon)
                            .on_hover_text(dir_hint)
                            .clicked()
                        {
                            self.shortcuts.sort_asc = !self.shortcuts.sort_asc;
                        }
                        ui.selectable_value(
                            &mut self.shortcuts.sort_field,
                            ShortcutSortField::Command,
                            t("Comando", "Command"),
                        );
                        ui.selectable_value(
                            &mut self.shortcuts.sort_field,
                            ShortcutSortField::Title,
                            t("Título", "Title"),
                        );
                        ui.label(
                            RichText::new(t("Ordenar por:", "Sort by:"))
                                .small()
                                .color(pal.text_muted),
                        );
                    });
                });

                if let Some(err) = &self.shortcuts.error {
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(pal.warn_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(RichText::new(err).small().color(pal.warn_box_fg));
                            ui.add_space(2.0);
                            if ui
                                .small_button(t("Cerrar aviso", "Dismiss"))
                                .clicked()
                            {
                                clear_error = true;
                            }
                        });
                }

                ui.separator();

                ScrollArea::vertical()
                    .id_salt("git_shortcuts_scroll")
                    .max_height(list_scroll_h)
                    .show(ui, |ui| {
                        if filtered.is_empty() {
                            ui.add_space(24.0);
                            ui.vertical_centered(|ui| {
                                let msg = if self.shortcuts.items.is_empty() {
                                    t(
                                        "Aún no tienes atajos guardados. Crea el primero con \"+ Nuevo atajo\" para tener tus comandos Git a mano.",
                                        "You have no saved shortcuts yet. Create the first one with \"+ New shortcut\" to keep your Git commands handy.",
                                    )
                                } else {
                                    t(
                                        "Ningún atajo coincide con tu búsqueda.",
                                        "No shortcut matches your search.",
                                    )
                                };
                                ui.label(RichText::new(msg).color(pal.text_muted));
                            });
                            return;
                        }

                        for shortcut in filtered {
                            egui::Frame::NONE
                                .fill(pal.card_bg)
                                .stroke(Stroke::new(1.0_f32, pal.card_border))
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.strong(&shortcut.title);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button(
                                                        RichText::new(icons::TRASH)
                                                            .color(pal.error_fg),
                                                    )
                                                    .on_hover_text(t("Eliminar atajo", "Delete shortcut"))
                                                    .clicked()
                                                {
                                                    delete_shortcut = Some(shortcut.clone());
                                                }
                                                if ui
                                                    .small_button(icons::EDIT)
                                                    .on_hover_text(t("Editar atajo", "Edit shortcut"))
                                                    .clicked()
                                                {
                                                    edit_shortcut = Some(shortcut.clone());
                                                }
                                                if ui
                                                    .small_button(icons::COPY)
                                                    .on_hover_text(t("Copiar comando", "Copy command"))
                                                    .clicked()
                                                {
                                                    copy_shortcut_cmd =
                                                        Some(shortcut.command.clone());
                                                }
                                                let test_label = if compact_modal {
                                                    icons::TERMINAL.to_string()
                                                } else {
                                                    format!("{} {}", icons::TERMINAL, t("Probar", "Test"))
                                                };
                                                if ui
                                                    .small_button(test_label)
                                                    .on_hover_text(t(
                                                        "Abrir terminal con el comando listo para confirmar (también copia al portapapeles)",
                                                        "Open terminal with the command ready to confirm (also copies to clipboard)",
                                                    ))
                                                    .clicked()
                                                {
                                                    test_shortcut_cmd =
                                                        Some(shortcut.command.clone());
                                                }
                                            },
                                        );
                                    });

                                    if !shortcut.description.is_empty() {
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&shortcut.description)
                                                    .small()
                                                    .color(pal.text_muted),
                                            )
                                            .wrap(),
                                        );
                                    }

                                    ui.add_space(5.0);
                                    egui::Frame::NONE
                                        .fill(pal.sub_box_bg)
                                        .corner_radius(4.0)
                                        .inner_margin(egui::Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&shortcut.command)
                                                        .monospace()
                                                        .small(),
                                                )
                                                .wrap(),
                                            );
                                        });
                                });
                            ui.add_space(6.0);
                        }
                    });
            });

        if clear_search {
            self.shortcuts.search.clear();
        }
        if clear_error {
            self.shortcuts.error = None;
        }
        if open_new_form {
            self.shortcuts.form_modal = Some(ShortcutFormModalState {
                editing_id: None,
                title: String::new(),
                description: String::new(),
                command: String::new(),
                error: None,
            });
        }
        if export_clicked {
            self.export_git_shortcuts();
        }
        if import_clicked {
            self.import_git_shortcuts();
        }
        if clear_all_clicked {
            self.shortcuts.confirm_clear = true;
        }
        if let Some(cmd) = copy_shortcut_cmd {
            ctx.copy_text(cmd);
            self.show_toast(t(
                "Comando copiado al portapapeles",
                "Command copied to clipboard",
            ));
        }
        if let Some(cmd) = test_shortcut_cmd {
            self.launch_shortcut_in_terminal(ctx, &cmd);
        }
        if let Some(rec) = edit_shortcut {
            self.shortcuts.form_modal = Some(ShortcutFormModalState {
                editing_id: Some(rec.id),
                title: rec.title,
                description: rec.description,
                command: rec.command,
                error: None,
            });
        }
        if let Some(rec) = delete_shortcut {
            self.shortcuts.confirm_delete = Some(rec);
        }

        self.shortcuts.show_modal = open;
    }

    pub(crate) fn render_shortcut_form_modal(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.shortcuts.form_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);
        let mut open = true;
        let mut save_clicked = false;
        let mut cancel_clicked = false;

        let is_edit = form.editing_id.is_some();
        let window_title = if is_edit {
            t("Editar atajo", "Edit shortcut")
        } else {
            t("Nuevo atajo", "New shortcut")
        };
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(220.0);

        ui::dialog(window_title)
            .id(egui::Id::new("git_shortcut_form_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .resizable(false)
            .default_width(480.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(t("Título:", "Title:"));
                ui.add(
                    egui::TextEdit::singleline(&mut form.title)
                        .hint_text(t(
                            "Ej. Estado compacto / Árbol de commits",
                            "e.g. Compact status / Commit graph",
                        ))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                ui.label(t("Descripción (opcional):", "Description (optional):"));
                ui.add(
                    egui::TextEdit::multiline(&mut form.description)
                        .hint_text(t(
                            "¿Para qué sirve o cuándo conviene usarlo?",
                            "What does it do or when is it useful?",
                        ))
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                ui.label(t("Comando:", "Command:"));
                ui.add(
                    egui::TextEdit::multiline(&mut form.command)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(t(
                            "Ej. git log --oneline --graph -20",
                            "e.g. git log --oneline --graph -20",
                        ))
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );

                if let Some(err) = &form.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(err).small().color(pal.error_fg));
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(ui::Button::primary(t("Guardar", "Save"), &pal))
                        .clicked()
                    {
                        save_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if save_clicked {
            let res = if let Some(id) = form.editing_id {
                self.db
                    .update_git_shortcut(id, &form.title, &form.description, &form.command)
            } else {
                self.db
                    .add_git_shortcut(&form.title, &form.description, &form.command)
                    .map(|_| ())
            };
            match res {
                Ok(()) => {
                    self.shortcuts.items = self.db.list_git_shortcuts();
                    self.shortcuts.error = None;
                    self.show_toast(if is_edit {
                        t("Atajo actualizado", "Shortcut updated")
                    } else {
                        t("Atajo guardado", "Shortcut saved")
                    });
                }
                Err(err) => {
                    form.error = Some(err);
                    self.shortcuts.form_modal = Some(form);
                }
            }
        } else if !cancel_clicked && open {
            self.shortcuts.form_modal = Some(form);
        }
    }

    pub(crate) fn render_delete_shortcut_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(rec) = self.shortcuts.confirm_delete.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);
        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;

        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        ui::dialog(t("Eliminar atajo", "Delete shortcut"))
            .id(egui::Id::new("git_shortcut_delete_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 56.0))
            .open(&mut open)
            .resizable(false)
            .default_width(380.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("¿Eliminar el atajo '{}'?", rec.title)
                } else {
                    format!("Delete shortcut '{}'?", rec.title)
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(&rec.command)
                        .monospace()
                        .small()
                        .color(pal.text_muted),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(ui::Button::danger(t("Eliminar", "Delete"), &pal))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            if let Err(e) = self.db.delete_git_shortcut(rec.id) {
                self.shortcuts.error = Some(e);
            } else {
                self.shortcuts.items = self.db.list_git_shortcuts();
                self.show_toast(t("Atajo eliminado", "Shortcut deleted"));
            }
            self.shortcuts.confirm_delete = None;
        } else if cancel_clicked || !open {
            self.shortcuts.confirm_delete = None;
        }
    }

    pub(crate) fn render_clear_shortcuts_confirm_modal(&mut self, ctx: &egui::Context) {
        if !self.shortcuts.confirm_clear {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let total = self.shortcuts.items.len();

        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        ui::dialog(t("Limpiar atajos", "Clear shortcuts"))
            .id(egui::Id::new("git_shortcut_clear_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 56.0))
            .open(&mut open)
            .resizable(false)
            .default_width(400.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let body = if i18n::is_es() {
                    format!(
                        "¿Eliminar todos los atajos guardados ({total})? Esta acción no se puede deshacer."
                    )
                } else {
                    format!(
                        "Delete all saved shortcuts ({total})? This action cannot be undone."
                    )
                };
                ui.label(body);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t(
                        "Sugerencia: puedes exportarlos primero a JSON si deseas conservar un respaldo.",
                        "Tip: you can export them to JSON first if you want to keep a backup.",
                    ))
                    .small()
                    .color(pal.text_muted),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button(
                            RichText::new(t("Eliminar todos", "Clear all")).color(pal.error_fg),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            match self.db.clear_all_git_shortcuts() {
                Ok(deleted) => {
                    self.shortcuts.items = self.db.list_git_shortcuts();
                    self.shortcuts.search.clear();
                    self.shortcuts.error = None;
                    self.show_toast(if i18n::is_es() {
                        format!("Se eliminaron {deleted} atajo(s)")
                    } else {
                        format!("Cleared {deleted} shortcut(s)")
                    });
                }
                Err(e) => {
                    self.shortcuts.error = Some(e);
                }
            }
            self.shortcuts.confirm_clear = false;
        } else if cancel_clicked || !open {
            self.shortcuts.confirm_clear = false;
        }
    }
}
