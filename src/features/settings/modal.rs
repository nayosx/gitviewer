use eframe::egui::{self, Color32, RichText, ScrollArea, Stroke};

use crate::app::{APP_NAME, APP_VERSION, GitDiffApp};
use crate::features::changes::StageFilter;
use crate::features::settings::SettingsModalTab;
use crate::features::workspace::parse_hex_color;
use crate::i18n::{self, t};
use crate::icons;
use crate::persistence::{
    self as db, AppLanguage, DiffViewMode, EditorPreset, TerminalPreset, ThemeMode, ToastPosition,
    ToolbarDensity,
};
use crate::platform::{self, CMD_KEY};
use crate::theme;
use crate::ui;

impl GitDiffApp {
    pub(crate) fn open_settings_modal(&mut self) {
        self.settings_ui.theme_before_preview =
            Some((self.settings.theme, self.settings.custom_theme_id.clone()));
        self.settings_ui.available_custom_themes = theme::load_all_themes(&db::themes_dir());
        self.settings_ui.draft_page_size = self.settings.diff_page_size;
        self.settings_ui.draft_log_page_size = self.settings.log_page_size;
        self.settings_ui.draft_auto_refresh = self.settings.auto_refresh;
        self.settings_ui.draft_show_staged_feature = self.settings.show_staged_feature;
        self.settings_ui.draft_enable_remote_branch_actions =
            self.settings.enable_remote_branch_actions;
        self.settings_ui.draft_show_github_cli_account = self.settings.show_github_cli_account;
        self.settings_ui.draft_remember_session = self.settings.remember_session;
        self.settings_ui.draft_language = self.settings.language;
        self.settings_ui.draft_theme = self.settings.theme;
        self.settings_ui.draft_custom_theme_id = self.settings.custom_theme_id.clone();
        self.settings_ui.theme_loader_feedback = None;
        self.settings_ui.draft_ui_scale_percent =
            db::normalize_ui_scale_percent(self.settings.ui_scale_percent);
        self.settings_ui.draft_quick_merge_key = self.settings.quick_merge_key.clone();
        self.settings_ui.draft_diff_view_mode = self.settings.diff_view_mode;
        self.settings_ui.draft_toolbar_density = self.settings.toolbar_density;
        self.settings_ui.draft_search_file_preview = self.settings.search_file_preview;
        self.settings_ui.draft_toast_position = self.settings.toast_position;
        self.settings_ui.draft_toast_color = self.settings.toast_color.clone();
        self.settings_ui.draft_editor_preset = self.settings.editor_preset;
        self.settings_ui.draft_editor_custom_name = self.settings.editor_custom_name.clone();
        self.settings_ui.draft_editor_custom_command = self.settings.editor_custom_command.clone();
        self.settings_ui.draft_editor_custom_args =
            if self.settings.editor_custom_args.trim().is_empty() {
                "{path}".to_string()
            } else {
                self.settings.editor_custom_args.clone()
            };
        self.settings_ui.editor_check_status = None;
        self.settings_ui.draft_terminal_preset = self.settings.terminal_preset;
        self.settings_ui.draft_terminal_custom_command =
            self.settings.terminal_custom_command.clone();
        self.settings_ui.draft_terminal_custom_args = self.settings.terminal_custom_args.clone();
        self.settings_ui.terminal_check_status = None;
        self.settings_ui.show_dialog = true;
    }

