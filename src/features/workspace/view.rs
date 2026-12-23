use eframe::egui::{self, Color32, RichText, ScrollArea, Stroke};

use crate::app::GitDiffApp;
use crate::features::branches::SwitchBranchConfirmState;
use crate::features::workspace::{
    PRESET_COLORS, ProjectItem, ProjectModalMode, parse_hex_color, project_display_title,
    project_subtitle,
};
use crate::i18n::{self, t};
use crate::icons;
use crate::persistence::ProjectRecord;
use crate::platform::CMD_KEY;
use crate::theme;
use crate::ui;

impl GitDiffApp {
    pub(crate) fn render_sidebar(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);

        let screen = ctx.screen_rect();
        let narrow = screen.width() < ui::sidebar::NARROW_WIDTH;
        let popup_id = egui::Id::new(ui::sidebar::POPUP_KEY);
        let mut popup_open = ctx.data(|data| data.get_temp::<bool>(popup_id).unwrap_or(false));
        if self.settings.sidebar_collapsed || narrow {
            egui::SidePanel::left("repos_panel_collapsed")
                .resizable(false)
                .exact_width(42.0)
                .show(ctx, |ui| {
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::CHEVRON_RIGHT, true))
                            .on_hover_text(if i18n::is_es() {
                                format!("Expandir lista de proyectos ({CMD_KEY}+B)")
                            } else {
                                format!("Expand project list ({CMD_KEY}+B)")
                            })
                            .clicked()
                        {
                            if narrow {
                                popup_open = !popup_open;
                            } else {
                                self.toggle_sidebar_collapsed();
                            }
                        }
                        ui.separator();
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::ADD, true))
                            .on_hover_text(t("Agregar proyecto", "Add project"))
                            .clicked()
                        {
                            self.start_add_project_flow(ctx);
                        }
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::REFRESH, true))
                            .on_hover_text(t("Recargar", "Reload"))
                            .clicked()
                        {
                            self.reload_projects();
                            if self.workspace.selected_project_id.is_some() {
                                self.refresh_current_project(true, Some(ctx));
                            }
                        }
                        let next_theme = theme::effective_base_mode(self.settings.theme).toggle();
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::COLOR_MODE, true))
                            .on_hover_text(if i18n::is_es() {
                                format!("Cambiar a tema {}", next_theme.label())
                            } else {
                                format!("Switch to {} theme", next_theme.label())
                            })
                            .clicked()
                        {
                            self.settings.theme = next_theme;
                            self.settings.custom_theme_id.clear();
                            self.apply_active_theme(ctx);
                            let _ = self.db.set_setting("theme", next_theme.as_str());
                            let _ = self.db.set_setting("custom_theme_id", "");
                        }
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::GEAR, true))
                            .on_hover_text(t("Configuración", "Settings"))
                            .clicked()
                        {
                            self.open_settings_modal();
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("{}", self.workspace.projects.len()))
                                .small()
                                .color(pal.text_muted),
                        )
                        .on_hover_text(if i18n::is_es() {
                            format!("{} proyecto(s) agregado(s)", self.workspace.projects.len())
                        } else {
                            format!("{} project(s) added", self.workspace.projects.len())
                        });
                    });
                });
            if !narrow || !popup_open {
                ctx.data_mut(|data| data.insert_temp(popup_id, false));
                return;
            }
        }

        let max_sidebar_w = (screen.width() * 0.36).max(178.0);
        let mut render_projects = |ui: &mut egui::Ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(ui::typography::section(t("Proyectos", "Projects")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(ui::toolbar::toolbar_button(icons::CHEVRON_LEFT, true).compact())
                        .on_hover_text(if i18n::is_es() {
                            format!("Colapsar lista de proyectos ({CMD_KEY}+B)")
                        } else {
                            format!("Collapse project list ({CMD_KEY}+B)")
                        })
                        .clicked()
                    {
                        if narrow {
                            popup_open = false;
                        } else {
                            self.toggle_sidebar_collapsed();
                        }
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = ui::tokens::XS;
                if ui
                    .add(ui::Button::primary(
                        format!("{} {}", icons::ADD, t("Agregar proyecto", "Add project")),
                        &pal,
                    ))
                    .clicked()
                {
                    self.start_add_project_flow(ctx);
                }
                if ui
                    .add(ui::toolbar::toolbar_button(icons::REFRESH, true))
                    .on_hover_text(t("Recargar", "Reload"))
                    .clicked()
                {
                    self.reload_projects();
                    if self.workspace.selected_project_id.is_some() {
                        self.refresh_current_project(true, Some(ctx));
                    }
                }
                let next_theme = theme::effective_base_mode(self.settings.theme).toggle();
                if ui
                    .add(ui::toolbar::toolbar_button(icons::COLOR_MODE, true))
                    .on_hover_text(if i18n::is_es() {
                        format!("Cambiar a tema {}", next_theme.label())
                    } else {
                        format!("Switch to {} theme", next_theme.label())
                    })
                    .clicked()
                {
                    self.settings.theme = next_theme;
                    self.settings.custom_theme_id.clear();
                    self.apply_active_theme(ctx);
                    let _ = self.db.set_setting("theme", next_theme.as_str());
                    let _ = self.db.set_setting("custom_theme_id", "");
                }
                if ui
                    .add(ui::toolbar::toolbar_button(icons::GEAR, true))
                    .on_hover_text(t("Configuración", "Settings"))
                    .clicked()
                {
                    self.open_settings_modal();
                }
            });

            ui.add_space(4.0);
            let search_w = ui.available_width();
            ui::search_input_with_icon(
                ui,
                egui::Id::new("project_search_input"),
                &mut self.workspace.repo_search,
                t("Buscar proyectos", "Search projects"),
                search_w,
                28.0,
                None,
                &pal,
            )
            .on_hover_text(t(
                "Buscar por alias, etiqueta, ruta o rama",
                "Search by alias, tag, path, or branch",
            ));

            if !self.workspace.cached_unique_tags.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let all_selected = self.workspace.selected_tag_filter.is_none();
                    if ui
                        .selectable_label(all_selected, t("Todas", "All"))
                        .clicked()
                    {
                        self.workspace.selected_tag_filter = None;
                    }
                    for tag in &self.workspace.cached_unique_tags {
                        let is_active = self.workspace.selected_tag_filter.as_deref() == Some(tag);
                        if ui.selectable_label(is_active, tag).clicked() {
                            self.workspace.selected_tag_filter =
                                if is_active { None } else { Some(tag.clone()) };
                        }
                    }
                });
            }

            ui.add_space(ui::tokens::SM);

            let q = self.workspace.repo_search.trim().to_lowercase();
            let filtered_indices: Vec<usize> = self
                .workspace
                .projects
                .iter()
                .enumerate()
                .filter_map(|(idx, p)| {
                    if let Some(tag_filter) = &self.workspace.selected_tag_filter
                        && p.record.tag.trim() != tag_filter
                    {
                        return None;
                    }
                    if q.is_empty() {
                        return Some(idx);
                    }
                    let matched = p.record.name.to_lowercase().contains(&q)
                        || p.record.path.to_lowercase().contains(&q)
                        || p.record.alias.to_lowercase().contains(&q)
                        || p.record.tag.to_lowercase().contains(&q)
                        || p.branch
                            .as_deref()
                            .is_some_and(|b| b.to_lowercase().contains(&q));
                    if matched { Some(idx) } else { None }
                })
                .collect();

            let mut to_select: Option<i64> = None;
            let mut to_toggle_fav: Option<i64> = None;
            let mut to_edit_meta: Option<ProjectRecord> = None;
            let mut to_confirm_delete: Option<ProjectRecord> = None;
            let mut to_relocate: Option<i64> = None;

            ScrollArea::vertical().show(ui, |ui| {
                if self.workspace.projects.is_empty() {
                    ui.label(
                        RichText::new(t(
                            "Aún no tienes proyectos. Pulsa \"+ Agregar proyecto\" para empezar.",
                            "No projects yet. Click \"+ Add project\" to get started.",
                        ))
                        .color(pal.text_muted),
                    );
                } else if filtered_indices.is_empty() {
                    ui.label(
                        RichText::new(t(
                            "Ningún proyecto coincide con el filtro.",
                            "No project matches the filter.",
                        ))
                        .color(pal.text_muted),
                    );
                }

                for &idx in &filtered_indices {
                    let item = &self.workspace.projects[idx];
                    let rec = &item.record;
                    let is_selected = self.workspace.selected_project_id == Some(rec.id);
                    let accent = parse_hex_color(&rec.color);

                    let title = project_display_title(rec, &self.workspace.cached_duplicate_names);
                    let row = ui::sidebar::project_row(
                        ui,
                        rec.id,
                        &title,
                        is_selected,
                        &pal,
                        |ui, show_actions| {
                            ui.horizontal(|ui| {
                                let color = if item.exists_on_disk {
                                    accent.unwrap_or(pal.text_muted)
                                } else {
                                    pal.warn_box_border
                                };
                                if is_selected && self.is_loading_repo {
                                    ui.add(egui::Spinner::new().size(11.0));
                                } else {
                                    let (indicator, _) = ui.allocate_exact_size(
                                        egui::vec2(8.0, 8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(indicator.center(), 3.0, color);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        if show_actions {
                                            if ui
                                                .add(
                                                    ui::Button::icon(
                                                        icons::CLOSE,
                                                        t("Quitar de la lista", "Remove from list"),
                                                    )
                                                    .compact(),
                                                )
                                                .clicked()
                                            {
                                                to_confirm_delete = Some(rec.clone());
                                            }
                                            if ui
                                                .add(
                                                    ui::Button::icon(
                                                        icons::EDIT,
                                                        t(
                                                            "Editar alias y etiqueta",
                                                            "Edit alias and tag",
                                                        ),
                                                    )
                                                    .compact(),
                                                )
                                                .clicked()
                                            {
                                                to_edit_meta = Some(rec.clone());
                                            }
                                            let star = if rec.is_favorite {
                                                icons::STAR_FULL
                                            } else {
                                                icons::STAR_EMPTY
                                            };
                                            if ui
                                                .add(
                                                    ui::Button::icon(
                                                        star,
                                                        t("Cambiar favorito", "Toggle favorite"),
                                                    )
                                                    .compact(),
                                                )
                                                .clicked()
                                            {
                                                to_toggle_fav = Some(rec.id);
                                            }
                                        } else {
                                            if let Some(cnt) =
                                                item.changed_count.filter(|&cnt| cnt > 0)
                                            {
                                                ui::count_badge(ui, cnt, is_selected, &pal)
                                                    .on_hover_text(t(
                                                        "Archivos con cambios",
                                                        "Changed files",
                                                    ));
                                            }
                                            if rec.is_favorite
                                                && ui
                                                    .add(
                                                        ui::Button::icon(
                                                            icons::STAR_FULL,
                                                            t(
                                                                "Cambiar favorito",
                                                                "Toggle favorite",
                                                            ),
                                                        )
                                                        .compact(),
                                                    )
                                                    .clicked()
                                            {
                                                to_toggle_fav = Some(rec.id);
                                            }
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&title).strong(),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                            if let Some(sub) =
                                project_subtitle(rec, &self.workspace.cached_duplicate_names)
                            {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sub).small().color(pal.text_muted),
                                    )
                                    .truncate(),
                                );
                            }
                            if !item.exists_on_disk {
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        pal.warn_box_fg,
                                        t("No encontrado", "Not found"),
                                    );
                                    if ui
                                        .add(
                                            ui::Button::new(
                                                t("Reubicar", "Relocate"),
                                                ui::Variant::Secondary,
                                            )
                                            .compact(),
                                        )
                                        .clicked()
                                    {
                                        to_relocate = Some(rec.id);
                                    }
                                });
                            }
                            ui.horizontal_wrapped(|ui| {
                                if !rec.tag.is_empty() {
                                    ui::badge(
                                        ui,
                                        RichText::new(&rec.tag),
                                        pal.ref_local_bg,
                                        pal.ref_fg,
                                    );
                                }
                                if let Some(branch) = &item.branch {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{} {branch}",
                                                icons::GIT_BRANCH
                                            ))
                                            .small()
                                            .color(pal.text_muted),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(branch);
                                }
                            });
                        },
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(&rec.path);
                    if row.clicked() {
                        to_select = Some(rec.id);
                    }
                }
            });

            if let Some(id) = to_toggle_fav {
                if let Err(e) = self.db.toggle_favorite(id) {
                    self.error = Some(e);
                } else {
                    self.reload_projects();
                }
            }
            if let Some(rec) = to_edit_meta {
                self.open_edit_project_modal(&rec);
            }
            if let Some(rec) = to_confirm_delete {
                self.workspace.confirm_delete_project = Some(rec);
            }
            if let Some(id) = to_relocate {
                self.relocate_project(id, ctx);
            }
            if let Some(id) = to_select {
                self.select_project(id, Some(ctx));
                if narrow {
                    popup_open = false;
                }
            }
        };

        if narrow {
            ui::dialog(t("Lista de proyectos", "Project list"))
                .id(egui::Id::new("narrow_project_list"))
                .anchor(egui::Align2::LEFT_TOP, egui::vec2(50.0, 8.0))
                .default_width(ui::tokens::SIDEBAR_WIDTH.min(screen.width() - 90.0))
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_height((screen.height() - 68.0).max(120.0));
                    render_projects(ui);
                });
            ctx.data_mut(|data| data.insert_temp(popup_id, popup_open));
        } else {
            egui::SidePanel::left("repos_panel")
                .default_width(ui::tokens::SIDEBAR_WIDTH)
                .min_width(178.0)
                .max_width(max_sidebar_w)
                .show(ctx, render_projects);
        }
    }

    pub(crate) fn render_topbar_project_info(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        item: &ProjectItem,
        pal: &theme::ThemePalette,
        compact: bool,
    ) {
        let rec = &item.record;
        let repo_path = rec.path.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = ui::tokens::XS;
            let project_name = project_display_title(rec, &self.workspace.cached_duplicate_names);
            if ui
                .add(
                    egui::Button::new(RichText::new(project_name).heading())
                        .frame(false)
                        .truncate(),
                )
                .on_hover_text(format!(
                    "{}\n{}",
                    rec.path,
                    t("Clic para copiar la ruta", "Click to copy path")
                ))
                .clicked()
            {
                ctx.copy_text(rec.path.clone());
                self.show_toast(t("Ruta del repositorio copiada", "Repository path copied"));
            }
            if !rec.tag.is_empty() {
                let bg = parse_hex_color(&rec.color).unwrap_or(pal.ref_local_bg);
                ui::badge(ui, RichText::new(&rec.tag), bg, theme::readable_on(bg));
            }
            if let Some(branch) = &item.branch {
                let mut branches_hover = t(
                    "Gestionar ramas, tags y remotos (crear, renombrar, eliminar)",
                    "Manage branches, tags, and remotes (create, rename, delete)",
                )
                .to_string();
                if let (Some(rem), Some(url)) = (
                    self.branches.sync.default_remote.as_deref(),
                    self.branches.sync.default_remote_url.as_deref(),
                ) {
                    branches_hover.push_str(&format!("\n{rem}: {url}"));
                }
                if self.changes.local_branches.len() > 1 {
                    let mut picked_branch = branch.clone();
                    let mut open_branch_mgr = false;
                    egui::ComboBox::from_id_salt("topbar_branch_switcher")
                        .selected_text(
                            RichText::new(format!("{} {branch}", icons::GIT_BRANCH))
                                .color(pal.accent_blue),
                        )
                        .show_ui(ui, |ui| {
                            for b in &self.changes.local_branches {
                                ui.selectable_value(&mut picked_branch, b.clone(), b);
                            }
                            ui.separator();
                            if ui
                                .selectable_label(
                                    false,
                                    t("Gestionar ramas...", "Manage branches..."),
                                )
                                .clicked()
                            {
                                open_branch_mgr = true;
                            }
                        })
                        .response
                        .on_hover_text(t(
                            "Cambiar de rama local o gestionar ramas",
                            "Switch local branch or manage branches",
                        ));
                    if open_branch_mgr {
                        self.open_branches_modal(ctx);
                    } else if picked_branch != *branch && !self.is_running_git_action {
                        if self.changes.working_files.is_empty() {
                            self.spawn_switch_branch(ctx, picked_branch, false);
                        } else {
                            self.branches.confirm_switch_branch = Some(SwitchBranchConfirmState {
                                target_branch: picked_branch,
                                stash_first: true,
                            });
                        }
                    }
                    let ram_label = if compact {
                        icons::GIT_BRANCH
                    } else {
                        t("Ramas", "Branches")
                    };
                    if ui
                        .selectable_label(self.branches.show_modal, ram_label)
                        .on_hover_text(&branches_hover)
                        .clicked()
                    {
                        if self.branches.show_modal {
                            self.branches.show_modal = false;
                        } else {
                            self.open_branches_modal(ctx);
                        }
                    }
                } else {
                    if ui
                        .selectable_label(
                            self.branches.show_modal,
                            RichText::new(format!("{} {branch}", icons::GIT_BRANCH))
                                .color(pal.accent_blue),
                        )
                        .on_hover_text(&branches_hover)
                        .clicked()
                    {
                        if self.branches.show_modal {
                            self.branches.show_modal = false;
                        } else {
                            self.open_branches_modal(ctx);
                        }
                    }
                    if !compact
                        && ui
                            .selectable_label(self.branches.show_modal, t("Ramas", "Branches"))
                            .on_hover_text(&branches_hover)
                            .clicked()
                    {
                        if self.branches.show_modal {
                            self.branches.show_modal = false;
                        } else {
                            self.open_branches_modal(ctx);
                        }
                    }
                }
            }
            if ui
                .small_button(icons::EDIT)
                .on_hover_text(t("Editar alias y etiqueta", "Edit alias and tag"))
                .clicked()
            {
                self.open_edit_project_modal(rec);
            }
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                |ui| self.render_topbar_actions(ctx, ui, &repo_path, compact),
            );
        });
    }

    pub(crate) fn render_project_modal(&mut self, ctx: &egui::Context) {
        let Some(mode) = self.workspace.project_modal.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let (title, proj_name, proj_path, dup_warning) = match &mode {
            ProjectModalMode::Add {
                path,
                name,
                duplicate_name_warning,
            } => (
                t("Agregar proyecto", "Add project"),
                name.as_str(),
                path.as_str(),
                *duplicate_name_warning,
            ),
            ProjectModalMode::Edit(rec) => (
                t("Editar proyecto", "Edit project"),
                rec.name.as_str(),
                rec.path.as_str(),
                false,
            ),
        };

        let mut open = true;
        let mut save_clicked = false;
        let mut clear_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        ui::dialog(title)
            .id(egui::Id::new("project_form_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .resizable(false)
            .default_width(400.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("Carpeta original: {proj_name}")
                } else {
                    format!("Original folder: {proj_name}")
                });
                ui.label(RichText::new(proj_path).small().color(pal.text_muted));

                if dup_warning {
                    ui.add_space(6.0);
                    egui::Frame::NONE
                        .fill(pal.warn_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                        .corner_radius(4.0)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(t(
                                    "Ya tienes otro proyecto con este mismo nombre. Te sugerimos asignarle un alias para distinguirlos.",
                                    "You already have another project with this name. Consider assigning an alias to tell them apart.",
                                ))
                                .small()
                                .color(pal.warn_box_fg),
                            );
                        });
                }

                ui.add_space(6.0);
                ui.label(t("Alias (opcional):", "Alias (optional):"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.workspace.draft_alias)
                        .hint_text(t("Ej. Frontend - Cliente A", "e.g. Frontend - Client A"))
                        .desired_width(f32::INFINITY),
                );

                ui.label(t("Etiqueta (opcional):", "Tag (optional):"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.workspace.draft_tag)
                        .hint_text(t("Ej. Trabajo, Personal, Prod...", "e.g. Work, Personal, Prod..."))
                        .desired_width(f32::INFINITY),
                );

                ui.label(t("Color identificativo:", "Accent color:"));
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            self.workspace.draft_color.is_empty(),
                            format!("{} {}", icons::CLOSE, t("Ninguno", "None")),
                        )
                        .clicked()
                    {
                        self.workspace.draft_color.clear();
                    }
                    for hex in PRESET_COLORS {
                        let c = parse_hex_color(hex).unwrap_or(Color32::GRAY);
                        let selected = self.workspace.draft_color == hex;
                        let btn = egui::Button::new("   ")
                            .fill(c)
                            .stroke(if selected {
                                Stroke::new(2.0_f32, Color32::WHITE)
                            } else {
                                Stroke::NONE
                            });
                        if ui.add(btn).clicked() {
                            self.workspace.draft_color = hex.to_string();
                        }
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    let save_label = match &mode {
                        ProjectModalMode::Add { .. } => t("Agregar", "Add"),
                        ProjectModalMode::Edit(_) => t("Guardar", "Save"),
                    };
                    if ui.button(save_label).clicked() {
                        save_clicked = true;
                    }
                    if matches!(mode, ProjectModalMode::Edit(_))
                        && ui
                            .button(t("Limpiar alias/etiqueta", "Clear alias/tag"))
                            .clicked()
                    {
                        clear_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if save_clicked {
            match mode {
                ProjectModalMode::Add { path, name, .. } => {
                    match self.db.add_project(
                        &path,
                        &name,
                        &self.workspace.draft_alias,
                        &self.workspace.draft_tag,
                        &self.workspace.draft_color,
                    ) {
                        Ok(new_proj) => {
                            self.reload_projects();
                            self.select_project(new_proj.id, Some(ctx));
                            self.workspace.project_modal = None;
                            self.show_toast(t("Proyecto agregado", "Project added"));
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.workspace.project_modal = None;
                        }
                    }
                }
                ProjectModalMode::Edit(rec) => {
                    if let Err(e) = self.db.update_project_metadata(
                        rec.id,
                        &self.workspace.draft_alias,
                        &self.workspace.draft_tag,
                        &self.workspace.draft_color,
                    ) {
                        self.error = Some(e);
                    } else {
                        self.reload_projects();
                    }
                    self.workspace.project_modal = None;
                }
            }
        } else if clear_clicked {
            if let ProjectModalMode::Edit(rec) = mode {
                if let Err(e) = self.db.update_project_metadata(rec.id, "", "", "") {
                    self.error = Some(e);
                } else {
                    self.reload_projects();
                }
            }
            self.workspace.project_modal = None;
        } else if cancel_clicked || !open {
            self.workspace.project_modal = None;
        }
    }

    pub(crate) fn render_confirm_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(rec) = self.workspace.confirm_delete_project.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;

        let display_name = if rec.alias.trim().is_empty() {
            rec.name.as_str()
        } else {
            rec.alias.trim()
        };
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        ui::dialog(t("Quitar proyecto", "Remove project"))
            .id(egui::Id::new("confirm_delete_project_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .resizable(false)
            .default_width(360.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let confirm_msg = if i18n::is_es() {
                    format!(
                        "¿Quitar '{display_name}' de tu lista? No se borrarán archivos del disco."
                    )
                } else {
                    format!(
                        "Remove '{display_name}' from your list? Files on disk will not be deleted."
                    )
                };
                ui.label(confirm_msg);
                ui.add_space(4.0);
                ui.label(RichText::new(&rec.path).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(ui::Button::danger(t("Quitar", "Remove"), &pal))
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
            let was_selected = self.workspace.selected_project_id == Some(rec.id);
            if let Err(e) = self.db.delete_project(rec.id) {
                self.error = Some(e);
            } else {
                if was_selected {
                    self.clear_active_project();
                    self.settings.last_opened_project_id = None;
                }
                self.reload_projects();
                self.show_toast(t(
                    "Proyecto quitado de la lista",
                    "Project removed from list",
                ));
            }
            self.workspace.confirm_delete_project = None;
        } else if cancel_clicked || !open {
            self.workspace.confirm_delete_project = None;
        }
    }
}
