use std::path::Path;

use eframe::egui::{self, Color32, RichText, ScrollArea, Stroke};

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::features::changes::StageFilter;
use crate::features::changes::diff_view::{self, DiffCardAction, DiffRenderOptions, LazyCardItem};
use crate::features::changes::parser::{DiffLoadState, FileDiff};
use crate::features::search::SearchScope;
use crate::git::{self, WorkingFile};
use crate::i18n::{self, t};
use crate::icons;
use crate::persistence::DiffViewMode;
use crate::platform::CMD_KEY;
use crate::theme;
use crate::ui;

impl GitDiffApp {
    pub(crate) fn render_diff_toolbar_surface(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
        avail_w: f32,
        filtered_indices: &mut Option<Vec<usize>>,
    ) {
        egui::Frame::NONE
            .fill(pal.toolbar_bg)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                self.render_diff_toolbar(ctx, ui, pal, avail_w, filtered_indices)
            });
    }

    pub(crate) fn render_diff_toolbar(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
        avail_w: f32,
        filtered_indices_slot: &mut Option<Vec<usize>>,
    ) {
        let compact_toolbar = self
            .settings
            .toolbar_density
            .resolve_compact_toolbar(avail_w)
            || avail_w < 360.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;

            if self.settings.show_staged_feature {
                let all_label = if i18n::is_es() {
                    format!("Todos ({})", self.changes.working_files.len())
                } else {
                    format!("All ({})", self.changes.working_files.len())
                };
                let stage_choices = [
                    (StageFilter::All, all_label.as_str()),
                    (StageFilter::Unstaged, t("Pendientes", "Unstaged")),
                    (StageFilter::Staged, t("Preparados", "Staged")),
                ];
                ui::segmented(ui, &mut self.changes.stage_filter, stage_choices);
            }

            let filter_w = if compact_toolbar { 118.0 } else { 148.0 };
            let filter_w = f32::min(filter_w, ui.available_width().max(100.0) * 0.36);
            let kbd_hint = if compact_toolbar {
                None
            } else {
                Some(if cfg!(target_os = "macos") {
                    "⌘F"
                } else {
                    "Ctrl+F"
                })
            };
            let file_filter_resp = ui::search_input_with_icon(
                ui,
                egui::Id::new("file_filter_input"),
                &mut self.changes.file_filter,
                t("Filtrar archivo...", "Filter file..."),
                filter_w,
                ui::tokens::COMPACT_HEIGHT,
                kbd_hint,
                pal,
            );
            if self.changes.pending_focus_file_filter {
                file_filter_resp.request_focus();
                self.changes.pending_focus_file_filter = false;
            }
            if !self.changes.file_filter.is_empty()
                && ui
                    .add(
                        ui::Button::icon(
                            icons::CLOSE,
                            t("Limpiar filtro de archivo", "Clear file filter"),
                        )
                        .compact(),
                    )
                    .clicked()
            {
                self.changes.file_filter.clear();
            }

            let has_active_query = !self.search.query.trim().is_empty();
            let search_tooltip = if i18n::is_es() {
                format!("Buscar texto en los cambios o en todo el proyecto [{CMD_KEY}+Shift+F]")
            } else {
                format!("Search text in changes or whole project [{CMD_KEY}+Shift+F]")
            };
            if has_active_query {
                let search_btn_text = if self.search.is_searching {
                    if compact_toolbar {
                        format!("{} ...", icons::SEARCH)
                    } else {
                        format!("{} {}", icons::SEARCH, t("Buscando...", "Searching..."))
                    }
                } else {
                    let count = match self.search.options.scope {
                        SearchScope::DiffOnly => self.search.diff_per_file_counts.values().sum(),
                        SearchScope::WholeRepo => self.search.results.total_matches,
                    };
                    if compact_toolbar {
                        format!("{} ({count})", icons::SEARCH)
                    } else {
                        format!("{} {} ({count})", icons::SEARCH, t("Buscar", "Search"))
                    }
                };
                if ui
                    .add(ui::Button::toggle(search_btn_text, true).compact())
                    .on_hover_text(search_tooltip)
                    .clicked()
                {
                    self.active_view = MainWorkspaceView::TextSearch;
                    self.search.pending_focus = true;
                }
                if ui
                    .add(
                        ui::Button::icon(
                            icons::CLOSE,
                            t("Limpiar búsqueda de texto", "Clear text search"),
                        )
                        .compact(),
                    )
                    .clicked()
                {
                    self.clear_text_search();
                }
            } else if ui
                .add(ui::Button::new(icons::SEARCH, ui::Variant::Secondary).compact())
                .on_hover_text(search_tooltip)
                .clicked()
            {
                self.active_view = MainWorkspaceView::TextSearch;
                self.search.pending_focus = true;
            }

            let filtered_indices = filtered_indices_slot.as_deref().unwrap_or(&[]);
            let all_collapsed = self.are_filtered_diffs_all_collapsed(filtered_indices);
            let (collapse_icon, collapse_label, collapse_tooltip) = if all_collapsed {
                (
                    icons::CHEVRON_RIGHT,
                    t("Expandir", "Expand"),
                    t(
                        "Expandir todas las tarjetas de diff",
                        "Expand all diff cards",
                    ),
                )
            } else {
                (
                    icons::CHEVRON_DOWN,
                    t("Colapsar", "Collapse"),
                    t(
                        "Colapsar todas las tarjetas de diff",
                        "Collapse all diff cards",
                    ),
                )
            };
            let toggle_label = if compact_toolbar {
                collapse_icon.to_owned()
            } else {
                format!("{collapse_icon} {collapse_label}")
            };
            if ui
                .add(ui::Button::new(toggle_label, ui::Variant::Secondary).compact())
                .on_hover_text(collapse_tooltip)
                .clicked()
            {
                self.set_filtered_diffs_collapsed(filtered_indices, !all_collapsed);
            }

            let mut effective_unified = self.settings.diff_view_mode.resolve_unified(avail_w);
            let layout_choices = if compact_toolbar {
                [(false, "Split"), (true, "Unif.")]
            } else {
                [
                    (false, t("Lado a lado", "Side by side")),
                    (true, t("Unificado", "Unified")),
                ]
            };
            if ui::segmented(ui, &mut effective_unified, layout_choices) {
                self.settings.diff_view_mode = if effective_unified {
                    DiffViewMode::Unified
                } else {
                    DiffViewMode::SideBySide
                };
                self.settings_ui.draft_diff_view_mode = self.settings.diff_view_mode;
                let _ = self
                    .db
                    .set_setting("diff_view_mode", self.settings.diff_view_mode.as_str());
            }

            let mut opt_tags: Vec<&str> = Vec::new();
            if self.settings.ignore_whitespace {
                opt_tags.push("-w");
            }
            if self.changes.status_filter != "ALL" {
                opt_tags.push(self.changes.status_filter.as_str());
            }
            let opts_label = if compact_toolbar {
                icons::GEAR.to_string()
            } else if opt_tags.is_empty() {
                format!("{} {}", icons::GEAR, t("Opciones", "Options"))
            } else {
                format!(
                    "{} {} · {}",
                    icons::GEAR,
                    t("Opciones", "Options"),
                    opt_tags.join(" ")
                )
            };
            let popup_id = egui::Id::new("diff_view_options_popup");
            let opts_resp = ui
                .add(ui::Button::new(opts_label, ui::Variant::Secondary).compact())
                .on_hover_text(t(
                    "Ajustes de vista y filtro de estado Git",
                    "View settings and Git status filter",
                ));
            if opts_resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup_id));
            }
            egui::popup_below_widget(
                ui,
                popup_id,
                &opts_resp,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    ui.set_min_width(210.0);
                    if ui
                        .checkbox(
                            &mut self.settings.word_wrap,
                            t("Ajustar líneas", "Word wrap"),
                        )
                        .changed()
                    {
                        let _ = self
                            .db
                            .set_setting("word_wrap", &self.settings.word_wrap.to_string());
                    }
                    if ui
                        .checkbox(
                            &mut self.settings.ignore_whitespace,
                            t("Ignorar espacios (-w)", "Ignore whitespace (-w)"),
                        )
                        .changed()
                    {
                        let _ = self.db.set_setting(
                            "ignore_whitespace",
                            &self.settings.ignore_whitespace.to_string(),
                        );
                        self.refresh_current_project(true, Some(ctx));
                    }
                    let mut is_auto_mode = self.settings.diff_view_mode == DiffViewMode::Auto;
                    if ui
                        .checkbox(
                            &mut is_auto_mode,
                            t("Modo de vista automático", "Auto view mode"),
                        )
                        .changed()
                    {
                        self.settings.diff_view_mode = if is_auto_mode {
                            DiffViewMode::Auto
                        } else if effective_unified {
                            DiffViewMode::Unified
                        } else {
                            DiffViewMode::SideBySide
                        };
                        self.settings_ui.draft_diff_view_mode = self.settings.diff_view_mode;
                        let _ = self
                            .db
                            .set_setting("diff_view_mode", self.settings.diff_view_mode.as_str());
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(t("Estado Git", "Git status"))
                            .small()
                            .color(pal.text_muted),
                    );
                    for (code, label) in [
                        ("ALL", t("Todos los estados", "All statuses")),
                        ("M", t("Modificados (M)", "Modified (M)")),
                        ("A", t("Agregados (A)", "Added (A)")),
                        ("D", t("Eliminados (D)", "Deleted (D)")),
                        ("??", t("Nuevos sin seguimiento (??)", "Untracked (??)")),
                    ] {
                        ui.selectable_value(
                            &mut self.changes.status_filter,
                            code.to_string(),
                            label,
                        );
                    }
                },
            );
            self.render_github_account_row(ctx, ui);
        });
    }

    pub(crate) fn render_working_tab(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        filtered_indices: &[usize],
    ) {
        let pal = theme::palette(self.settings.theme);

        let (has_unstaged, all_selected, selected_count) = if self.settings.show_staged_feature {
            let mut has_unstaged = false;
            let mut all_selected = true;
            for file in &self.changes.working_files {
                if file.is_unstaged() || file.index_status == '?' {
                    has_unstaged = true;
                    if !self.staging.selected_files.contains(&file.path) {
                        all_selected = false;
                        break;
                    }
                }
            }
            (
                has_unstaged,
                all_selected,
                self.staging.selected_files.len(),
            )
        } else {
            (false, true, 0)
        };

        ui.horizontal(|ui| {
            let count = self.changes.working_files.len();
            let header_text = if i18n::is_es() {
                format!("Archivos modificados ({count})")
            } else {
                format!("Modified files ({count})")
            };
            ui.strong(header_text);
            if self.is_loading_repo {
                ui.spinner();
                ui.label(
                    RichText::new(t("Cargando cambios...", "Loading changes..."))
                        .color(pal.text_muted),
                );
            } else if count == 0 {
                ui.label(
                    RichText::new(t("— Working tree limpio", "— Clean working tree"))
                        .color(pal.text_muted),
                );
            } else if ui.small_button(t("Ver todos", "View all")).clicked() {
                self.changes.show_files_dialog = true;
            }

            if self.settings.show_staged_feature && (has_unstaged || selected_count > 0) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = ui::tokens::XS;
                    if has_unstaged
                        && !all_selected
                        && ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::Button::new(
                                    t("Seleccionar pendientes", "Select unstaged files"),
                                    ui::Variant::Secondary,
                                )
                                .compact(),
                            )
                            .clicked()
                    {
                        for file in &self.changes.working_files {
                            if file.is_unstaged() || file.index_status == '?' {
                                self.staging.selected_files.insert(file.path.clone());
                            }
                        }
                    }
                    if selected_count > 0 {
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::Button::new(
                                    t("Limpiar selección", "Clear selection"),
                                    ui::Variant::Ghost,
                                )
                                .compact(),
                            )
                            .clicked()
                        {
                            self.staging.selected_files.clear();
                        }
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::Button::primary(
                                    if i18n::is_es() {
                                        format!("{} Preparar selección", icons::ADD)
                                    } else {
                                        format!("{} Stage selection", icons::ADD)
                                    },
                                    &pal,
                                )
                                .compact(),
                            )
                            .clicked()
                        {
                            self.spawn_stage_selected(ctx);
                        }
                        ui.label(
                            RichText::new(if i18n::is_es() {
                                format!("{selected_count} seleccionados")
                            } else {
                                format!("{selected_count} selected")
                            })
                            .small()
                            .color(pal.text_muted),
                        );
                    }
                });
            }
        });
        ui.add_space(4.0);

        self.ensure_diff_match_counts(Some(ctx));

        if self.is_loading_repo && self.changes.working_file_metas.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.add(egui::Spinner::new().size(24.0));
                ui.add_space(8.0);
                ui.label(RichText::new(t("Cargando proyecto...", "Loading project...")).strong());
                ui.add_space(2.0);
                ui.label(
                    RichText::new(t(
                        "Leyendo estado y diferencias de Git...",
                        "Reading Git status and diffs...",
                    ))
                    .small()
                    .color(pal.text_muted),
                );
            });
            return;
        }

        let total_filtered = filtered_indices.len();
        let visible_slice_len = self.changes.visible_working_count.min(total_filtered);
        let project_id = self.workspace.selected_project_id;
        let cached_diffs: Vec<Option<std::sync::Arc<FileDiff>>> = filtered_indices
            [..visible_slice_len]
            .iter()
            .map(|&idx| {
                let (is_staged, path) = {
                    let meta = &self.changes.working_file_metas[idx];
                    (meta.is_staged, meta.file_path.clone())
                };
                project_id.and_then(|pid| self.changes.get_cached_diff(pid, is_staged, &path))
            })
            .collect();
        let visible_items: Vec<LazyCardItem<'_>> = filtered_indices[..visible_slice_len]
            .iter()
            .zip(cached_diffs.iter())
            .map(|(&idx, diff_opt)| {
                let meta = &self.changes.working_file_metas[idx];
                let state = self
                    .changes
                    .diff_load_states
                    .get(&(meta.is_staged, meta.file_path.clone()))
                    .unwrap_or(&DiffLoadState::NotLoaded);
                LazyCardItem {
                    meta,
                    state,
                    diff: diff_opt.as_deref(),
                }
            })
            .collect();

        let empty_hint = if self.is_loading_repo {
            t("Cargando diferencias...", "Loading diffs...")
        } else {
            t("Sin diferencias para mostrar.", "No diffs to display.")
        };
        let editor_label = self.settings.resolved_editor().map(|(name, _, _)| name);
        let avail_w = ui.available_width();
        let effective_unified = self.settings.diff_view_mode.resolve_unified(avail_w);
        let compact_cards = self.settings.toolbar_density.resolve_compact_cards(avail_w);

        let mut action = None;
        let mut requested_loads = Vec::new();
        let search_counts_ref = if self.search.query.trim().is_empty() {
            None
        } else {
            Some(&self.search.diff_per_file_counts)
        };
        ScrollArea::vertical().show(ui, |ui| {
            let opts = DiffRenderOptions {
                word_wrap: self.settings.word_wrap,
                unified_mode: effective_unified,
                default_collapsed: self.changes.default_collapsed,
                compact_buttons: compact_cards,
                inline_header_actions: true,
                git_action_busy: self.is_running_git_action,
                show_stage_actions: self.settings.show_staged_feature,
                selected_stage_files: &self.staging.selected_files,
                allow_discard: true,
                editor_label: editor_label.as_deref(),
                search_query: &self.search.query,
                search_case_sensitive: self.search.options.case_sensitive,
                search_whole_word: self.search.options.whole_word,
                search_match_counts: search_counts_ref,
                scroll_to_card: self.changes.pending_scroll_to_file.as_ref(),
                scroll_salt_prefix: "hscroll",
                left_title: t("Archivo previo", "Previous file"),
                right_title: t("Archivo cambiado", "Changed file"),
                copied_path: &self.copied_path,
                empty_hint,
            };
            action = diff_view::render_lazy_file_cards(
                ui,
                &visible_items,
                diff_view::LazyCardRenderState {
                    collapsed: &mut self.changes.collapsed_files,
                    expanded_large_files: &mut self.changes.expanded_large_files,
                    evicted_keys: &self.changes.cache_evicted_keys,
                    requested_loads: &mut requested_loads,
                },
                &pal,
                &opts,
            );
            if visible_slice_len < total_filtered {
                let rem = total_filtered - visible_slice_len;
                let more_lbl = if i18n::is_es() {
                    format!("Cargar más ({rem} restantes)")
                } else {
                    format!("Load more ({rem} remaining)")
                };
                if ui.button(more_lbl).clicked() {
                    self.changes.visible_working_count += self.settings.diff_page_size;
                }
            }
        });

        if !requested_loads.is_empty() {
            self.spawn_diff_batch_load(ctx, requested_loads);
        }
        if let Some(act) = action {
            self.handle_card_action(ctx, act);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_commit_box(
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        commit_message: &mut String,
        commit_amend: &mut bool,
        staged_count: usize,
        is_running_git_action: bool,
        pal: &theme::ThemePalette,
        commit_clicked: &mut bool,
        amend_toggled_on: &mut bool,
    ) {
        ui.add_space(6.0);
        ui.label(ui::typography::section("Commit"));
        ui.add_space(4.0);
        let msg_hint = if i18n::is_es() {
            format!("Escribe el mensaje de commit... ({CMD_KEY}+Enter para confirmar)")
        } else {
            format!("Write commit message... ({CMD_KEY}+Enter to commit)")
        };
        let msg_resp = ui.add(
            egui::TextEdit::multiline(commit_message)
                .id(egui::Id::new("commit_message_input"))
                .hint_text(msg_hint)
                .margin(egui::Margin::same(ui::tokens::SM as i8))
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        if ui
            .checkbox(
                commit_amend,
                t(
                    "Enmendar último commit (--amend)",
                    "Amend last commit (--amend)",
                ),
            )
            .on_hover_text(t(
                "Reemplaza el último commit local combinando los cambios preparados",
                "Replace the last local commit combining staged changes",
            ))
            .changed()
            && *commit_amend
            && commit_message.trim().is_empty()
        {
            *amend_toggled_on = true;
        }
        ui.add_space(4.0);
        let can_commit = (staged_count > 0 || *commit_amend)
            && !commit_message.trim().is_empty()
            && !is_running_git_action;
        if msg_resp.has_focus()
            && can_commit
            && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
        {
            *commit_clicked = true;
        }
        ui.horizontal(|ui| {
            let btn_text = if *commit_amend {
                format!(
                    "{} {} ({staged_count})",
                    icons::GIT_COMMIT,
                    t("Enmendar", "Amend")
                )
            } else {
                format!("{} Commit ({staged_count})", icons::GIT_COMMIT)
            };
            let commit_btn = ui::Button::primary(btn_text, pal).loading(is_running_git_action);
            if ui.add_enabled(can_commit, commit_btn).clicked() {
                *commit_clicked = true;
            }
        });
        ui.add_space(4.0);
    }

    pub(crate) fn render_staged_panel(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);
        let staged_files: Vec<&WorkingFile> = self
            .changes
            .working_files
            .iter()
            .filter(|f| f.is_staged())
            .collect();
        let staged_count = staged_files.len();
        let has_unstaged = self
            .changes
            .working_files
            .iter()
            .any(|f| f.is_unstaged() || (f.index_status == '?' && f.worktree_status == '?'));

        let mut unstage_target: Option<String> = None;
        let mut stage_all_clicked = false;
        let mut unstage_all_clicked = false;
        let mut commit_clicked = false;
        let mut amend_toggled_on = false;
        let mut toggle_list_collapsed = false;
        let files_collapsed = self.settings.staged_files_collapsed;
        let screen = ctx.screen_rect();
        let narrow = screen.width() < ui::tokens::STAGE_DIALOG_BREAKPOINT;
        let max_panel_w = (screen.width() * 0.34).max(220.0);
        let mut render_commit = |ui: &mut egui::Ui| {
            Self::render_commit_box(
                ui,
                ctx,
                &mut self.staging.commit_message,
                &mut self.staging.commit_amend,
                staged_count,
                self.is_running_git_action,
                &pal,
                &mut commit_clicked,
                &mut amend_toggled_on,
            );
        };
        let render_panel = |ui: &mut egui::Ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let toggle_icon = if files_collapsed {
                    icons::CHEVRON_RIGHT
                } else {
                    icons::CHEVRON_DOWN
                };
                let toggle_tip = t("Plegar o desplegar la lista", "Collapse or expand the list");
                if ui
                    .add(ui::Button::icon(toggle_icon, toggle_tip).compact())
                    .clicked()
                {
                    toggle_list_collapsed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            ui::Button::icon(icons::CLOSE, t("Ocultar panel", "Hide panel"))
                                .compact(),
                        )
                        .clicked()
                    {
                        self.staging.show_panel = false;
                    }
                    ui::badge(
                        ui,
                        staged_count.to_string(),
                        pal.staged_badge_bg,
                        pal.staged_badge_fg,
                    );
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(ui::typography::section(t("Preparados", "Staged")))
                                .truncate(),
                        );
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                if has_unstaged
                    && ui
                        .add_enabled(
                            !self.is_running_git_action,
                            ui::Button::new(
                                t("Agregar todos", "Stage all"),
                                ui::Variant::Secondary,
                            )
                            .compact(),
                        )
                        .on_hover_text("git add -A")
                        .clicked()
                {
                    stage_all_clicked = true;
                }
                if staged_count > 0
                    && ui
                        .add_enabled(
                            !self.is_running_git_action,
                            ui::Button::new(t("Quitar todos", "Unstage all"), ui::Variant::Ghost)
                                .compact(),
                        )
                        .clicked()
                {
                    unstage_all_clicked = true;
                }
            });
            ui.add_space(ui::tokens::SM);

            if files_collapsed {
                let summary_text = if staged_count == 0 {
                    t(
                        "Sin archivos en stage (lista colapsada)",
                        "No staged files (list collapsed)",
                    )
                    .to_string()
                } else if i18n::is_es() {
                    format!("Lista colapsada — {staged_count} archivo(s) preparado(s)")
                } else {
                    format!("List collapsed — {staged_count} staged file(s)")
                };
                if ui
                    .selectable_label(
                        false,
                        RichText::new(summary_text).small().color(pal.text_muted),
                    )
                    .on_hover_text(t(
                        "Haz clic para mostrar la lista de archivos preparados",
                        "Click to show the staged files list",
                    ))
                    .clicked()
                {
                    toggle_list_collapsed = true;
                }
            } else {
                if !narrow {
                    egui::TopBottomPanel::bottom("commit_box_panel")
                        .show_separator_line(true)
                        .show_inside(ui, &mut render_commit);
                }
                if staged_files.is_empty() {
                    ui.label(
                        RichText::new(t("No hay archivos preparados.", "No staged files."))
                            .color(pal.text_muted),
                    );
                } else {
                    let list_height = if narrow {
                        screen.height() * 0.24
                    } else {
                        f32::INFINITY
                    };
                    ScrollArea::vertical().max_height(list_height).show_rows(
                        ui,
                        ui::tokens::COMPACT_HEIGHT,
                        staged_count,
                        |ui, range| {
                            for (row_idx, f) in staged_files[range.clone()].iter().enumerate() {
                                let row_fill = if ui.visuals().dark_mode {
                                    Color32::TRANSPARENT
                                } else if (range.start + row_idx) % 2 == 0 {
                                    pal.card_bg
                                } else {
                                    pal.sub_box_bg
                                };
                                let row_stroke = if ui.visuals().dark_mode {
                                    Stroke::NONE
                                } else {
                                    Stroke::new(1.0_f32, pal.card_border)
                                };
                                egui::Frame::NONE
                                    .fill(row_fill)
                                    .stroke(row_stroke)
                                    .corner_radius(ui::tokens::CONTROL_RADIUS)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = ui::tokens::XS;
                                            if ui
                                                .add_enabled(
                                                    !self.is_running_git_action,
                                                    ui::Button::icon(
                                                        icons::REMOVE,
                                                        t("Quitar de preparados", "Unstage file"),
                                                    )
                                                    .compact(),
                                                )
                                                .clicked()
                                            {
                                                unstage_target = Some(f.path.clone());
                                            }
                                            let name = Path::new(&f.path)
                                                .file_name()
                                                .map(|name| name.to_string_lossy())
                                                .unwrap_or_else(|| f.path.as_str().into());
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui::file_status(
                                                        ui,
                                                        &f.staged_status_label(),
                                                        &pal,
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::left_to_right(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(RichText::new(
                                                                    name,
                                                                ))
                                                                .truncate(),
                                                            )
                                                            .on_hover_text(&f.path);
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    });
                            }
                        },
                    );
                }
            }
            if files_collapsed || narrow {
                ui.separator();
                render_commit(ui);
            }
        };

        if narrow {
            ui::dialog(t("Stage y commit", "Stage and commit"))
                .id(egui::Id::new("narrow_staged_panel"))
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-8.0, 8.0))
                .default_width(240.0)
                .max_height((screen.height() - 70.0).max(100.0))
                .vscroll(true)
                .resizable(false)
                .show(ctx, render_panel);
        } else {
            egui::SidePanel::right("staged_panel")
                .default_width(268.0)
                .min_width(220.0)
                .max_width(max_panel_w)
                .show(ctx, render_panel);
        }

        if toggle_list_collapsed {
            self.toggle_staged_files_collapsed();
        }
        if amend_toggled_on
            && let Some(proj) = self.selected_project()
            && let Ok(last_msg) = git::get_last_commit_message(&proj.record.path)
        {
            self.staging.commit_message = last_msg;
        }
        if let Some(path) = unstage_target {
            self.spawn_unstage_file(ctx, path);
        } else if stage_all_clicked {
            self.spawn_stage_all(ctx);
        } else if unstage_all_clicked {
            self.spawn_unstage_all(ctx);
        } else if commit_clicked {
            self.spawn_commit(ctx);
        }
    }

    pub(crate) fn render_files_modal(&mut self, ctx: &egui::Context) {
        if !self.changes.show_files_dialog {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.changes.show_files_dialog;
        let mut copy_req: Option<String> = None;
        let mut jump_to_file: Option<String> = None;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let scroll_h = (max_h - 85.0).clamp(120.0, 420.0);

        let files_title = if i18n::is_es() {
            format!(
                "Archivos modificados ({})",
                self.changes.working_files.len()
            )
        } else {
            format!("Modified files ({})", self.changes.working_files.len())
        };
        ui::dialog(files_title)
            .id(egui::Id::new("modified_files_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .default_width(640.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(t(
                        "Haz clic en cualquier archivo para ir directamente a su diff.",
                        "Click any file to jump directly to its diff.",
                    ))
                    .small()
                    .color(pal.text_muted),
                );
                ui.add_space(4.0);
                ScrollArea::vertical().max_height(scroll_h).show_rows(
                    ui,
                    ui::tokens::COMPACT_HEIGHT + 4.0,
                    self.changes.working_files.len(),
                    |ui, range| {
                        for f in &self.changes.working_files[range] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&f.status).monospace().strong());
                                if ui
                                    .selectable_label(false, &f.path)
                                    .on_hover_text(t(
                                        "Ir al diff de este archivo",
                                        "Go to this file's diff",
                                    ))
                                    .clicked()
                                {
                                    jump_to_file = Some(f.path.clone());
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button(icons::COPY)
                                            .on_hover_text(t("Copiar ruta", "Copy path"))
                                            .clicked()
                                        {
                                            copy_req = Some(f.path.clone());
                                        }
                                    },
                                );
                            });
                            ui.separator();
                        }
                    },
                );
            });
        self.changes.show_files_dialog = open;
        if let Some(p) = copy_req {
            self.handle_card_action(ctx, DiffCardAction::CopyPath(p));
        }
        if let Some(target_path) = jump_to_file {
            self.changes.show_files_dialog = false;
            // Ensure active filters do not hide the clicked file
            self.changes.file_filter.clear();
            self.search.filter_diff_cards = false;
            self.changes.status_filter = "ALL".to_string();
            self.changes.stage_filter = StageFilter::All;

            if let Some(idx) = self
                .changes
                .working_file_metas
                .iter()
                .position(|d| d.file_path == target_path)
            {
                let key = (
                    self.changes.working_file_metas[idx].is_staged,
                    self.changes.working_file_metas[idx].file_path.clone(),
                );
                self.changes.collapsed_files.insert(key.clone(), false);
                if idx >= self.changes.visible_working_count {
                    self.changes.visible_working_count = idx + 1;
                }
                self.changes.pending_scroll_to_file = Some(key);
            } else {
                self.show_toast(t(
                    "Este archivo no tiene vista previa de diff disponible",
                    "This file has no diff preview available",
                ));
            }
        }
    }

    pub(crate) fn render_discard_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.changes.confirm_discard_file.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        ui::dialog(t("Descartar cambios", "Discard changes"))
            .id(egui::Id::new("discard_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .resizable(false)
            .default_width(430.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let msg = if state.is_untracked {
                    if i18n::is_es() {
                        format!(
                            "¿Eliminar el archivo sin seguimiento '{}'?",
                            state.file_path
                        )
                    } else {
                        format!("Delete untracked file '{}'?", state.file_path)
                    }
                } else if i18n::is_es() {
                    format!("¿Descartar los cambios locales en '{}'?", state.file_path)
                } else {
                    format!("Discard local changes in '{}'?", state.file_path)
                };
                ui.label(msg);
                ui.add_space(4.0);
                ui.checkbox(
                    &mut state.stash_first,
                    t(
                        "Guardar respaldo en Stash antes de descartar",
                        "Save backup to Stash before discarding",
                    ),
                );
                if !state.stash_first {
                    ui.add_space(4.0);
                    ui.colored_label(
                        pal.error_fg,
                        t(
                            "Esta acción revertirá el archivo en tu disco y no se puede deshacer.",
                            "This action will revert the file on disk and cannot be undone.",
                        ),
                    );
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let btn = ui::Button::danger(t("Confirmar descarte", "Confirm discard"), &pal);
                    if ui.add_enabled(!self.is_running_git_action, btn).clicked() {
                        confirm_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_discard_file(ctx, state.file_path, state.is_untracked, state.stash_first);
        } else if !cancel_clicked && open {
            self.changes.confirm_discard_file = Some(state);
        }
    }
}