    pub(crate) fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.settings_ui.show_dialog {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.settings_ui.show_dialog;
        let mut save_clicked = false;
        let mut cancel_clicked = false;
        let mut test_toast_clicked = false;
        let mut draft_theme_preview_changed = false;
        let mut validate_clicked = false;
        let mut browse_exe_clicked = false;
        let mut validate_terminal_clicked = false;
        let mut browse_terminal_exe_clicked = false;
        let prev_preset = self.settings_ui.draft_editor_preset;
        let prev_terminal_preset = self.settings_ui.draft_terminal_preset;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let form_scroll_h = (screen.height() - 175.0).max(160.0);

        ui::dialog(t("Configuración", "Settings"))
            .id(egui::Id::new("settings_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .resizable(false)
            .default_width(500.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui::segmented(ui, &mut self.settings_ui.tab, [
                    (SettingsModalTab::Ui, t("Interfaz", "Interface")),
                    (SettingsModalTab::General, "General"),
                    (SettingsModalTab::Github, "GitHub"),
                    (SettingsModalTab::Tools, t("Herramientas", "Tools")),
                ]);
                ui.add_space(ui::tokens::MD);

                ScrollArea::vertical()
                    .max_height(form_scroll_h)
                    .show(ui, |ui| match self.settings_ui.tab {
                        SettingsModalTab::Ui => {
                            ui.label(ui::typography::section(t("Apariencia", "Appearance")));
                            ui.add_space(4.0);

                            let selected_theme_label = {
                                let (_, _, _, active_custom) = theme::resolve_draft_theme(
                                    self.settings_ui.draft_theme,
                                    &self.settings_ui.draft_custom_theme_id,
                                    &self.settings_ui.available_custom_themes,
                                );
                                match active_custom {
                                    Some(c) if c.id.starts_with("file:") => {
                                        format!("{} [JSON]", c.name)
                                    }
                                    Some(c) => c.name.clone(),
                                    None => match self.settings_ui.draft_theme {
                                        ThemeMode::Dark => t(
                                            "Oscuro (Predeterminado)",
                                            "Dark (Default)",
                                        )
                                        .to_string(),
                                        ThemeMode::Light => t(
                                            "Claro (Predeterminado)",
                                            "Light (Default)",
                                        )
                                        .to_string(),
                                    },
                                }
                            };

                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Tema:", "Theme:"));
                                egui::ComboBox::from_id_salt("settings_theme_mode")
                                    .width(260.0)
                                    .selected_text(selected_theme_label)
                                    .show_ui(ui, |ui| {
                                        for mode in ThemeMode::ALL {
                                            let lbl = match mode {
                                                ThemeMode::Dark => t(
                                                    "Oscuro (Predeterminado)",
                                                    "Dark (Default)",
                                                ),
                                                ThemeMode::Light => t(
                                                    "Claro (Predeterminado)",
                                                    "Light (Default)",
                                                ),
                                            };
                                            let is_sel = self.settings_ui.draft_custom_theme_id.is_empty()
                                                && self.settings_ui.draft_theme == mode;
                                            if ui.selectable_label(is_sel, lbl).clicked() {
                                                self.settings_ui.draft_theme = mode;
                                                self.settings_ui.draft_custom_theme_id.clear();
                                                draft_theme_preview_changed = true;
                                            }
                                        }

                                        let builtins: Vec<_> = self
                                            .settings_ui.available_custom_themes
                                            .iter()
                                            .filter(|c| c.id.starts_with("builtin:"))
                                            .cloned()
                                            .collect();
                                        if !builtins.is_empty() {
                                            ui.separator();
                                            ui.label(
                                                RichText::new(t(
                                                    "Temas integrados",
                                                    "Built-in themes",
                                                ))
                                                .small()
                                                .color(pal.text_muted),
                                            );
                                            for c in &builtins {
                                                let is_sel = self.settings_ui.draft_custom_theme_id == c.id;
                                                if ui.selectable_label(is_sel, &c.name).clicked() {
                                                    self.settings_ui.draft_custom_theme_id = c.id.clone();
                                                    self.settings_ui.draft_theme = c.base;
                                                    draft_theme_preview_changed = true;
                                                }
                                            }
                                        }

                                        let user_files: Vec<_> = self
                                            .settings_ui.available_custom_themes
                                            .iter()
                                            .filter(|c| c.id.starts_with("file:"))
                                            .cloned()
                                            .collect();
                                        if !user_files.is_empty() {
                                            ui.separator();
                                            ui.label(
                                                RichText::new(t(
                                                    "Temas personalizados (.json)",
                                                    "Custom themes (.json)",
                                                ))
                                                .small()
                                                .color(pal.text_muted),
                                            );
                                            for c in &user_files {
                                                let is_sel = self.settings_ui.draft_custom_theme_id == c.id;
                                                let lbl = format!("{} [JSON]", c.name);
                                                if ui.selectable_label(is_sel, lbl).clicked() {
                                                    self.settings_ui.draft_custom_theme_id = c.id.clone();
                                                    self.settings_ui.draft_theme = c.base;
                                                    draft_theme_preview_changed = true;
                                                }
                                            }
                                        }
                                    });
                            });

                            let (draft_base, draft_vis, draft_pal, draft_meta) = {
                                let (b, vis, p, opt) = theme::resolve_draft_theme(
                                    self.settings_ui.draft_theme,
                                    &self.settings_ui.draft_custom_theme_id,
                                    &self.settings_ui.available_custom_themes,
                                );
                                let meta = opt.map(|c| {
                                    (
                                        c.name.clone(),
                                        c.author.clone(),
                                        c.source_path
                                            .as_ref()
                                            .and_then(|sp| sp.file_name())
                                            .map(|n| n.to_string_lossy().into_owned()),
                                    )
                                });
                                (b, vis, p, meta)
                            };

                            ui.horizontal_wrapped(|ui| {
                                let swatches: [(&str, Color32); 8] = [
                                    (t("Panel lateral", "Sidebar panel"), draft_vis.panel_fill),
                                    (t("Tarjetas", "Cards"), draft_pal.card_bg),
                                    (
                                        t("Lienzo (Grafo / Visor)", "Canvas (Graph / Preview)"),
                                        draft_pal.canvas_bg,
                                    ),
                                    (t("Acento", "Accent"), draft_pal.accent_blue),
                                    (t("Palabras clave", "Keywords"), draft_pal.syntax_keyword),
                                    (t("Cadenas", "Strings"), draft_pal.syntax_string),
                                    (t("Agregado (+)", "Added (+)"), draft_pal.status_added),
                                    (t("Eliminado (-)", "Deleted (-)"), draft_pal.status_deleted),
                                ];
                                for (tip, col) in swatches {
                                    let (rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(14.0, 14.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(3),
                                        col,
                                    );
                                    ui.painter().rect_stroke(
                                        rect,
                                        egui::CornerRadius::same(3),
                                        Stroke::new(1.0_f32, draft_pal.card_border),
                                        egui::StrokeKind::Inside,
                                    );
                                    resp.on_hover_text(format!(
                                        "{tip}: {}",
                                        theme::format_hex_color(col)
                                    ));
                                }
                                if let Some((_name, author, file_opt)) = &draft_meta {
                                    let info = match file_opt {
                                        Some(f) => format!(
                                            "{} · {} ({f})",
                                            author,
                                            draft_base.label()
                                        ),
                                        None => format!("{} · {}", author, draft_base.label()),
                                    };
                                    ui.label(
                                        RichText::new(info).small().color(pal.text_muted),
                                    );
                                }
                            });

                            let mut do_import_theme = false;
                            let mut do_export_theme = false;
                            let mut do_open_themes_dir = false;
                            let mut do_reload_themes = false;
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .small_button(format!(
                                        "{} {}",
                                        icons::IMPORT,
                                        t("Importar .json", "Import .json")
                                    ))
                                    .on_hover_text(t(
                                        "Importar un archivo .json de tema personalizado a la carpeta de temas",
                                        "Import a custom theme .json file into the themes folder",
                                    ))
                                    .clicked()
                                {
                                    do_import_theme = true;
                                }
                                if ui
                                    .small_button(format!(
                                        "{} {}",
                                        icons::EXPORT,
                                        t("Exportar plantilla", "Export template")
                                    ))
                                    .on_hover_text(t(
                                        "Guardar una plantilla .json editable basada en el tema seleccionado",
                                        "Save an editable .json template based on the selected theme",
                                    ))
                                    .clicked()
                                {
                                    do_export_theme = true;
                                }
                                if ui
                                    .small_button(format!(
                                        "{} {}",
                                        icons::FOLDER,
                                        t("Carpeta", "Folder")
                                    ))
                                    .on_hover_text(t(
                                        "Abrir carpeta de temas para crear o editar archivos .json",
                                        "Open themes folder to create or edit .json files",
                                    ))
                                    .clicked()
                                {
                                    do_open_themes_dir = true;
                                }
                                if ui
                                    .small_button(format!(
                                        "{} {}",
                                        icons::REFRESH,
                                        t("Recargar", "Reload")
                                    ))
                                    .on_hover_text(t(
                                        "Volver a escanear los archivos .json en la carpeta de temas",
                                        "Re-scan .json files in the themes folder",
                                    ))
                                    .clicked()
                                {
                                    do_reload_themes = true;
                                }
                            });

                            if do_import_theme
                                && let Some(src_path) = platform::select_import_theme_path()
                            {
                                match theme::import_theme_file_to_dir(&src_path, &db::themes_dir())
                                {
                                        Ok(imported) => {
                                            self.settings_ui.available_custom_themes =
                                                theme::load_all_themes(&db::themes_dir());
                                            self.settings_ui.draft_custom_theme_id = imported.id.clone();
                                            self.settings_ui.draft_theme = imported.base;
                                            draft_theme_preview_changed = true;
                                            let msg = if i18n::is_es() {
                                                format!(
                                                    "Tema '{}' importado. Pulsa Guardar para aplicarlo.",
                                                    imported.name
                                                )
                                            } else {
                                                format!(
                                                    "Theme '{}' imported. Click Save to apply it.",
                                                    imported.name
                                                )
                                            };
                                            self.settings_ui.theme_loader_feedback = Some((false, msg));
                                        }
                                    Err(e) => {
                                        self.settings_ui.theme_loader_feedback = Some((true, e));
                                    }
                                }
                            }
                            if do_export_theme {
                                let (export_name, export_author, suggested_file) =
                                    match &draft_meta {
                                        Some((n, a, _)) => (
                                            format!("{n} Custom"),
                                            a.clone(),
                                            format!(
                                                "{}-custom.json",
                                                n.to_ascii_lowercase().replace(' ', "-")
                                            ),
                                        ),
                                        None => (
                                            format!("My {} Theme", draft_base.label()),
                                            "User".to_string(),
                                            format!("my-{}-theme.json", draft_base.as_str()),
                                        ),
                                    };
                                if let Some(dest_path) =
                                    platform::select_export_theme_path(&suggested_file)
                                {
                                    let json = theme::export_theme_template_json(
                                        &export_name,
                                        &export_author,
                                        draft_base,
                                        &draft_vis,
                                        &draft_pal,
                                    );
                                    match std::fs::write(&dest_path, json.as_bytes()) {
                                        Ok(()) => {
                                            let msg = if i18n::is_es() {
                                                format!(
                                                    "Plantilla guardada en {}",
                                                    dest_path.display()
                                                )
                                            } else {
                                                format!(
                                                    "Template saved to {}",
                                                    dest_path.display()
                                                )
                                            };
                                            self.settings_ui.theme_loader_feedback = Some((false, msg));
                                        }
                                        Err(e) => {
                                            self.settings_ui.theme_loader_feedback =
                                                Some((true, e.to_string()));
                                        }
                                    }
                                }
                            }
                            if do_open_themes_dir {
                                let dir = db::themes_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                platform::open_in_explorer(&dir.to_string_lossy());
                            }
                            if do_reload_themes {
                                self.settings_ui.available_custom_themes =
                                    theme::load_all_themes(&db::themes_dir());
                                let user_count = self
                                    .settings_ui.available_custom_themes
                                    .iter()
                                    .filter(|c| c.id.starts_with("file:"))
                                    .count();
                                draft_theme_preview_changed = true;
                                let msg = if i18n::is_es() {
                                    format!("{user_count} tema(s) .json cargado(s) desde disco.")
                                } else {
                                    format!("{user_count} .json theme(s) loaded from disk.")
                                };
                                self.settings_ui.theme_loader_feedback = Some((false, msg));
                            }

                            if let Some((is_err, msg)) = &self.settings_ui.theme_loader_feedback {
                                let col = if *is_err { pal.error_fg } else { pal.success_fg };
                                ui.colored_label(col, msg);
                            }

                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Idioma:", "Language:"));
                                egui::ComboBox::from_id_salt("settings_app_language")
                                    .width(220.0)
                                    .selected_text(self.settings_ui.draft_language.label())
                                    .show_ui(ui, |ui| {
                                        for lang in AppLanguage::ALL {
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_language,
                                                lang,
                                                lang.label(),
                                            );
                                        }
                                    });
                            });
                            if self.settings_ui.draft_language == AppLanguage::Auto {
                                let detected = i18n::detect_os_language().native_name();
                                let hint = if i18n::is_es() {
                                    format!("Idioma detectado del SO: {detected}")
                                } else {
                                    format!("Detected OS language: {detected}")
                                };
                                ui.label(RichText::new(hint).small().color(pal.text_muted));
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Escala de interfaz:", "UI scale:"));
                                let current_label = if self.settings_ui.draft_ui_scale_percent == 100 {
                                    t("100% (Predeterminado)", "100% (Default)").to_string()
                                } else {
                                    format!("{}%", self.settings_ui.draft_ui_scale_percent)
                                };
                                egui::ComboBox::from_id_salt("settings_ui_scale")
                                    .width(190.0)
                                    .selected_text(current_label)
                                    .show_ui(ui, |ui| {
                                        for preset in db::UI_SCALE_PRESETS {
                                            let label = if preset == 100 {
                                                t("100% (Predeterminado)", "100% (Default)")
                                                    .to_string()
                                            } else {
                                                format!("{preset}%")
                                            };
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_ui_scale_percent,
                                                preset,
                                                label,
                                            );
                                        }
                                    });
                                ui.label(
                                    RichText::new(format!("{CMD_KEY} + / - / 0"))
                                        .small()
                                        .color(pal.text_muted),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Vista de diferencias:", "Diff view:"));
                                egui::ComboBox::from_id_salt("settings_diff_view_mode")
                                    .width(230.0)
                                    .selected_text(self.settings_ui.draft_diff_view_mode.label())
                                    .show_ui(ui, |ui| {
                                        for mode in DiffViewMode::ALL {
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_diff_view_mode,
                                                mode,
                                                mode.label(),
                                            );
                                        }
                                    });
                            });
                            if self.settings_ui.draft_diff_view_mode == DiffViewMode::Auto {
                                ui.label(
                                    RichText::new(t(
                                        "Usa vista Unificada (1 columna) en ventanas angostas (< 920 px) como laptop.",
                                        "Uses Unified (1 column) view on narrow windows (< 920 px) such as laptops.",
                                    ))
                                        .small()
                                        .color(pal.text_muted),
                                );
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Botones de barra:", "Toolbar buttons:"));
                                egui::ComboBox::from_id_salt("settings_toolbar_density")
                                    .width(230.0)
                                    .selected_text(self.settings_ui.draft_toolbar_density.label())
                                    .show_ui(ui, |ui| {
                                        for density in ToolbarDensity::ALL {
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_toolbar_density,
                                                density,
                                                density.label(),
                                            );
                                        }
                                    });
                            });
                            if self.settings_ui.draft_toolbar_density == ToolbarDensity::Auto {
                                ui.label(
                                    RichText::new(t(
                                        "Compacta automáticamente botones a solo iconos con tooltip en pantallas modestas.",
                                        "Automatically compacts buttons to icons with tooltips on smaller screens.",
                                    ))
                                        .small()
                                        .color(pal.text_muted),
                                );
                            }
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut self.settings_ui.draft_search_file_preview,
                                t(
                                    "Mostrar visualizador de archivos en Buscar texto",
                                    "Show file preview viewer in Text Search",
                                ),
                            )
                            .on_hover_text(t(
                                "Activa o desactiva el panel dividido con vista previa de código al buscar texto",
                                "Enable or disable the split code preview panel in Text Search",
                            ));

                            ui.add_space(8.0);
                            ui.separator();
                            ui.label(ui::typography::section(t("Notificaciones", "Notifications")));
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Posición:", "Position:"));
                                egui::ComboBox::from_id_salt("settings_toast_position")
                                    .width(230.0)
                                    .selected_text(self.settings_ui.draft_toast_position.label())
                                    .show_ui(ui, |ui| {
                                        for pos in ToastPosition::ALL {
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_toast_position,
                                                pos,
                                                pos.label(),
                                            );
                                        }
                                    });
                            });
                            let default_toast_bg = theme::resolve_draft_theme(
                                self.settings_ui.draft_theme,
                                &self.settings_ui.draft_custom_theme_id,
                                &self.settings_ui.available_custom_themes,
                            )
                            .2
                            .toast_bg;
                            let cur_toast_color =
                                parse_hex_color(&self.settings_ui.draft_toast_color).unwrap_or(default_toast_bg);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Color de fondo:", "Background color:"));
                                let mut rgb = [
                                    cur_toast_color.r(),
                                    cur_toast_color.g(),
                                    cur_toast_color.b(),
                                ];
                                if ui.color_edit_button_srgb(&mut rgb).changed() {
                                    self.settings_ui.draft_toast_color =
                                        format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                                }
                                let color_text = if self.settings_ui.draft_toast_color.trim().is_empty() {
                                    t("Predeterminado del tema", "Theme default")
                                } else {
                                    self.settings_ui.draft_toast_color.as_str()
                                };
                                ui.label(RichText::new(color_text).small().color(pal.text_muted));
                                if !self.settings_ui.draft_toast_color.trim().is_empty()
                                    && ui.small_button(t("Restablecer", "Reset")).clicked()
                                {
                                    self.settings_ui.draft_toast_color.clear();
                                }
                                if ui
                                    .small_button(t("Probar", "Test"))
                                    .on_hover_text(t(
                                        "Mostrar una notificación de ejemplo con esta posición y color",
                                        "Show a sample notification with this position and color",
                                    ))
                                    .clicked()
                                {
                                    test_toast_clicked = true;
                                }
                            });
                        }
                        SettingsModalTab::General => {
                            ui.label(ui::typography::section(t("Comportamiento", "Behavior")));
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Atajo de merge rápido:", "Quick merge shortcut:"));
                                let label = |key: &str| if key == "disabled" { t("Desactivado", "Disabled").to_string() } else { format!("{CMD_KEY} + Shift + {key}") };
                                egui::ComboBox::from_id_salt("quick_merge_shortcut")
                                    .selected_text(label(&self.settings_ui.draft_quick_merge_key))
                                    .show_ui(ui, |ui| {
                                        for key in ["M", "G", "J", "disabled"] {
                                            ui.selectable_value(&mut self.settings_ui.draft_quick_merge_key, key.to_string(), label(key));
                                        }
                                    });
                            });
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut self.settings_ui.draft_remember_session,
                                t(
                                    "Recordar sesión al iniciar (reabrir último proyecto)",
                                    "Remember session on startup (reopen last project)",
                                ),
                            );
                            ui.checkbox(
                                &mut self.settings_ui.draft_auto_refresh,
                                t(
                                    "Auto-refrescar cambios al enfocar la ventana",
                                    "Auto-refresh changes when focusing the window",
                                ),
                            );
                            ui.checkbox(
                                &mut self.settings_ui.draft_show_staged_feature,
                                t(
                                    "Mostrar botón y panel de Preparados / Commit",
                                    "Show Staged / Commit button and panel",
                                ),
                            );
                            ui.checkbox(
                                &mut self.settings_ui.draft_enable_remote_branch_actions,
                                t(
                                    "Habilitar acciones de red remotas (push, pull, fetch, ramas remotas)",
                                    "Enable remote network actions (push, pull, fetch, remote branches)",
                                ),
                            );

                            ui.add_space(8.0);
                            ui.separator();
                            ui.label(ui::typography::section(t("Paginación", "Pagination")));
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t(
                                    "Cambios mostrados por página:",
                                    "Changes shown per page:",
                                ));
                                ui.add(egui::DragValue::new(&mut self.settings_ui.draft_page_size).range(1..=200));
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t(
                                    "Commits mostrados por página (Git Log):",
                                    "Commits shown per page (Git Log):",
                                ));
                                ui.add(
                                    egui::DragValue::new(&mut self.settings_ui.draft_log_page_size).range(1..=100),
                                );
                            });
                        }
                        SettingsModalTab::Github => {
                            ui.label(ui::typography::section("GitHub CLI"));
                            ui.add_space(4.0);
                            ui.add_enabled_ui(self.settings_ui.draft_enable_remote_branch_actions, |ui| {
                                ui.checkbox(
                                    &mut self.settings_ui.draft_show_github_cli_account,
                                    t("Mostrar cuenta activa de GitHub CLI (github.com)", "Show active GitHub CLI account (github.com)"),
                                ).on_hover_text(t(
                                    "Consulta gh al recuperar el foco. Git puede usar credenciales diferentes, por ejemplo SSH.",
                                    "Checks gh when the window regains focus. Git may use different credentials, for example SSH.",
                                ));
                            });

                            ui.label(t(
                                "La cuenta se consulta al recuperar el foco si el auto-refresco está activo, y también se puede actualizar manualmente. Git puede usar otras credenciales, como SSH.",
                                "The account is checked on focus when auto-refresh is enabled and can also be refreshed manually. Git may use other credentials, such as SSH.",
                            ));
                            if !self.settings_ui.draft_enable_remote_branch_actions {
                                ui.label(t(
                                    "Activa las acciones de red en General para mostrar la cuenta.",
                                    "Enable network actions in General to show the account.",
                                ));
                            }
                        }
                        SettingsModalTab::Tools => {
                            ui.label(ui::typography::section(t("Editor externo", "External editor")));
                            ui.add_space(4.0);

                            ui.horizontal_wrapped(|ui| {
                                ui.label(t("Editor:", "Editor:"));
                                egui::ComboBox::from_id_salt("settings_editor_preset")
                                    .width(240.0)
                                    .selected_text(self.settings_ui.draft_editor_preset.label())
                                    .show_ui(ui, |ui| {
                                        for preset in EditorPreset::ALL {
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_editor_preset,
                                                preset,
                                                preset.label(),
                                            );
                                        }
                                    });
                            });

                            if self.settings_ui.draft_editor_preset != prev_preset {
                                self.settings_ui.editor_check_status = None;
                            }

                            if self.settings_ui.draft_editor_preset == EditorPreset::Custom {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t("Nombre:", "Name:"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.settings_ui.draft_editor_custom_name)
                                            .hint_text(t("Ej. JetBrains Fleet", "e.g. JetBrains Fleet"))
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t("Comando o ruta:", "Command or path:"));
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.settings_ui.draft_editor_custom_command,
                                        )
                                        .hint_text(t(
                                            "Ej. code, nvim o C:\\ruta\\editor.exe",
                                            "e.g. code, nvim, or C:\\path\\editor.exe",
                                        ))
                                        .desired_width(210.0),
                                    );
                                    if ui.button(t("Examinar...", "Browse...")).clicked() {
                                        browse_exe_clicked = true;
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t("Argumentos:", "Arguments:"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.settings_ui.draft_editor_custom_args)
                                            .hint_text("{path}")
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            }

                            if self.settings_ui.draft_editor_preset != EditorPreset::None {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button(t("Validar", "Validate")).clicked() {
                                        validate_clicked = true;
                                    }
                                    if let Some((ok, msg)) = &self.settings_ui.editor_check_status {
                                        let color = if *ok { pal.success_fg } else { pal.error_fg };
                                        ui.colored_label(color, msg);
                                    }
                                });
                            }

                            ui.add_space(8.0);
                            ui.separator();
                            ui.label(ui::typography::section(t("Terminal externa", "External terminal")));
                            ui.add_space(4.0);

                            ui.horizontal_wrapped(|ui| {
                                ui.label("Terminal:");
                                egui::ComboBox::from_id_salt("settings_terminal_preset")
                                    .width(240.0)
                                    .selected_text(self.settings_ui.draft_terminal_preset.label())
                                    .show_ui(ui, |ui| {
                                        for &preset in TerminalPreset::available_for_os() {
                                            ui.selectable_value(
                                                &mut self.settings_ui.draft_terminal_preset,
                                                preset,
                                                preset.label(),
                                            );
                                        }
                                    });
                            });

                            if self.settings_ui.draft_terminal_preset != prev_terminal_preset {
                                self.settings_ui.terminal_check_status = None;
                            }

                            if self.settings_ui.draft_terminal_preset == TerminalPreset::Custom {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t("Comando o ruta:", "Command or path:"));
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.settings_ui.draft_terminal_custom_command,
                                        )
                                        .hint_text(t(
                                            "Ej. wt.exe, pwsh, alacritty o ruta al ejecutable",
                                            "e.g. wt.exe, pwsh, alacritty, or executable path",
                                        ))
                                        .desired_width(210.0),
                                    );
                                    if ui.button(t("Examinar...", "Browse...")).clicked() {
                                        browse_terminal_exe_clicked = true;
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t("Argumentos:", "Arguments:"));
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.settings_ui.draft_terminal_custom_args,
                                        )
                                        .hint_text(t(
                                            "Opcional (usa la carpeta del proyecto por defecto; soporta {path})",
                                            "Optional (uses project folder by default; supports {path})",
                                        ))
                                        .desired_width(f32::INFINITY),
                                    );
                                });
                            }

                            if self.settings_ui.draft_terminal_preset != TerminalPreset::None {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button(t("Validar", "Validate")).clicked() {
                                        validate_terminal_clicked = true;
                                    }
                                    if let Some((ok, msg)) = &self.settings_ui.terminal_check_status {
                                        let color = if *ok { pal.success_fg } else { pal.error_fg };
                                        ui.colored_label(color, msg);
                                    }
                                });
                            }
                        }
                    });

                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.add(ui::Button::primary(t("Guardar", "Save"), &pal)).clicked() {
                        save_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{APP_NAME} v{APP_VERSION}"))
                                .small()
                                .color(pal.text_muted),
                        );
                    });
                });
            });

        if browse_exe_clicked && let Some(exe) = platform::select_executable_dialog() {
            self.settings_ui.draft_editor_custom_command = exe;
            self.settings_ui.editor_check_status = None;
        }

        if browse_terminal_exe_clicked
            && let Some(exe) = platform::select_terminal_executable_dialog()
        {
            self.settings_ui.draft_terminal_custom_command = exe;
            self.settings_ui.terminal_check_status = None;
        }

        if validate_clicked {
            let cmd = match self.settings_ui.draft_editor_preset {
                EditorPreset::None => "",
                EditorPreset::Custom => self.settings_ui.draft_editor_custom_command.trim(),
                preset => preset.default_command(),
            };
            if cmd.is_empty() {
                self.settings_ui.editor_check_status = Some((
                    false,
                    t(
                        "Ingresa un comando o ejecutable.",
                        "Enter a command or executable.",
                    )
                    .to_string(),
                ));
            } else if platform::check_editor_available(cmd) {
                self.settings_ui.editor_check_status = Some((
                    true,
                    format!("{} {} ({cmd})", icons::CHECK, t("Disponible", "Available")),
                ));
            } else {
                self.settings_ui.editor_check_status = Some((
                    false,
                    if i18n::is_es() {
                        format!("No se encontró '{cmd}' en PATH o disco.")
                    } else {
                        format!("'{cmd}' was not found in PATH or on disk.")
                    },
                ));
            }
        }

        if validate_terminal_clicked {
            match platform::check_terminal_available(
                self.settings_ui.draft_terminal_preset,
                &self.settings_ui.draft_terminal_custom_command,
            ) {
                Ok(resolved) => {
                    self.settings_ui.terminal_check_status = Some((
                        true,
                        format!(
                            "{} {} ({resolved})",
                            icons::CHECK,
                            t("Disponible", "Available")
                        ),
                    ));
                }
                Err(msg) => {
                    self.settings_ui.terminal_check_status = Some((false, msg));
                }
            }
        }

        if test_toast_clicked {
            self.show_toast(t(
                "Notificación de prueba: así se mostrarán los mensajes largos cuando realices acciones en tus repositorios.",
                "Sample notification: this is how long messages will look when you perform actions in your repositories.",
            ));
        }

        if cancel_clicked || !open {
            self.settings_ui.show_dialog = false;
            self.restore_settings_theme_preview();
            self.apply_active_theme(ctx);
        } else if save_clicked {
            self.settings.diff_page_size = self.settings_ui.draft_page_size.clamp(1, 200);
            self.settings.log_page_size = self.settings_ui.draft_log_page_size.clamp(1, 100);
            self.settings.auto_refresh = self.settings_ui.draft_auto_refresh;
            self.settings.show_staged_feature = self.settings_ui.draft_show_staged_feature;
            self.settings.enable_remote_branch_actions =
                self.settings_ui.draft_enable_remote_branch_actions;
            self.settings.show_github_cli_account = self.settings_ui.draft_show_github_cli_account;
            if !self.settings.enable_remote_branch_actions {
                self.branches.confirm_pull = None;
                self.branches.confirm_push = None;
                self.branches.remote_sync_error = None;
                self.branches.remote_sync_fallback_cmd = None;
            }
            if !self.settings.show_staged_feature {
                self.staging.show_panel = false;
                self.changes.stage_filter = StageFilter::All;
            }
            self.settings.remember_session = self.settings_ui.draft_remember_session;
            self.settings.language = self.settings_ui.draft_language;
            i18n::set_current_lang(self.settings.language.resolve());
            self.settings.theme = self.settings_ui.draft_theme;
            self.settings.custom_theme_id = self.settings_ui.draft_custom_theme_id.clone();
            self.settings_ui.theme_before_preview = None;
            self.settings.ui_scale_percent =
                db::normalize_ui_scale_percent(self.settings_ui.draft_ui_scale_percent);
            self.settings_ui.draft_ui_scale_percent = self.settings.ui_scale_percent;
            self.settings.quick_merge_key = self.settings_ui.draft_quick_merge_key.clone();
            self.settings.diff_view_mode = self.settings_ui.draft_diff_view_mode;
            self.settings.toolbar_density = self.settings_ui.draft_toolbar_density;
            self.settings.search_file_preview = self.settings_ui.draft_search_file_preview;
            self.search.show_preview = self.settings_ui.draft_search_file_preview;
            self.settings.toast_position = self.settings_ui.draft_toast_position;
            self.settings.toast_color = self.settings_ui.draft_toast_color.trim().to_string();
            self.settings.editor_preset = self.settings_ui.draft_editor_preset;
            self.settings.editor_custom_name =
                self.settings_ui.draft_editor_custom_name.trim().to_string();
            self.settings.editor_custom_command = self
                .settings_ui
                .draft_editor_custom_command
                .trim()
                .to_string();
            self.settings.editor_custom_args =
                if self.settings_ui.draft_editor_custom_args.trim().is_empty() {
                    "{path}".to_string()
                } else {
                    self.settings_ui.draft_editor_custom_args.trim().to_string()
                };
            self.settings.terminal_preset = self.settings_ui.draft_terminal_preset;
            self.settings.terminal_custom_command = self
                .settings_ui
                .draft_terminal_custom_command
                .trim()
                .to_string();
            self.settings.terminal_custom_args = self
                .settings_ui
                .draft_terminal_custom_args
                .trim()
                .to_string();
            self.apply_ui_scale(ctx);
            self.apply_active_theme(ctx);
            if let Err(e) = self.db.save_settings(&self.settings) {
                self.error = Some(e);
            }
            self.changes.visible_working_count = self.settings.diff_page_size;
            self.settings_ui.show_dialog = false;
            self.show_toast(t("Configuración guardada", "Settings saved"));
        } else {
            if draft_theme_preview_changed {
                let preview_id = self.settings_ui.draft_custom_theme_id.clone();
                self.settings.theme = theme::resolve_draft_theme(
                    self.settings_ui.draft_theme,
                    &preview_id,
                    &self.settings_ui.available_custom_themes,
                )
                .0;
                self.apply_theme_selection(ctx, self.settings_ui.draft_theme, &preview_id);
            }
            self.settings_ui.show_dialog = open;
        }
    }
}
