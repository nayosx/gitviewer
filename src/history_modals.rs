use super::*;

impl GitDiffApp {
    pub(super) fn render_history_modal(&mut self, ctx: &egui::Context) {
        if !self.show_history_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_history_modal;
        let mut to_refresh = false;
        let mut to_load_more = false;
        let mut to_open_detail: Option<LogCommit> = None;
        let mut to_apply_stash: Option<(String, bool)> = None;
        let mut to_drop_stash: Option<StashEntry> = None;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let history_scroll_h = (max_h - 115.0).clamp(120.0, 410.0);

        egui::Window::new(t("Historial y Respaldos", "History and Backups"))
            .id(egui::Id::new("history_and_stashes_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .default_width(740.0_f32.min(max_w))
            .default_height(520.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.history_tab,
                        HistoryModalTab::Log,
                        format!("{} {} (Git Log)", icons::HISTORY, t("Historial", "History")),
                    );
                    ui.selectable_value(
                        &mut self.history_tab,
                        HistoryModalTab::Stashes,
                        format!(
                            "{} {} ({})",
                            icons::ARCHIVE,
                            t("Respaldos / Stash", "Backups / Stash"),
                            self.stashes.len()
                        ),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(icons::REFRESH)
                            .on_hover_text(t(
                                "Recargar historial y respaldos",
                                "Reload history and backups",
                            ))
                            .clicked()
                        {
                            to_refresh = true;
                        }
                    });
                });

                ui.separator();

                match self.history_tab {
                    HistoryModalTab::Log => {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.history_search)
                                .hint_text(t(
                                    "Filtrar commits cargados por hash, mensaje o autor...",
                                    "Filter loaded commits by hash, message, or author...",
                                ))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(6.0);

                        if let Some(err) = &self.history_error {
                            ui.colored_label(pal.error_fg, err);
                        }

                        let q = self.history_search.trim().to_lowercase();
                        ScrollArea::vertical().max_height(history_scroll_h).show(ui, |ui| {
                            let mut shown = 0usize;
                            for c in &self.log_commits {
                                if !q.is_empty()
                                    && !c.short_hash.to_lowercase().contains(&q)
                                    && !c.full_hash.to_lowercase().contains(&q)
                                    && !c.subject.to_lowercase().contains(&q)
                                    && !c.author_name.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;

                                let border = if c.is_head {
                                    pal.card_selected_border
                                } else {
                                    pal.divider
                                };
                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .stroke(Stroke::new(1.0_f32, border))
                                    .corner_radius(5.0)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&c.short_hash)
                                                    .monospace()
                                                    .strong()
                                                    .color(pal.accent_blue),
                                            );
                                            if c.is_head {
                                                ui.label(
                                                    RichText::new("HEAD")
                                                        .small()
                                                        .strong()
                                                        .color(Color32::WHITE)
                                                        .background_color(Color32::from_rgb(
                                                            31, 111, 235,
                                                        )),
                                                );
                                            }
                                            if c.is_merge {
                                                ui.label(
                                                    RichText::new("Merge")
                                                        .small()
                                                        .color(Color32::WHITE)
                                                        .background_color(Color32::from_rgb(
                                                            110, 64, 201,
                                                        )),
                                                );
                                            }
                                            for r in &c.refs {
                                                if r == "HEAD" || r.starts_with("HEAD -> ") {
                                                    continue;
                                                }
                                                let bg = if r.contains('/') {
                                                    pal.ref_remote_bg
                                                } else {
                                                    pal.ref_local_bg
                                                };
                                                ui.label(
                                                    RichText::new(r)
                                                        .small()
                                                        .color(pal.ref_fg)
                                                        .background_color(bg),
                                                );
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .small_button(t("Ver detalle", "View details"))
                                                        .clicked()
                                                    {
                                                        to_open_detail = Some(c.clone());
                                                    }
                                                },
                                            );
                                        });

                                        if ui
                                            .selectable_label(false, RichText::new(&c.subject).strong())
                                            .clicked()
                                        {
                                            to_open_detail = Some(c.clone());
                                        }

                                        ui.label(
                                            RichText::new(format!(
                                                "{} · {} ({})",
                                                c.author_name, c.date_relative, c.date_iso
                                            ))
                                            .small()
                                            .color(pal.text_muted),
                                        );
                                    });
                                ui.add_space(4.0);
                            }

                            if self.is_loading_log {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(t("Cargando historial...", "Loading history..."));
                                });
                            } else if self.log_commits.is_empty() {
                                ui.label(
                                    RichText::new(t(
                                        "Aún no hay commits en este repositorio.",
                                        "No commits in this repository yet.",
                                    ))
                                        .color(pal.text_muted),
                                );
                            } else if shown == 0 {
                                ui.label(
                                    RichText::new(t(
                                        "Ningún commit cargado coincide con el filtro.",
                                        "No loaded commit matches the filter.",
                                    ))
                                    .color(pal.text_muted),
                                );
                            }

                            if self.log_has_more && !self.is_loading_log {
                                ui.add_space(4.0);
                                let more_commits_lbl = if i18n::is_es() {
                                    format!("Cargar más (+{})", self.settings.log_page_size)
                                } else {
                                    format!("Load more (+{})", self.settings.log_page_size)
                                };
                                if ui.button(more_commits_lbl).clicked() {
                                    to_load_more = true;
                                }
                            }
                        });
                    }
                    HistoryModalTab::Stashes => {
                        ui.label(
                            RichText::new(t(
                                "Los respaldos (Stash) guardan tus cambios locales de forma segura antes de un rollback o revert.",
                                "Backups (Stash) safely save your local changes before a rollback or revert.",
                            ))
                            .small()
                            .color(pal.text_muted),
                        );
                        ui.add_space(6.0);

                        if let Some(err) = &self.stash_error {
                            ui.colored_label(pal.error_fg, err);
                        }

                        ScrollArea::vertical().max_height(history_scroll_h).show(ui, |ui| {
                            if self.is_loading_stashes {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(t("Cargando respaldos...", "Loading backups..."));
                                });
                            } else if self.stashes.is_empty() {
                                ui.label(
                                    RichText::new(t(
                                        "No hay respaldos (Stash) guardados.",
                                        "No saved backups (Stash).",
                                    ))
                                        .color(pal.text_muted),
                                );
                            } else {
                                for st in &self.stashes {
                                    egui::Frame::NONE
                                        .fill(pal.card_bg)
                                        .stroke(Stroke::new(1.0_f32, pal.divider))
                                        .corner_radius(5.0)
                                        .inner_margin(egui::Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&st.reference)
                                                        .monospace()
                                                        .strong()
                                                        .color(pal.accent_blue),
                                                );
                                                ui.label(
                                                    RichText::new(&st.date_relative)
                                                        .small()
                                                        .color(pal.text_muted),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new(t("Eliminar", "Delete"))
                                                                    .small(),
                                                            )
                                                            .clicked()
                                                        {
                                                            to_drop_stash = Some(st.clone());
                                                        }
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new(t(
                                                                    "Aplicar y quitar",
                                                                    "Apply & drop",
                                                                ))
                                                                .small(),
                                                            )
                                                            .on_hover_text("git stash pop")
                                                            .clicked()
                                                        {
                                                            to_apply_stash =
                                                                Some((st.reference.clone(), true));
                                                        }
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new(t("Aplicar", "Apply"))
                                                                    .small(),
                                                            )
                                                            .on_hover_text(t(
                                                                "git stash apply (mantiene el respaldo)",
                                                                "git stash apply (keeps the backup)",
                                                            ))
                                                            .clicked()
                                                        {
                                                            to_apply_stash =
                                                                Some((st.reference.clone(), false));
                                                        }
                                                    },
                                                );
                                            });
                                            ui.label(RichText::new(&st.message).strong());
                                            if !st.files.is_empty() {
                                                ui.add_space(2.0);
                                                let preview = if st.files.len() > 6 {
                                                    if i18n::is_es() {
                                                        format!(
                                                            "{} (+{} más)",
                                                            st.files[..6].join(", "),
                                                            st.files.len() - 6
                                                        )
                                                    } else {
                                                        format!(
                                                            "{} (+{} more)",
                                                            st.files[..6].join(", "),
                                                            st.files.len() - 6
                                                        )
                                                    }
                                                } else {
                                                    st.files.join(", ")
                                                };
                                                let files_lbl = if i18n::is_es() {
                                                    format!("Archivos: {preview}")
                                                } else {
                                                    format!("Files: {preview}")
                                                };
                                                ui.label(
                                                    RichText::new(files_lbl)
                                                        .small()
                                                        .color(pal.text_muted),
                                                );
                                            }
                                        });
                                    ui.add_space(4.0);
                                }
                            }
                        });
                    }
                }
            });

        self.show_history_modal = open;
        if to_refresh {
            self.spawn_history_load(ctx, false);
            self.spawn_stash_list(ctx);
        }
        if to_load_more {
            self.spawn_history_load(ctx, true);
        }
        if let Some(commit) = to_open_detail {
            self.open_commit_detail(ctx, commit);
        }
        if let Some((stash_ref, drop_after)) = to_apply_stash {
            self.spawn_apply_stash(ctx, stash_ref, drop_after);
        }
        if let Some(st) = to_drop_stash {
            self.confirm_drop_stash = Some(st);
        }
    }

    pub(super) fn render_commit_detail_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.selected_commit_detail.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut close_clicked = false;
        let mut copy_hash: Option<String> = None;
        let mut open_rollback: Option<RollbackConfirmState> = None;
        let mut open_revert: Option<RevertConfirmState> = None;
        let mut open_create_tag: Option<String> = None;
        let mut card_action: Option<DiffCardAction> = None;

        let title = format!(
            "Commit {} — {}",
            state.commit.short_hash, state.commit.subject
        );
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        egui::Window::new(title)
            .id(egui::Id::new("commit_detail_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .default_width(820.0_f32.min(max_w))
            .default_height(560.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&state.commit.full_hash)
                            .monospace()
                            .color(pal.accent_blue),
                    );
                    if ui
                        .small_button(format!("{} {}", icons::COPY, t("Copiar hash", "Copy hash")))
                        .clicked()
                    {
                        copy_hash = Some(state.commit.full_hash.clone());
                    }
                    if state.commit.is_head {
                        ui.label(
                            RichText::new(t("HEAD actual", "Current HEAD"))
                                .small()
                                .strong()
                                .color(Color32::WHITE)
                                .background_color(Color32::from_rgb(31, 111, 235)),
                        );
                    }
                    if state.commit.is_merge {
                        ui.label(
                            RichText::new(t("Commit de Merge", "Merge Commit"))
                                .small()
                                .color(Color32::WHITE)
                                .background_color(Color32::from_rgb(110, 64, 201)),
                        );
                    }
                });

                let meta_line = if i18n::is_es() {
                    format!(
                        "Autor: {} <{}> · Fecha: {} ({})",
                        state.commit.author_name,
                        state.commit.author_email,
                        state.commit.date_iso,
                        state.commit.date_relative
                    )
                } else {
                    format!(
                        "Author: {} <{}> · Date: {} ({})",
                        state.commit.author_name,
                        state.commit.author_email,
                        state.commit.date_iso,
                        state.commit.date_relative
                    )
                };
                ui.label(RichText::new(meta_line).small().color(pal.text_muted));

                if !state.commit.body.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(pal.card_bg)
                        .inner_margin(8.0)
                        .corner_radius(4.0)
                        .show(ui, |ui| {
                            ui.label(&state.commit.body);
                        });
                }

                if state.is_loading {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t(
                            "Cargando archivos y diff del commit...",
                            "Loading commit files and diff...",
                        ));
                    });
                } else if let Some(err) = &state.error {
                    ui.add_space(6.0);
                    ui.colored_label(pal.error_fg, err);
                } else if let Some(details) = &state.details {
                    if !details.on_remote_branches.is_empty() {
                        ui.add_space(6.0);
                        egui::Frame::NONE
                            .fill(pal.warn_box_bg)
                            .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                            .corner_radius(4.0)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                let warn_msg = if i18n::is_es() {
                                    format!(
                                        "{} Este commit ya existe en rama(s) remota(s): {}. Hacer 'Rollback (reset)' reescribirá el historial; si ya lo compartiste, considera usar 'Revertir'.",
                                        icons::WARNING,
                                        details.on_remote_branches.join(", ")
                                    )
                                } else {
                                    format!(
                                        "{} This commit already exists on remote branch(es): {}. Doing a 'Rollback (reset)' will rewrite history; if you already shared it, consider using 'Revert'.",
                                        icons::WARNING,
                                        details.on_remote_branches.join(", ")
                                    )
                                };
                                ui.label(
                                    RichText::new(warn_msg)
                                    .small()
                                    .color(pal.warn_box_fg),
                                );
                            });
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let affected_lbl = if i18n::is_es() {
                            format!("Archivos afectados ({})", details.files.len())
                        } else {
                            format!("Affected files ({})", details.files.len())
                        };
                        ui.strong(affected_lbl);
                        if !state.diffs.is_empty() {
                            let toggle_label = if state.show_diff_preview {
                                format!(
                                    "{} {}",
                                    icons::DIFF,
                                    t("Ocultar diff del commit", "Hide commit diff")
                                )
                            } else {
                                format!(
                                    "{} {} ({})",
                                    icons::DIFF,
                                    t("Ver diff del commit", "View commit diff"),
                                    state.diffs.len()
                                )
                            };
                            if ui.small_button(toggle_label).clicked() {
                                state.show_diff_preview = !state.show_diff_preview;
                            }
                        }
                    });
                    ui.add_space(4.0);

                    let max_scroll_h = if state.show_diff_preview {
                        (max_h - 190.0).clamp(120.0, 360.0)
                    } else {
                        (max_h - 210.0).clamp(110.0, 220.0)
                    };
                    ScrollArea::vertical().max_height(max_scroll_h).show(ui, |ui| {
                        if details.files.is_empty() {
                            ui.label(
                                RichText::new(t(
                                    "Sin cambios de archivos en este commit.",
                                    "No file changes in this commit.",
                                ))
                                    .color(pal.text_muted),
                            );
                        } else {
                            for f in &details.files {
                                let st_color = match f.status.as_str() {
                                    "A" => pal.status_added,
                                    "D" => pal.status_deleted,
                                    "R" => pal.status_renamed,
                                    _ => pal.status_modified,
                                };
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&f.status)
                                            .monospace()
                                            .strong()
                                            .color(st_color),
                                    );
                                    ui.label(&f.path);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let (Some(a), Some(d)) = (f.additions, f.deletions) {
                                                ui.label(
                                                    RichText::new(format!("-{d}"))
                                                        .small()
                                                        .monospace()
                                                        .color(pal.error_fg),
                                                );
                                                ui.label(
                                                    RichText::new(format!("+{a}"))
                                                        .small()
                                                        .monospace()
                                                        .color(pal.success_fg),
                                                );
                                            }
                                        },
                                    );
                                });
                            }
                        }

                        if state.show_diff_preview && !state.diffs.is_empty() {
                            ui.add_space(8.0);
                            ui.separator();
                            let refs: Vec<&FileDiff> = state.diffs.iter().collect();
                            let avail_w = ui.available_width();
                            let unified = self
                                .settings
                                .diff_view_mode
                                .resolve_unified(avail_w);
                            let compact_cards = self
                                .settings
                                .toolbar_density
                                .resolve_compact_cards(avail_w);
                            let opts = DiffRenderOptions {
                                word_wrap: self.settings.word_wrap,
                                unified_mode: unified,
                                default_collapsed: false,
                                compact_buttons: compact_cards,
                                git_action_busy: true,
                                show_stage_actions: false,
                                allow_discard: false,
                                editor_label: None,
                                search_query: "",
                                search_case_sensitive: false,
                                search_whole_word: false,
                                search_match_counts: None,
                                scroll_to_card: None,
                                scroll_salt_prefix: "commit_hscroll",
                                left_title: t("Antes", "Before"),
                                right_title: t("En este commit", "In this commit"),
                                copied_path: &self.copied_path,
                                empty_hint: t("Sin diff disponible.", "No diff available."),
                            };
                            card_action = diff_view::render_file_cards(
                                ui,
                                &refs,
                                &mut state.collapsed,
                                &mut state.expanded,
                                &pal,
                                &opts,
                            );
                        }
                    });
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let can_rollback = !state.commit.is_head && !self.is_running_git_action;
                    let rb_btn = egui::Button::new(format!(
                        "{} {}",
                        icons::DISCARD,
                        t("Rollback a este commit", "Rollback to this commit")
                    ));
                    let rb_resp = ui.add_enabled(can_rollback, rb_btn);
                    if state.commit.is_head {
                        rb_resp.on_disabled_hover_text(t(
                            "Este commit ya es tu HEAD actual.",
                            "This commit is already your current HEAD.",
                        ));
                    } else if rb_resp.clicked() {
                        let on_remote = state
                            .details
                            .as_ref()
                            .map(|d| d.on_remote_branches.clone())
                            .unwrap_or_default();
                        open_rollback = Some(RollbackConfirmState {
                            commit: state.commit.clone(),
                            mode: ResetMode::Mixed,
                            stash_first: !self.working_files.is_empty(),
                            on_remote,
                        });
                    }

                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(format!(
                                "{} {}",
                                icons::HISTORY,
                                t("Revertir este commit", "Revert this commit")
                            )),
                        )
                        .on_hover_text(t(
                            "Crea un nuevo commit inverso sin borrar historial",
                            "Creates a new inverse commit without erasing history",
                        ))
                        .clicked()
                    {
                        open_revert = Some(RevertConfirmState {
                            commit: state.commit.clone(),
                            stash_first: !self.working_files.is_empty(),
                        });
                    }

                    let tag_btn_label = if compact_modal {
                        icons::TAG.to_string()
                    } else {
                        format!("{} {}", icons::TAG, t("Nuevo tag", "New tag"))
                    };
                    if ui
                        .add_enabled(!self.is_running_git_action, egui::Button::new(tag_btn_label))
                        .on_hover_text(t(
                            "Crear un tag / versión en este commit",
                            "Create a tag / version on this commit",
                        ))
                        .clicked()
                    {
                        open_create_tag = Some(state.commit.short_hash.clone());
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t("Cerrar", "Close")).clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });

        if open && !close_clicked {
            self.selected_commit_detail = Some(state);
        }
        if let Some(hash) = copy_hash {
            ctx.copy_text(hash);
            self.show_toast(t("Hash copiado al portapapeles", "Hash copied to clipboard"));
        }
        if let Some(act) = card_action {
            self.handle_card_action(ctx, act);
        }
        if let Some(rb) = open_rollback {
            self.confirm_rollback = Some(rb);
        }
        if let Some(rv) = open_revert {
            self.confirm_revert = Some(rv);
        }
        if let Some(target_ref) = open_create_tag {
            self.open_create_tag_modal(ctx, Some(target_ref));
        }
    }

    pub(super) fn render_rollback_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut rb) = self.confirm_rollback.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new(t("Confirmar Rollback", "Confirm Rollback"))
            .id(egui::Id::new("rollback_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(480.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let back_msg = if i18n::is_es() {
                    format!(
                        "Volver al commit {} — {}",
                        rb.commit.short_hash, rb.commit.subject
                    )
                } else {
                    format!(
                        "Roll back to commit {} — {}",
                        rb.commit.short_hash, rb.commit.subject
                    )
                };
                ui.label(back_msg);

                if !rb.on_remote.is_empty() {
                    ui.add_space(6.0);
                    let remote_warn = if i18n::is_es() {
                        format!(
                            "{} Advertencia: este commit ya está en remoto ({}).",
                            icons::WARNING,
                            rb.on_remote.join(", ")
                        )
                    } else {
                        format!(
                            "{} Warning: this commit is already on remote ({}).",
                            icons::WARNING,
                            rb.on_remote.join(", ")
                        )
                    };
                    ui.colored_label(pal.warn_box_fg, remote_warn);
                }

                ui.add_space(8.0);
                ui.strong(t("Modo de rollback (git reset):", "Rollback mode (git reset):"));
                ui.radio_value(
                    &mut rb.mode,
                    ResetMode::Soft,
                    t(
                        "Suave (--soft): conserva cambios posteriores en Preparados (Staged)",
                        "Soft (--soft): keeps subsequent changes in Staged",
                    ),
                );
                ui.radio_value(
                    &mut rb.mode,
                    ResetMode::Mixed,
                    t(
                        "Pendientes (--mixed): conserva cambios posteriores como Modificados",
                        "Mixed (--mixed): keeps subsequent changes as Modified",
                    ),
                );
                ui.radio_value(
                    &mut rb.mode,
                    ResetMode::Hard,
                    t(
                        "Completo (--hard): descarta los commits posteriores del árbol de trabajo",
                        "Hard (--hard): discards subsequent commits from working tree",
                    ),
                );

                if !self.working_files.is_empty() {
                    ui.add_space(8.0);
                    egui::Frame::NONE
                        .fill(pal.sub_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.divider))
                        .corner_radius(4.0)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            let uncommitted_lbl = if i18n::is_es() {
                                format!(
                                    "Tienes {} cambio(s) local(es) sin commitear:",
                                    self.working_files.len()
                                )
                            } else {
                                format!(
                                    "You have {} uncommitted local change(s):",
                                    self.working_files.len()
                                )
                            };
                            ui.strong(uncommitted_lbl);
                            let preview_limit = 5;
                            for f in self.working_files.iter().take(preview_limit) {
                                ui.label(
                                    RichText::new(format!("  {}  {}", f.status, f.path))
                                        .small()
                                        .monospace(),
                                );
                            }
                            if self.working_files.len() > preview_limit {
                                let more_lbl = if i18n::is_es() {
                                    format!(
                                        "  ... y {} archivo(s) más",
                                        self.working_files.len() - preview_limit
                                    )
                                } else {
                                    format!(
                                        "  ... and {} more file(s)",
                                        self.working_files.len() - preview_limit
                                    )
                                };
                                ui.label(
                                    RichText::new(more_lbl)
                                    .small()
                                    .color(pal.text_muted),
                                );
                            }
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut rb.stash_first,
                                t(
                                    "Guardar cambios locales en un respaldo (Stash) antes del rollback",
                                    "Save local changes to a backup (Stash) before rollback",
                                ),
                            );
                        });
                }

                if rb.mode == ResetMode::Hard {
                    ui.add_space(6.0);
                    let warn_text = if !self.working_files.is_empty() && !rb.stash_first {
                        t(
                            "PELIGRO: --hard sin Stash eliminará permanentemente tus cambios locales y los commits posteriores.",
                            "DANGER: --hard without Stash will permanently delete your local changes and subsequent commits.",
                        )
                    } else {
                        t(
                            "Atención: --hard descartará del historial actual los commits posteriores a este punto.",
                            "Warning: --hard will discard commits after this point from current history.",
                        )
                    };
                    ui.colored_label(pal.error_fg, warn_text);
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let confirm_text =
                        RichText::new(t("Confirmar Rollback", "Confirm Rollback")).color(Color32::WHITE);
                    let btn = egui::Button::new(confirm_text).fill(if rb.mode == ResetMode::Hard {
                        Color32::from_rgb(182, 35, 36)
                    } else {
                        Color32::from_rgb(31, 111, 235)
                    });
                    if ui.add_enabled(!self.is_running_git_action, btn).clicked() {
                        confirm_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_rollback(ctx, rb.commit, rb.mode, rb.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_rollback = Some(rb);
        }
    }

    pub(super) fn render_revert_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut rv) = self.confirm_revert.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new(t("Confirmar Revert", "Confirm Revert"))
            .id(egui::Id::new("revert_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let rv_msg = if i18n::is_es() {
                    format!(
                        "Se creará un nuevo commit que deshace los cambios de {} — {}",
                        rv.commit.short_hash, rv.commit.subject
                    )
                } else {
                    format!(
                        "A new commit will be created to undo changes from {} — {}",
                        rv.commit.short_hash, rv.commit.subject
                    )
                };
                ui.label(rv_msg);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t(
                        "El historial previo no se borra (seguro para ramas ya subidas).",
                        "Previous history is preserved (safe for already pushed branches).",
                    ))
                        .small()
                        .color(pal.text_muted),
                );

                if !self.working_files.is_empty() {
                    ui.add_space(8.0);
                    let stash_lbl = if i18n::is_es() {
                        format!(
                            "Guardar {} cambio(s) local(es) en Stash antes de revertir",
                            self.working_files.len()
                        )
                    } else {
                        format!(
                            "Save {} local change(s) to Stash before reverting",
                            self.working_files.len()
                        )
                    };
                    ui.checkbox(&mut rv.stash_first, stash_lbl);
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(t("Confirmar Revert", "Confirm Revert")),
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
            self.spawn_revert(ctx, rv.commit, rv.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_revert = Some(rv);
        }
    }

    fn spawn_cherry_pick(&mut self, ctx: &egui::Context, commit: LogCommit, stash_first: bool) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.is_running_git_action = true;
        self.running_git_action_label = Some(if i18n::is_es() {
            format!("Aplicando cherry-pick de {}...", commit.short_hash)
        } else {
            format!("Applying cherry-pick for {}...", commit.short_hash)
        });
        self.remote_sync_error = None;
        self.remote_sync_fallback_cmd = None;

        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::cherry_pick_commit(
                &repo_path,
                &commit.full_hash,
                &commit.short_hash,
                commit.is_merge,
                stash_first,
            ) {
                Ok(CherryPickOutcome::Applied { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
                Ok(CherryPickOutcome::Conflicts { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: false,
                    open_conflict_resolver: true,
                    target_workspace_notice: true,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    pub(super) fn render_cherry_pick_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut cp) = self.confirm_cherry_pick.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);
        let active_branch = self
            .selected_project()
            .and_then(|p| p.branch.clone())
            .unwrap_or_else(|| "HEAD".to_string());

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new(t("Confirmar Cherry-pick", "Confirm Cherry-pick"))
            .id(egui::Id::new("cherry_pick_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(470.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!(
                        "Se aplicará una copia de {} — '{}' sobre la rama activa '{}'.",
                        cp.commit.short_hash, cp.commit.subject, active_branch
                    )
                } else {
                    format!(
                        "Apply a copy of {} — '{}' onto active branch '{}'.",
                        cp.commit.short_hash, cp.commit.subject, active_branch
                    )
                });
                if cp.commit.is_merge {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t(
                            "Commit de merge: se usará -m 1 para aplicar los cambios integrados.",
                            "Merge commit: will use -m 1 to apply the integrated changes.",
                        ))
                        .small()
                        .color(pal.warn_box_fg),
                    );
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t(
                        "Si produce conflictos, se abrirá el resolvedor interactivo para resolverlos y finalizar el cherry-pick.",
                        "If conflicts occur, the interactive resolver will open so you can resolve and finish the cherry-pick.",
                    ))
                    .small()
                    .color(pal.text_muted),
                );

                if !self.working_files.is_empty() {
                    ui.add_space(8.0);
                    let stash_lbl = if i18n::is_es() {
                        format!(
                            "Guardar {} cambio(s) local(es) en Stash antes de aplicar",
                            self.working_files.len()
                        )
                    } else {
                        format!(
                            "Save {} local change(s) to Stash before applying",
                            self.working_files.len()
                        )
                    };
                    ui.checkbox(&mut cp.stash_first, stash_lbl);
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(t("Aplicar Cherry-pick", "Apply Cherry-pick")),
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
            self.spawn_cherry_pick(ctx, cp.commit, cp.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_cherry_pick = Some(cp);
        }
    }

    pub(super) fn render_drop_stash_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(st) = self.confirm_drop_stash.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new(t("Eliminar respaldo (Stash)", "Delete backup (Stash)"))
            .id(egui::Id::new("drop_stash_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("¿Eliminar {} permanentemente?", st.reference)
                } else {
                    format!("Permanently delete {}?", st.reference)
                });
                ui.add_space(4.0);
                ui.label(RichText::new(&st.message).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(RichText::new(t("Eliminar", "Delete")).color(pal.error_fg)),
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
            self.spawn_drop_stash(ctx, st.reference);
            self.confirm_drop_stash = None;
        } else if cancel_clicked || !open {
            self.confirm_drop_stash = None;
        }
    }

    pub(super) fn render_discard_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.confirm_discard_file.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new(t("Descartar cambios", "Discard changes"))
            .id(egui::Id::new("discard_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let msg = if state.is_untracked {
                    if i18n::is_es() {
                        format!("¿Eliminar el archivo sin seguimiento '{}'?", state.file_path)
                    } else {
                        format!("Delete untracked file '{}'?", state.file_path)
                    }
                } else if i18n::is_es() {
                    format!(
                        "¿Descartar los cambios locales en '{}'?",
                        state.file_path
                    )
                } else {
                    format!(
                        "Discard local changes in '{}'?",
                        state.file_path
                    )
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
                    let btn_label =
                        RichText::new(t("Confirmar descarte", "Confirm discard")).color(Color32::WHITE);
                    let btn = egui::Button::new(btn_label).fill(Color32::from_rgb(182, 35, 36));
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
            self.confirm_discard_file = Some(state);
        }
    }

    pub(super) fn render_stash_create_modal(&mut self, ctx: &egui::Context) {
        if !self.show_stash_create_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_stash_create_modal;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new(t("Guardar respaldo (Stash)", "Save backup (Stash)"))
            .id(egui::Id::new("stash_create_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let stash_summary = if i18n::is_es() {
                    format!(
                        "Se guardarán tus {} cambio(s) actual(es) en Stash y el árbol de trabajo quedará limpio.",
                        self.working_files.len()
                    )
                } else {
                    format!(
                        "Your {} current change(s) will be saved to Stash and the working tree will be clean.",
                        self.working_files.len()
                    )
                };
                ui.label(RichText::new(stash_summary).small().color(pal.text_muted));
                ui.add_space(6.0);
                ui.label(t("Descripción (opcional):", "Description (optional):"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_stash_message)
                        .hint_text(t("Ej. WIP antes de probar rama", "e.g. WIP before testing branch"))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.draft_stash_include_untracked,
                    t(
                        "Incluir archivos nuevos sin seguimiento (-u)",
                        "Include new untracked files (-u)",
                    ),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(t("Guardar en Stash", "Save to Stash")),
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
            let msg = self.draft_stash_message.clone();
            let inc = self.draft_stash_include_untracked;
            self.show_stash_create_modal = false;
            self.spawn_create_stash(ctx, msg, inc);
        } else if cancel_clicked || !open {
            self.show_stash_create_modal = false;
        }
    }
}
