use eframe::egui::{self, RichText, ScrollArea, Stroke};

use crate::app::GitDiffApp;
use crate::features::branches::{
    BranchModalTab, CreateBranchModalState, DeleteBranchModalState, DeleteRemoteConfirmState,
    DeleteTagModalState, MergeBranchConfirmState, PushTagConfirmState, RemoteFormModalState,
    RenameBranchModalState, SwitchBranchConfirmState,
};
use crate::git;
use crate::i18n::{self, t};
use crate::icons;
use crate::theme;
use crate::ui;

impl GitDiffApp {
    pub(crate) fn render_remote_sync_notice(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
    ) {
        if self.branches.remote_sync_error.is_none()
            && self.branches.remote_sync_fallback_cmd.is_none()
        {
            return;
        }
        let mut copy_cmd: Option<String> = None;
        let mut terminal_cmd: Option<String> = None;
        let mut clear_clicked = false;

        egui::Frame::NONE
            .fill(pal.warn_box_bg)
            .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if let Some(err) = &self.branches.remote_sync_error {
                    ui.label(RichText::new(err).small().color(pal.warn_box_fg));
                }
                if let Some(cmd) = &self.branches.remote_sync_fallback_cmd {
                    ui.add_space(4.0);
                    let mut cmd_display = cmd.clone();
                    ui.add(
                        egui::TextEdit::singleline(&mut cmd_display)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .small_button(format!(
                                "{} {}",
                                icons::COPY,
                                t("Copiar comando", "Copy command")
                            ))
                            .clicked()
                        {
                            copy_cmd = Some(cmd.clone());
                        }
                        if self.settings.has_terminal_button()
                            && ui
                                .small_button(format!(
                                    "{} {}",
                                    icons::TERMINAL,
                                    t("Copiar y abrir Terminal", "Copy & open Terminal")
                                ))
                                .clicked()
                        {
                            terminal_cmd = Some(cmd.clone());
                        }
                        if ui
                            .small_button(t("Cerrar aviso", "Dismiss notice"))
                            .clicked()
                        {
                            clear_clicked = true;
                        }
                    });
                } else {
                    ui.add_space(2.0);
                    if ui
                        .small_button(t("Cerrar aviso", "Dismiss notice"))
                        .clicked()
                    {
                        clear_clicked = true;
                    }
                }
            });
        ui.add_space(4.0);

        if clear_clicked {
            self.branches.remote_sync_error = None;
            self.branches.remote_sync_fallback_cmd = None;
        }
        if let Some(cmd) = copy_cmd {
            ctx.copy_text(cmd);
            self.show_toast(t(
                "Comando copiado al portapapeles",
                "Command copied to clipboard",
            ));
        }
        if let Some(cmd) = terminal_cmd {
            self.copy_and_open_terminal_with_command(ctx, &cmd);
        }
    }

    pub(crate) fn render_switch_branch_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.confirm_switch_branch.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        ui::dialog(i18n::t("Cambiar de rama local", "Switch local branch"))
            .id(egui::Id::new("switch_branch_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .resizable(false)
            .default_width(440.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!(
                        "Cambiar a la rama '{}' con {} cambio(s) local(es) pendiente(s).",
                        state.target_branch,
                        self.changes.working_files.len()
                    )
                } else {
                    format!(
                        "Switch to branch '{}' with {} pending local change(s).",
                        state.target_branch,
                        self.changes.working_files.len()
                    )
                });
                ui.add_space(6.0);
                ui.checkbox(
                    &mut state.stash_first,
                    i18n::t(
                        "Guardar cambios en Stash antes de cambiar de rama (recomendado)",
                        "Save changes to Stash before switching branch (recommended)",
                    ),
                );
                if !state.stash_first {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(i18n::t(
                            "Si algún archivo modificado entra en conflicto con la rama destino, Git cancelará el cambio de forma segura.",
                            "If any modified file conflicts with the target branch, Git will safely abort the switch.",
                        ))
                        .small()
                        .color(pal.text_muted),
                    );
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(i18n::t("Cambiar rama", "Switch branch")),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button(i18n::t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_switch_branch(ctx, state.target_branch, state.stash_first);
        } else if !cancel_clicked && open {
            self.branches.confirm_switch_branch = Some(state);
        }
    }

    pub(crate) fn render_branches_modal(&mut self, ctx: &egui::Context) {
        if !self.branches.show_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.branches.show_modal;
        let mut refresh_local_clicked = false;
        let mut fetch_prune_clicked = false;
        let mut open_create_clicked = false;
        let mut open_create_tag_clicked = false;
        let mut push_all_tags_clicked = false;
        let mut push_single_tag: Option<String> = None;
        let mut delete_single_tag: Option<String> = None;
        let mut open_add_remote_clicked = false;
        let mut edit_remote_entry: Option<git::RemoteEntry> = None;
        let mut delete_remote_entry: Option<(String, String)> = None;
        let mut copy_remote_url: Option<String> = None;
        let mut switch_to_branch: Option<String> = None;
        let mut merge_branch_req: Option<String> = None;
        let mut rename_local: Option<(String, Option<(String, String)>)> = None;
        let mut delete_local: Option<(String, Option<(String, String)>)> = None;
        let mut create_from_remote: Option<(String, String)> = None;
        let mut rename_remote: Option<(String, String)> = None;
        let mut delete_remote: Option<(String, String)> = None;
        let mut copy_fallback_cmd: Option<String> = None;
        let mut terminal_fallback_cmd: Option<String> = None;
        let mut clear_notice_clicked = false;

        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(280.0);
        let max_h = (screen.height() - 44.0).max(220.0);
        let list_scroll_h = (max_h - 190.0).clamp(130.0, 410.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        ui::dialog(i18n::t(
            "Gestión de Ramas, Tags y Remotos",
            "Branches, Tags & Remotes",
        ))
            .id(egui::Id::new("branches_modal_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .default_width(740.0_f32.min(max_w))
            .default_height(520.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui::segmented(ui, &mut self.branches.modal_tab, [
                        (BranchModalTab::Local, format!("{} {}", t("Locales", "Local"), self.branches.catalog.local.len())),
                        (BranchModalTab::Remote, format!("{} {}", t("Remotas", "Remote"), self.branches.catalog.remote.len())),
                        (BranchModalTab::Tags, format!("Tags {}", self.branches.catalog.tags.len())),
                        (BranchModalTab::Origins, format!("{} {}", t("Remotos", "Origins"), self.branches.catalog.remote_entries.len())),
                    ]);
                });
                ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !self.branches.is_loading,
                                egui::Button::new(icons::REFRESH),
                            )
                            .on_hover_text(i18n::t(
                                "Recargar lista local de ramas y tags",
                                "Reload local branches and tags list",
                            ))
                            .clicked()
                        {
                            refresh_local_clicked = true;
                        }
                        let fetch_label = if compact_modal {
                            icons::CLOUD_DOWNLOAD.to_string()
                        } else {
                            format!("{} Fetch (--prune)", icons::CLOUD_DOWNLOAD)
                        };
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                egui::Button::new(fetch_label),
                            )
                            .on_hover_text(i18n::t(
                                "Sincronizar referencias remotas y limpiar ramas ya eliminadas en el servidor",
                                "Sync remote refs and prune branches deleted on the server",
                            ))
                            .clicked()
                        {
                            fetch_prune_clicked = true;
                        }
                        if self.branches.modal_tab == BranchModalTab::Tags {
                            let has_remote = self.default_remote_name().is_some();
                            if has_remote && !self.branches.catalog.tags.is_empty() {
                                let push_all_label = if compact_modal {
                                    icons::CLOUD_UPLOAD.to_string()
                                } else {
                                    format!(
                                        "{} {}",
                                        icons::CLOUD_UPLOAD,
                                        i18n::t("Push tags", "Push tags")
                                    )
                                };
                                if ui
                                    .add_enabled(
                                        !self.is_running_git_action,
                                        egui::Button::new(push_all_label),
                                    )
                                    .on_hover_text(i18n::t(
                                        "Subir todos los tags locales al remoto (git push --tags)",
                                        "Push all local tags to remote (git push --tags)",
                                    ))
                                    .clicked()
                                {
                                    push_all_tags_clicked = true;
                                }
                            }
                            let new_tag_label = if compact_modal {
                                icons::ADD.to_string()
                            } else {
                                format!("{} {}", icons::ADD, i18n::t("Nuevo tag", "New tag"))
                            };
                            if ui
                                .add_enabled(
                                    !self.is_running_git_action,
                                    egui::Button::new(new_tag_label),
                                )
                                .on_hover_text(i18n::t(
                                    "Crear nuevo tag o versión",
                                    "Create new tag or version",
                                ))
                                .clicked()
                            {
                                open_create_tag_clicked = true;
                            }
                        } else if self.branches.modal_tab == BranchModalTab::Origins {
                            let new_remote_label = if compact_modal {
                                icons::ADD.to_string()
                            } else {
                                format!(
                                    "{} {}",
                                    icons::ADD,
                                    i18n::t("Nuevo remoto", "New remote")
                                )
                            };
                            if ui
                                .add_enabled(
                                    !self.is_running_git_action,
                                    egui::Button::new(new_remote_label),
                                )
                                .on_hover_text(i18n::t(
                                    "Agregar nuevo remoto (ej. origin)",
                                    "Add new remote (e.g. origin)",
                                ))
                                .clicked()
                            {
                                open_add_remote_clicked = true;
                            }
                        } else {
                            let new_branch_label = if compact_modal {
                                icons::ADD.to_string()
                            } else {
                                format!("{} {}", icons::ADD, i18n::t("Nueva rama", "New branch"))
                            };
                            if ui
                                .add_enabled(
                                    !self.is_running_git_action,
                                    egui::Button::new(new_branch_label),
                                )
                                .on_hover_text(i18n::t(
                                    "Crear nueva rama local",
                                    "Create new local branch",
                                ))
                                .clicked()
                            {
                                open_create_clicked = true;
                            }
                        }
                });

                ui.separator();

                let filter_hint = match self.branches.modal_tab {
                    BranchModalTab::Tags => i18n::t(
                        "Filtrar tags por nombre, hash o mensaje...",
                        "Filter tags by name, hash, or message...",
                    ),
                    BranchModalTab::Origins => i18n::t(
                        "Filtrar remotos por nombre o URL...",
                        "Filter remotes by name or URL...",
                    ),
                    BranchModalTab::Local | BranchModalTab::Remote => i18n::t(
                        "Filtrar ramas por nombre o último commit...",
                        "Filter branches by name or last commit...",
                    ),
                };
                ui.horizontal(|ui| {
                    ui.add(
                        ui::search_input(&mut self.branches.search, filter_hint),
                    );
                });
                ui.add_space(4.0);

                if self.branches.is_loading || self.is_running_git_action {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let status = if self.is_running_git_action {
                            i18n::t(
                                "Ejecutando operación de rama...",
                                "Running branch operation...",
                            )
                        } else {
                            i18n::t("Cargando ramas...", "Loading branches...")
                        };
                        ui.label(RichText::new(status).small().color(pal.text_muted));
                    });
                }

                if self.branches.error.is_some() || self.branches.fallback_cmd.is_some() {
                    egui::Frame::NONE
                        .fill(pal.warn_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if let Some(err) = &self.branches.error {
                                ui.label(RichText::new(err).small().color(pal.warn_box_fg));
                            }
                            if let Some(cmd) = &self.branches.fallback_cmd {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(i18n::t(
                                        "Alternativa manual (usa tus credenciales en consola):",
                                        "Manual fallback (uses your credentials in console):",
                                    ))
                                    .small()
                                    .color(pal.text_muted),
                                );
                                let mut cmd_display = cmd.clone();
                                ui.add(
                                    egui::TextEdit::singleline(&mut cmd_display)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button(format!(
                                            "{} {}",
                                            icons::COPY,
                                            i18n::t("Copiar comando", "Copy command")
                                        ))
                                        .clicked()
                                    {
                                        copy_fallback_cmd = Some(cmd.clone());
                                    }
                                    if self.settings.has_terminal_button()
                                        && ui
                                            .small_button(format!(
                                                "{} {}",
                                                icons::TERMINAL,
                                                i18n::t(
                                                    "Copiar y abrir Terminal",
                                                    "Copy & open Terminal"
                                                )
                                            ))
                                            .clicked()
                                    {
                                        terminal_fallback_cmd = Some(cmd.clone());
                                    }
                                    if ui
                                        .small_button(i18n::t("Cerrar aviso", "Dismiss notice"))
                                        .clicked()
                                    {
                                        clear_notice_clicked = true;
                                    }
                                });
                            } else {
                                ui.add_space(2.0);
                                if ui
                                    .small_button(i18n::t("Cerrar aviso", "Dismiss notice"))
                                    .clicked()
                                {
                                    clear_notice_clicked = true;
                                }
                            }
                        });
                    ui.add_space(6.0);
                }

                let q = self.branches.search.trim().to_lowercase();

                match self.branches.modal_tab {
                    BranchModalTab::Local => {
                        ScrollArea::vertical().max_height(list_scroll_h).show(ui, |ui| {
                            let mut shown = 0usize;
                            for b in &self.branches.catalog.local {
                                if !q.is_empty()
                                    && !b.name.to_lowercase().contains(&q)
                                    && !b.subject.to_lowercase().contains(&q)
                                    && !b
                                        .upstream
                                        .as_deref()
                                        .unwrap_or("")
                                        .to_lowercase()
                                        .contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;

                                let fill = if b.is_current {
                                    pal.card_selected_bg
                                } else {
                                    pal.card_bg
                                };
                                let upstream_remote = b
                                    .upstream
                                    .as_deref()
                                    .and_then(|u| {
                                        git::parse_upstream_remote(u, &self.branches.catalog.remotes)
                                    });

                                egui::Frame::NONE
                                    .fill(fill)
                                    .corner_radius(ui::tokens::CARD_RADIUS)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(format!("{} {}", icons::GIT_BRANCH, b.name))
                                                    .strong()
                                                    .color(if b.is_current {
                                                        pal.accent_blue
                                                    } else {
                                                        pal.ref_fg
                                                    }),
                                            );
                                            if b.is_current {
                                                ui::badge(ui, t("Actual", "Current"), pal.badge_local_bg, pal.badge_local_fg);
                                            }
                                            if let Some(up) = &b.upstream {
                                                ui.label(
                                                    RichText::new(up)
                                                        .small()
                                                        .color(pal.ref_fg)
                                                        .background_color(pal.ref_remote_bg),
                                                );
                                            }
                                            if b.upstream_gone {
                                                ui.label(
                                                    RichText::new(i18n::t(
                                                        "remota eliminada",
                                                        "remote gone",
                                                    ))
                                                    .small()
                                                    .color(pal.warn_box_fg)
                                                    .background_color(pal.warn_box_bg),
                                                );
                                            } else if b.ahead > 0 || b.behind > 0 {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "↑{} ↓{}",
                                                        b.ahead, b.behind
                                                    ))
                                                    .small()
                                                    .monospace()
                                                    .color(pal.text_muted),
                                                );
                                            }

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let del_btn = ui.add_enabled(
                                                        !b.is_current && !self.is_running_git_action,
                                                        egui::Button::new(i18n::t(
                                                            "Eliminar",
                                                            "Delete",
                                                        ))
                                                        .small(),
                                                    );
                                                    if b.is_current {
                                                        del_btn.on_disabled_hover_text(i18n::t(
                                                            "No puedes eliminar la rama activa",
                                                            "Cannot delete the active branch",
                                                        ));
                                                    } else if del_btn.clicked() {
                                                        delete_local = Some((
                                                            b.name.clone(),
                                                            upstream_remote.clone(),
                                                        ));
                                                    }

                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(i18n::t(
                                                                "Renombrar",
                                                                "Rename",
                                                            ))
                                                            .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        rename_local = Some((
                                                            b.name.clone(),
                                                            upstream_remote.clone(),
                                                        ));
                                                    }

                                                    if !b.is_current
                                                        && ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new("Merge").small(),
                                                            )
                                                            .on_hover_text(i18n::t(
                                                                "Fusionar esta rama dentro de la rama activa",
                                                                "Merge this branch into the active branch",
                                                            ))
                                                            .clicked()
                                                    {
                                                        merge_branch_req = Some(format!("refs/heads/{}", b.name));
                                                    }

                                                    if !b.is_current
                                                        && ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new(i18n::t(
                                                                    "Cambiar",
                                                                    "Switch",
                                                                ))
                                                                .small(),
                                                            )
                                                            .clicked()
                                                    {
                                                        switch_to_branch = Some(b.name.clone());
                                                    }
                                                },
                                            );
                                        });

                                        if !b.short_hash.is_empty() || !b.subject.is_empty() {
                                            ui.horizontal_wrapped(|ui| {
                                                if !b.short_hash.is_empty() {
                                                    ui.label(
                                                        RichText::new(&b.short_hash)
                                                            .small()
                                                            .monospace()
                                                            .color(pal.accent_blue),
                                                    );
                                                }
                                                if !b.subject.is_empty() {
                                                    ui.label(
                                                        RichText::new(&b.subject)
                                                            .small()
                                                            .color(pal.text_muted),
                                                    );
                                                }
                                                if !b.date_relative.is_empty() {
                                                    ui.label(
                                                        RichText::new(format!("· {}", b.date_relative))
                                                            .small()
                                                            .color(pal.text_muted),
                                                    );
                                                }
                                            });
                                        }
                                    });
                                ui.add_space(5.0);
                            }

                            if shown == 0 && !self.branches.is_loading {
                                ui.label(
                                    RichText::new(i18n::t(
                                        "No hay ramas locales que coincidan con el filtro.",
                                        "No local branches match the filter.",
                                    ))
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    }
                    BranchModalTab::Remote => {
                        let banner = if self.settings.enable_remote_branch_actions {
                            i18n::t(
                                "Modo híbrido activo: las acciones remotas usan la autenticación de tu sistema (GitHub CLI, Credential Manager o SSH). Si falla o pide contraseña interactiva, podrás copiar el comando o abrir la Terminal.",
                                "Hybrid mode enabled: remote actions use your system authentication (GitHub CLI, Credential Manager, or SSH). If it fails or prompts interactively, you can copy the command or open Terminal.",
                            )
                        } else {
                            i18n::t(
                                "Acciones de red desactivadas en Configuración: solo lectura local. Al pedir renombrar o eliminar en remoto se generará el comando listo para copiar o abrir en Terminal.",
                                "Network actions disabled in Settings: local read-only. Requesting remote rename or delete will generate a command ready to copy or open in Terminal.",
                            )
                        };
                        ui.label(RichText::new(banner).small().color(pal.text_muted));
                        ui.add_space(4.0);

                        ScrollArea::vertical().max_height(list_scroll_h - 28.0).show(ui, |ui| {
                            let mut shown = 0usize;
                            for rb in &self.branches.catalog.remote {
                                if !q.is_empty()
                                    && !rb.full_name.to_lowercase().contains(&q)
                                    && !rb.subject.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;

                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .corner_radius(ui::tokens::CARD_RADIUS)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&rb.remote)
                                                    .small()
                                                    .color(pal.ref_fg)
                                                    .background_color(pal.ref_remote_bg),
                                            );
                                            ui.label(RichText::new(&rb.branch).strong());

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(i18n::t(
                                                                "Eliminar",
                                                                "Delete",
                                                            ))
                                                            .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        delete_remote = Some((
                                                            rb.remote.clone(),
                                                            rb.branch.clone(),
                                                        ));
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(i18n::t(
                                                                "Renombrar",
                                                                "Rename",
                                                            ))
                                                            .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        rename_remote = Some((
                                                            rb.remote.clone(),
                                                            rb.branch.clone(),
                                                        ));
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new("Merge").small(),
                                                        )
                                                        .on_hover_text(i18n::t(
                                                            "Fusionar esta referencia remota dentro de la rama activa",
                                                            "Merge this remote ref into the active branch",
                                                        ))
                                                        .clicked()
                                                    {
                                                        merge_branch_req = Some(format!("refs/remotes/{}", rb.full_name));
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(i18n::t(
                                                                "Crear local",
                                                                "Create local",
                                                            ))
                                                            .small(),
                                                        )
                                                        .on_hover_text(i18n::t(
                                                            "Crear rama local siguiendo a esta rama remota",
                                                            "Create a local branch tracking this remote branch",
                                                        ))
                                                        .clicked()
                                                    {
                                                        create_from_remote = Some((
                                                            rb.branch.clone(),
                                                            rb.full_name.clone(),
                                                        ));
                                                    }
                                                },
                                            );
                                        });

                                        if !rb.short_hash.is_empty() || !rb.subject.is_empty() {
                                            ui.horizontal_wrapped(|ui| {
                                                if !rb.short_hash.is_empty() {
                                                    ui.label(
                                                        RichText::new(&rb.short_hash)
                                                            .small()
                                                            .monospace()
                                                            .color(pal.accent_blue),
                                                    );
                                                }
                                                if !rb.subject.is_empty() {
                                                    ui.label(
                                                        RichText::new(&rb.subject)
                                                            .small()
                                                            .color(pal.text_muted),
                                                    );
                                                }
                                                if !rb.date_relative.is_empty() {
                                                    ui.label(
                                                        RichText::new(format!("· {}", rb.date_relative))
                                                            .small()
                                                            .color(pal.text_muted),
                                                    );
                                                }
                                            });
                                        }
                                    });
                                ui.add_space(5.0);
                            }

                            if shown == 0 && !self.branches.is_loading {
                                ui.label(
                                    RichText::new(i18n::t(
                                        "No hay ramas remotas en caché local (usa 'Fetch (--prune)' si agregaste un remoto).",
                                        "No remote branches cached locally (use 'Fetch (--prune)' if you added a remote).",
                                    ))
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    }
                    BranchModalTab::Tags => {
                        let has_remote = self.default_remote_name().is_some();
                        let banner = if self.settings.enable_remote_branch_actions {
                            i18n::t(
                                "Los tags SemVer (ej. v1.2.3 o v1.2.3-release) permiten versionar y disparar releases al hacer Push al remoto.",
                                "SemVer tags (e.g. v1.2.3 or v1.2.3-release) version your commits and trigger releases when pushed to remote.",
                            )
                        } else {
                            i18n::t(
                                "Acciones de red desactivadas en Configuración: puedes crear o eliminar tags locales y generar el comando Push para Terminal.",
                                "Network actions disabled in Settings: you can create/delete local tags and generate the Push command for Terminal.",
                            )
                        };
                        ui.label(RichText::new(banner).small().color(pal.text_muted));
                        ui.add_space(4.0);

                        ScrollArea::vertical().max_height(list_scroll_h - 28.0).show(ui, |ui| {
                            let mut shown = 0usize;
                            for tag in &self.branches.catalog.tags {
                                if !q.is_empty()
                                    && !tag.name.to_lowercase().contains(&q)
                                    && !tag.short_hash.to_lowercase().contains(&q)
                                    && !tag.subject.to_lowercase().contains(&q)
                                    && !tag.annotation.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;
                                let is_semver = git::parse_semver_tag(&tag.name).is_ok();

                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .corner_radius(ui::tokens::CARD_RADIUS)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(format!("{} {}", icons::TAG, tag.name))
                                                    .strong()
                                                    .color(pal.warn_box_fg),
                                            );
                                            if tag.is_annotated {
                                                ui.label(
                                                    RichText::new(i18n::t("Anotado", "Annotated"))
                                                        .small()
                                                        .color(pal.ref_fg)
                                                        .background_color(pal.ref_remote_bg),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new(i18n::t("Ligero", "Lightweight"))
                                                        .small()
                                                        .color(pal.text_muted)
                                                        .background_color(pal.sub_box_bg),
                                                );
                                            }
                                            if is_semver {
                                                ui.label(
                                                    RichText::new("SemVer")
                                                        .small()
                                                        .color(pal.accent_blue)
                                                        .background_color(pal.sub_box_bg),
                                                );
                                            }

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let del_label = if compact_modal {
                                                        icons::TRASH.to_string()
                                                    } else {
                                                        format!(
                                                            "{} {}",
                                                            icons::TRASH,
                                                            i18n::t("Eliminar", "Delete")
                                                        )
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(del_label).small(),
                                                        )
                                                        .on_hover_text(i18n::t(
                                                            "Eliminar tag (local y opcionalmente remoto)",
                                                            "Delete tag (local and optionally remote)",
                                                        ))
                                                        .clicked()
                                                    {
                                                        delete_single_tag = Some(tag.name.clone());
                                                    }

                                                    if has_remote {
                                                        let push_label = if compact_modal {
                                                            icons::CLOUD_UPLOAD.to_string()
                                                        } else {
                                                            format!("{} Push", icons::CLOUD_UPLOAD)
                                                        };
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new(push_label)
                                                                    .small(),
                                                            )
                                                            .on_hover_text(i18n::t(
                                                                "Subir este tag al remoto",
                                                                "Push this tag to remote",
                                                            ))
                                                            .clicked()
                                                        {
                                                            push_single_tag =
                                                                Some(tag.name.clone());
                                                        }
                                                    }
                                                },
                                            );
                                        });

                                        if !tag.short_hash.is_empty()
                                            || !tag.annotation.is_empty()
                                            || !tag.subject.is_empty()
                                        {
                                            ui.horizontal_wrapped(|ui| {
                                                if !tag.short_hash.is_empty() {
                                                    ui.label(
                                                        RichText::new(&tag.short_hash)
                                                            .small()
                                                            .monospace()
                                                            .color(pal.accent_blue),
                                                    );
                                                }
                                                let msg_line = if !tag.annotation.is_empty() {
                                                    &tag.annotation
                                                } else {
                                                    &tag.subject
                                                };
                                                if !msg_line.is_empty() {
                                                    ui.label(
                                                        RichText::new(msg_line)
                                                            .small()
                                                            .color(pal.text_muted),
                                                    );
                                                }
                                                if !tag.date_relative.is_empty() {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "· {}",
                                                            tag.date_relative
                                                        ))
                                                        .small()
                                                        .color(pal.text_muted),
                                                    );
                                                }
                                            });
                                        }
                                    });
                                ui.add_space(5.0);
                            }

                            if shown == 0 && !self.branches.is_loading {
                                ui.label(
                                    RichText::new(i18n::t(
                                        "No hay tags que coincidan en este repositorio.",
                                        "No matching tags in this repository.",
                                    ))
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    }
                    BranchModalTab::Origins => {
                        let default_remote_name = self.default_remote_name();
                        ui.label(
                            RichText::new(i18n::t(
                                "Configura a qué repositorio remoto apunta tu copia local (GitHub, GitLab, Gitea, SSH o HTTPS). Estos ajustes son 100% locales (git remote).",
                                "Configure which remote repository your local clone points to (GitHub, GitLab, Gitea, SSH, or HTTPS). These changes are 100% local (git remote).",
                            ))
                            .small()
                            .color(pal.text_muted),
                        );
                        ui.add_space(4.0);

                        ScrollArea::vertical().max_height(list_scroll_h - 28.0).show(ui, |ui| {
                            let mut shown = 0usize;
                            for entry in &self.branches.catalog.remote_entries {
                                if !q.is_empty()
                                    && !entry.name.to_lowercase().contains(&q)
                                    && !entry.fetch_url.to_lowercase().contains(&q)
                                    && !entry.push_url.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;
                                let is_default =
                                    default_remote_name.as_deref() == Some(entry.name.as_str());

                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if is_default {
                                            pal.card_selected_border
                                        } else {
                                            pal.divider
                                        },
                                    ))
                                    .corner_radius(5.0)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            let mut name_rt = RichText::new(format!(
                                                "{} {}",
                                                icons::GLOBE,
                                                entry.name
                                            ))
                                            .strong();
                                            if is_default {
                                                name_rt = name_rt.color(pal.accent_blue);
                                            }
                                            ui.label(name_rt);
                                            if is_default {
                                                ui::badge(ui, t("Por defecto", "Default"), pal.badge_local_bg, pal.badge_local_fg);
                                            }
                                            if !entry.fetch_url.is_empty() {
                                                ui.label(
                                                    RichText::new(entry.protocol_badge())
                                                        .small()
                                                        .color(pal.ref_fg)
                                                        .background_color(pal.ref_remote_bg),
                                                );
                                            }

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let del_label = if compact_modal {
                                                        icons::TRASH.to_string()
                                                    } else {
                                                        format!(
                                                            "{} {}",
                                                            icons::TRASH,
                                                            i18n::t("Eliminar", "Delete")
                                                        )
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(del_label).small(),
                                                        )
                                                        .on_hover_text(i18n::t(
                                                            "Quitar este remoto de la configuración local",
                                                            "Remove this remote from local configuration",
                                                        ))
                                                        .clicked()
                                                    {
                                                        delete_remote_entry = Some((
                                                            entry.name.clone(),
                                                            entry.fetch_url.clone(),
                                                        ));
                                                    }

                                                    let edit_label = if compact_modal {
                                                        icons::EDIT.to_string()
                                                    } else {
                                                        format!(
                                                            "{} {}",
                                                            icons::EDIT,
                                                            i18n::t("Editar", "Edit")
                                                        )
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(edit_label).small(),
                                                        )
                                                        .on_hover_text(i18n::t(
                                                            "Editar nombre o URL(s) del remoto",
                                                            "Edit remote name or URL(s)",
                                                        ))
                                                        .clicked()
                                                    {
                                                        edit_remote_entry = Some(entry.clone());
                                                    }

                                                    if !entry.fetch_url.is_empty() {
                                                        let copy_label = if compact_modal {
                                                            icons::COPY.to_string()
                                                        } else {
                                                            format!(
                                                                "{} {}",
                                                                icons::COPY,
                                                                i18n::t("Copiar URL", "Copy URL")
                                                            )
                                                        };
                                                        if ui
                                                            .button(copy_label)
                                                            .on_hover_text(i18n::t(
                                                                "Copiar URL al portapapeles",
                                                                "Copy URL to clipboard",
                                                            ))
                                                            .clicked()
                                                        {
                                                            copy_remote_url =
                                                                Some(entry.fetch_url.clone());
                                                        }
                                                    }
                                                },
                                            );
                                        });

                                        if entry.fetch_url.is_empty() {
                                            ui.label(
                                                RichText::new(i18n::t(
                                                    "(Sin URL configurada)",
                                                    "(No URL configured)",
                                                ))
                                                .small()
                                                .color(pal.text_muted),
                                            );
                                        } else if entry.has_custom_push_url() {
                                            ui.label(
                                                RichText::new(format!("fetch: {}", entry.fetch_url))
                                                    .small()
                                                    .monospace()
                                                    .color(pal.text_muted),
                                            );
                                            ui.label(
                                                RichText::new(format!("push:  {}", entry.push_url))
                                                    .small()
                                                    .monospace()
                                                    .color(pal.text_muted),
                                            );
                                        } else {
                                            ui.label(
                                                RichText::new(&entry.fetch_url)
                                                    .small()
                                                    .monospace()
                                                    .color(pal.text_muted),
                                            );
                                        }
                                    });
                                ui.add_space(5.0);
                            }

                            if shown == 0 && !self.branches.is_loading {
                                ui.label(
                                    RichText::new(i18n::t(
                                        "No hay remotos configurados (usa 'Nuevo remoto' para enlazar origin).",
                                        "No remotes configured (use 'New remote' to link origin).",
                                    ))
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    }
                }
            });

        self.branches.show_modal = open;

        if clear_notice_clicked {
            self.branches.error = None;
            self.branches.fallback_cmd = None;
        }
        if let Some(cmd) = copy_fallback_cmd {
            ctx.copy_text(cmd);
            self.show_toast(i18n::t(
                "Comando copiado al portapapeles",
                "Command copied to clipboard",
            ));
        }
        if let Some(cmd) = terminal_fallback_cmd {
            self.copy_and_open_terminal_with_command(ctx, &cmd);
        }
        if let Some(url) = copy_remote_url {
            ctx.copy_text(url);
            self.show_toast(i18n::t(
                "URL del remoto copiada al portapapeles",
                "Remote URL copied to clipboard",
            ));
        }
        if refresh_local_clicked {
            self.spawn_branch_list(ctx);
        } else if fetch_prune_clicked {
            if self.settings.enable_remote_branch_actions {
                self.spawn_fetch_remote_prune(ctx, false);
            } else {
                self.branches.error = Some(
                    i18n::t(
                        "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                        "Remote actions are disabled in Settings. Run this command in your terminal:",
                    )
                    .to_string(),
                );
                self.branches.fallback_cmd = Some(git::build_fetch_prune_command(None));
            }
        } else if open_create_tag_clicked {
            self.open_create_tag_modal(ctx, None);
        } else if push_all_tags_clicked {
            let remote_name = self
                .default_remote_name()
                .unwrap_or_else(|| "origin".to_string());
            self.branches.confirm_push_tag = Some(PushTagConfirmState::All {
                remote_name,
                tag_count: self.branches.catalog.tags.len(),
            });
        } else if let Some(tag_name) = push_single_tag {
            let remote_name = self
                .default_remote_name()
                .unwrap_or_else(|| "origin".to_string());
            self.branches.confirm_push_tag = Some(PushTagConfirmState::Single {
                tag_name,
                remote_name,
            });
        } else if let Some(tag_name) = delete_single_tag {
            self.branches.delete_tag_modal = Some(DeleteTagModalState {
                tag_name,
                remote_name: self.default_remote_name(),
                also_delete_remote: false,
            });
        } else if open_add_remote_clicked {
            let suggested_name = if self
                .branches
                .catalog
                .remote_entries
                .iter()
                .any(|r| r.name == "origin")
            {
                String::new()
            } else {
                "origin".to_string()
            };
            self.branches.remote_form_modal = Some(RemoteFormModalState {
                editing_name: None,
                name: suggested_name,
                fetch_url: String::new(),
                custom_push_url: false,
                push_url: String::new(),
            });
        } else if let Some(entry) = edit_remote_entry {
            let custom_push_url = entry.has_custom_push_url();
            self.branches.remote_form_modal = Some(RemoteFormModalState {
                editing_name: Some(entry.name.clone()),
                name: entry.name,
                fetch_url: entry.fetch_url,
                custom_push_url,
                push_url: if custom_push_url {
                    entry.push_url
                } else {
                    String::new()
                },
            });
        } else if let Some((remote_name, fetch_url)) = delete_remote_entry {
            self.branches.confirm_delete_remote = Some(DeleteRemoteConfirmState {
                remote_name,
                fetch_url,
            });
        } else if open_create_clicked {
            self.branches.create_branch_modal = Some(CreateBranchModalState {
                name: String::new(),
                base_ref: None,
                track_remote: false,
                switch_after_create: true,
                stash_first: !self.changes.working_files.is_empty(),
            });
        } else if let Some(target_branch) = switch_to_branch {
            if self.changes.working_files.is_empty() {
                self.spawn_switch_branch(ctx, target_branch, false);
            } else {
                self.branches.confirm_switch_branch = Some(SwitchBranchConfirmState {
                    target_branch,
                    stash_first: true,
                });
            }
        } else if let Some((old_name, upstream_remote)) = rename_local {
            self.branches.rename_branch_modal = Some(RenameBranchModalState::Local {
                new_name: old_name.clone(),
                old_name,
                upstream_remote,
                also_rename_remote: false,
            });
        } else if let Some((branch, upstream_remote)) = delete_local {
            self.branches.delete_branch_modal = Some(DeleteBranchModalState::Local {
                branch,
                upstream_remote,
                force: false,
                also_delete_remote: false,
                unmerged_hint: false,
            });
        } else if let Some((branch_name, full_name)) = create_from_remote {
            self.branches.create_branch_modal = Some(CreateBranchModalState {
                name: branch_name,
                base_ref: Some(full_name),
                track_remote: true,
                switch_after_create: true,
                stash_first: !self.changes.working_files.is_empty(),
            });
        } else if let Some((remote, old_branch)) = rename_remote {
            self.branches.rename_branch_modal = Some(RenameBranchModalState::Remote {
                remote,
                new_branch: old_branch.clone(),
                old_branch,
            });
        } else if let Some((remote, branch)) = delete_remote {
            self.branches.delete_branch_modal =
                Some(DeleteBranchModalState::Remote { remote, branch });
        } else if let Some(source_ref) = merge_branch_req {
            self.branches.show_modal = false;
            if self.active_view != crate::app::MainWorkspaceView::BranchGraph {
                self.active_view = crate::app::MainWorkspaceView::BranchGraph;
                self.spawn_graph_load(ctx);
            }
            self.branches.confirm_merge_branch = Some(MergeBranchConfirmState::new(source_ref));
        }
    }

    pub(crate) fn render_pull_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.confirm_pull.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        let branch = &self.branches.sync.branch;
        let target_text = if let Some(up) = &self.branches.sync.upstream {
            format!("{up} → {branch}")
        } else {
            let remote = self
                .branches
                .sync
                .default_remote
                .as_deref()
                .unwrap_or("origin");
            format!("{remote}/{branch} → {branch}")
        };

        ui::dialog(t("Confirmar Pull", "Confirm Pull"))
            .id(egui::Id::new("pull_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("Se descargarán e integrarán cambios del servidor ({target_text}).")
                } else {
                    format!("Pull and integrate changes from the remote ({target_text}).")
                });
                if let Some(url) = &self.branches.sync.default_remote_url {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{} {url}", icons::GLOBE))
                            .small()
                            .monospace()
                            .color(pal.text_muted),
                    );
                }
                if self.branches.sync.behind > 0 {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if i18n::is_es() {
                            format!(
                                "Commits entrantes detectados en local: {}",
                                self.branches.sync.behind
                            )
                        } else {
                            format!(
                                "Incoming commits detected locally: {}",
                                self.branches.sync.behind
                            )
                        })
                        .small()
                        .color(pal.accent_blue),
                    );
                }
                if !self.changes.working_files.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if i18n::is_es() {
                            format!(
                                "Aviso: tienes {} archivo(s) modificado(s) en tu espacio de trabajo. Si chocan con el pull, Git puede pedirte guardarlos o entrar en conflicto.",
                                self.changes.working_files.len()
                            )
                        } else {
                            format!(
                                "Note: you have {} modified file(s) locally. If they overlap with incoming changes, Git may abort or trigger conflicts.",
                                self.changes.working_files.len()
                            )
                        })
                        .small()
                        .color(pal.warn_box_fg),
                    );
                }
                ui.add_space(6.0);
                ui.checkbox(
                    &mut state.rebase,
                    t("Usar rebase (--rebase)", "Use rebase (--rebase)"),
                );
                ui.add_space(4.0);
                let note = if self.settings.enable_remote_branch_actions {
                    t(
                        "Si el pull genera conflictos, se abrirá automáticamente el resolvedor interactivo.",
                        "If pulling creates conflicts, the interactive conflict resolver will open automatically.",
                    )
                } else {
                    t(
                        "Las acciones de red están desactivadas en Configuración: se generará el comando listo para tu terminal.",
                        "Network actions are disabled in Settings: a command ready for your terminal will be generated.",
                    )
                };
                ui.label(RichText::new(note).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(t("Hacer Pull", "Pull")),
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
            self.spawn_pull_current_branch(ctx, state.rebase);
        } else if !cancel_clicked && open {
            self.branches.confirm_pull = Some(state);
        }
    }

    pub(crate) fn render_push_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.confirm_push.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        let branch = &self.branches.sync.branch;
        let main_msg = if let Some(up) = &self.branches.sync.upstream {
            if i18n::is_es() {
                format!("Se subirán tus commits locales ({branch} → {up}).")
            } else {
                format!("Push your local commits ({branch} → {up}).")
            }
        } else {
            let remote = state
                .set_upstream_remote
                .as_deref()
                .or(self.branches.sync.default_remote.as_deref())
                .unwrap_or("origin");
            if i18n::is_es() {
                format!(
                    "Se publicará la rama '{branch}' en '{remote}' y se configurará el seguimiento (-u)."
                )
            } else {
                format!("Publish branch '{branch}' to '{remote}' and set upstream tracking (-u).")
            }
        };

        let target_remote = state
            .set_upstream_remote
            .clone()
            .or_else(|| {
                self.branches.sync.upstream.as_deref().and_then(|up| {
                    git::parse_upstream_remote(up, &self.branches.catalog.remotes).map(|(r, _)| r)
                })
            })
            .or_else(|| self.branches.sync.default_remote.clone())
            .unwrap_or_else(|| "origin".to_string());
        let target_remote_url = self
            .remote_url_for_name(&target_remote)
            .or_else(|| self.branches.sync.default_remote_url.clone());

        ui::dialog(t("Confirmar Push", "Confirm Push"))
            .id(egui::Id::new("push_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(main_msg);
                if let Some(url) = &target_remote_url {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{} {url}", icons::GLOBE))
                            .small()
                            .monospace()
                            .color(pal.text_muted),
                    );
                }
                if self.branches.sync.ahead > 0 {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if i18n::is_es() {
                            format!(
                                "Commits locales pendientes por subir: {}",
                                self.branches.sync.ahead
                            )
                        } else {
                            format!(
                                "Local commits ahead to push: {}",
                                self.branches.sync.ahead
                            )
                        })
                        .small()
                        .color(pal.accent_blue),
                    );
                }
                ui.add_space(6.0);
                ui.checkbox(
                    &mut state.follow_tags,
                    t(
                        "Subir también tags anotados alcanzables (--follow-tags)",
                        "Also push reachable annotated tags (--follow-tags)",
                    ),
                );
                ui.add_space(4.0);
                let note = if self.settings.enable_remote_branch_actions {
                    t(
                        "Usa las credenciales de Git configuradas en tu sistema. Si requiere autenticación interactiva, podrás copiar o abrir el comando en Terminal.",
                        "Uses your system Git credentials. If interactive auth is needed, you can copy or open the command in Terminal.",
                    )
                } else {
                    t(
                        "Las acciones de red están desactivadas en Configuración: se generará el comando listo para tu terminal.",
                        "Network actions are disabled in Settings: a command ready for your terminal will be generated.",
                    )
                };
                ui.label(RichText::new(note).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(t("Hacer Push", "Push")),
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
            self.spawn_push_current_branch(ctx, state.set_upstream_remote, state.follow_tags);
        } else if !cancel_clicked && open {
            self.branches.confirm_push = Some(state);
        }
    }

    pub(crate) fn render_quick_merge_panel(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(mut state) = self.branches.quick_merge.take() else {
            return;
        };
        let target = self
            .selected_project()
            .and_then(|p| p.branch.clone())
            .unwrap_or_else(|| "HEAD".to_owned());
        let query = state.search.to_lowercase();
        let choices: Vec<(String, String)> = self
            .branches
            .catalog
            .local
            .iter()
            .filter(|b| !b.is_current && b.name.to_lowercase().contains(&query))
            .map(|b| {
                (
                    format!("{}  ·  {}", b.name, i18n::t("local", "local")),
                    format!("refs/heads/{}", b.name),
                )
            })
            .chain(
                self.branches
                    .catalog
                    .remote
                    .iter()
                    .filter(|b| b.full_name.to_lowercase().contains(&query))
                    .map(|b| {
                        (
                            format!("{}  ·  {}", b.full_name, i18n::t("remota", "remote")),
                            format!("refs/remotes/{}", b.full_name),
                        )
                    }),
            )
            .collect();
        state.selected = state.selected.min(choices.len().saturating_sub(1));
        let mut selected = None;
        let mut cancel = false;
        let pal = theme::palette(self.settings.theme);
        egui::Frame::NONE
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.card_border))
            .corner_radius(ui::tokens::CARD_RADIUS)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(ui::typography::section(i18n::t(
                    "Merge rápido",
                    "Quick merge",
                )));
                ui.separator();
                ui.label(format!(
                    "{}: {}",
                    i18n::t("Destino activo", "Active target"),
                    target
                ));
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut state.search)
                        .hint_text(i18n::t("Buscar rama de origen", "Search source branch")),
                );
                if state.needs_focus {
                    edit.request_focus();
                    state.needs_focus = false;
                }
                if edit.changed() {
                    state.selected = 0;
                }
                if self.branches.is_loading {
                    ui.spinner();
                }
                if let Some(error) = &self.branches.error {
                    ui.label(error);
                }
                let (up, down, enter) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::ArrowUp),
                        i.key_pressed(egui::Key::ArrowDown),
                        i.key_pressed(egui::Key::Enter),
                    )
                });
                if up {
                    state.selected = state.selected.saturating_sub(1);
                }
                if down && state.selected + 1 < choices.len() {
                    state.selected += 1;
                }
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (index, (label, reference)) in choices.iter().enumerate() {
                            if ui
                                .selectable_label(index == state.selected, label)
                                .clicked()
                            {
                                selected = Some(reference.clone());
                            }
                        }
                    });
                if enter && let Some((_, reference)) = choices.get(state.selected) {
                    selected = Some(reference.clone());
                }
                if ui.button(i18n::t("Cancelar", "Cancel")).clicked() {
                    cancel = true;
                }
            });
        if let Some(source) = selected {
            self.branches.confirm_merge_branch = Some(MergeBranchConfirmState::new(source));
            if self.active_view != crate::app::MainWorkspaceView::BranchGraph {
                self.active_view = crate::app::MainWorkspaceView::BranchGraph;
                self.spawn_graph_load(ctx);
            }
        } else if !cancel {
            self.branches.quick_merge = Some(state);
        }
    }

    pub(crate) fn render_merge_preview_panel(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        use crate::git::{
            MergeAnalysisKind, MergeBlocker, MergeExpected, MergeStrategy, expected_merge_result,
        };
        let Some(mut state) = self.branches.confirm_merge_branch.take() else {
            return;
        };
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };
        if state.project_id.is_some_and(|id| id != project_id) {
            return;
        }
        if state.project_id.is_none() {
            state.project_id = Some(project_id);
            state.comparison_inline = self.settings.merge_comparison_inline;
            let (tx, rx) = std::sync::mpsc::channel();
            state.analysis_rx = Some(rx);
            let source = state.source_ref.clone();
            let target = state.requested_target.clone();
            let analysis_repo = repo_path.clone();
            let ctx_clone = ctx.clone();
            let gate = self.task_coord.read_gate();
            let cancel = crate::git::executor::CancelToken::new();
            state.cancel = Some(crate::features::branches::CancelMergeAnalysis(
                cancel.clone(),
            ));
            std::thread::spawn(move || {
                let _permit = gate.acquire();
                let result = if let Some(target) = target {
                    crate::git::analyze_merge_target_cancellable(
                        &analysis_repo,
                        &source,
                        &target,
                        &cancel,
                    )
                } else {
                    crate::git::analyze_merge_cancellable(&analysis_repo, &source, Some(&cancel))
                };
                let _ = tx.send(result);
                ctx_clone.request_repaint();
            });
        }
        if let Some(rx) = &state.analysis_rx {
            match rx.try_recv() {
                Ok(result) => {
                    state.analysis = Some(result);
                    state.analysis_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.analysis = Some(Err(i18n::t(
                        "El análisis terminó inesperadamente.",
                        "Analysis ended unexpectedly.",
                    )
                    .to_string()));
                    state.analysis_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut confirm = false;
        let mut retry = false;
        let mut cancel = false;
        let mut compare = false;
        let active_target = self
            .selected_project()
            .and_then(|project| project.branch.clone());
        let mut target_choice = state
            .requested_target
            .clone()
            .or_else(|| active_target.clone());
        let mut target_changed = false;
        let pal = theme::palette(self.settings.theme);
        egui::Frame::NONE.fill(pal.card_bg).stroke(Stroke::new(1.0_f32, pal.card_border))
            .corner_radius(ui::tokens::CARD_RADIUS).inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(ui::typography::section(format!("{}  {}", icons::GIT_BRANCH, i18n::t("Vista previa de merge", "Merge preview"))));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(ui::Button::icon(icons::CLOSE, i18n::t("Cerrar", "Close")).compact()).clicked() { cancel = true; }
                    });
                });
                ui.separator();
                let source = state.source_ref.strip_prefix("refs/heads/")
                    .or_else(|| state.source_ref.strip_prefix("refs/remotes/"))
                    .unwrap_or(&state.source_ref);
                ui.label(RichText::new(if state.source_ref.starts_with("refs/remotes/") { i18n::t("Origen · Rama remota", "Source · Remote branch") } else { i18n::t("Origen · Rama local", "Source · Local branch") }).small().color(pal.text_muted));
                egui::Frame::NONE.fill(pal.success_fg.gamma_multiply(0.09)).stroke(Stroke::new(1.0_f32, pal.success_fg.gamma_multiply(0.45))).corner_radius(ui::tokens::CONTROL_RADIUS).inner_margin(egui::Margin::symmetric(ui::tokens::SM as i8, ui::tokens::XS as i8)).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(format!("{}  {source}", icons::GIT_BRANCH)).color(pal.success_fg)).truncate()).on_hover_text(source);
                });
                ui.add_space(4.0);
                ui.vertical_centered(|ui| { ui.label(RichText::new(icons::ARROW_DOWN).small().color(pal.text_muted)); });
                ui.label(RichText::new(i18n::t("Destino · Rama local", "Target · Local branch")).small().color(pal.text_muted));
                ui.scope(|ui| {
                ui.visuals_mut().widgets.inactive.weak_bg_fill = pal.accent_blue.gamma_multiply(0.10);
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.accent_blue.gamma_multiply(0.45));
                egui::ComboBox::from_id_salt("merge_preview_target")
                    .width((ui.available_width() - 24.0).max(60.0))
                    .selected_text(RichText::new(format!("{}  {}", icons::GIT_BRANCH, target_choice.as_deref().unwrap_or_else(|| i18n::t("Rama activa", "Active branch")))).color(pal.accent_blue))
                    .show_ui(ui, |ui| {
                        if let Some(active) = &active_target {
                            target_changed |= ui.selectable_value(&mut target_choice, Some(active.clone()), active).changed();
                        }
                        for branch in &self.changes.local_branches {
                            if Some(branch) != active_target.as_ref() {
                                target_changed |= ui.selectable_value(&mut target_choice, Some(branch.clone()), branch).changed();
                            }
                        }
                    }).response.on_hover_text(target_choice.as_deref().unwrap_or("HEAD"));
                });
                ui.add_space(ui::tokens::SM);
                ui.separator();
                if let Some(Ok(analysis)) = &state.analysis {
                    let description = match analysis.kind {
                        MergeAnalysisKind::AlreadyMerged => i18n::t("La rama ya está integrada.", "The branch is already merged."),
                        MergeAnalysisKind::FastForward => i18n::t("Avance rápido disponible.", "Fast-forward available."),
                        MergeAnalysisKind::Clean => i18n::t("El análisis no detectó conflictos.", "Analysis found no conflicts."),
                        MergeAnalysisKind::Conflicts => i18n::t("Se prevén conflictos; se abrirá el resolvedor.", "Conflicts are expected; the resolver will open."),
                        MergeAnalysisKind::Unrelated => i18n::t("Los historiales no están relacionados.", "The histories are unrelated."),
                        MergeAnalysisKind::Unknown => i18n::t("No se puede determinar si habrá conflictos con esta versión de Git.", "Cannot determine whether conflicts will occur with this Git version."),
                    };
                    let status_color = match analysis.kind {
                        MergeAnalysisKind::Clean | MergeAnalysisKind::FastForward | MergeAnalysisKind::AlreadyMerged => pal.success_fg,
                        MergeAnalysisKind::Conflicts => pal.warn_box_fg,
                        MergeAnalysisKind::Unrelated => pal.error_fg,
                        MergeAnalysisKind::Unknown => pal.warn_box_fg,
                    };
                    ui.add_space(ui::tokens::XS);
                    ui.columns(2, |columns| {
                        columns[0].label(RichText::new(analysis.incoming_commits.map_or_else(|| "—".to_owned(), |count| count.to_string())).heading().strong());
                        columns[0].label(RichText::new(i18n::t("Commits entrantes", "Incoming commits")).small().color(pal.text_muted));
                        columns[1].label(RichText::new(analysis.comparison.as_ref().map_or_else(|| "—".to_owned(), |stats| stats.files.to_string())).heading().strong());
                        columns[1].label(RichText::new(i18n::t("Archivos modificados", "Changed files")).small().color(pal.text_muted));
                    });
                    if let Some(stats) = &analysis.comparison {
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(pal.success_fg, format!("+{}", stats.additions)).on_hover_text(i18n::t("Líneas añadidas", "Added lines"));
                            ui.colored_label(pal.error_fg, format!("−{}", stats.deletions)).on_hover_text(i18n::t("Líneas eliminadas", "Deleted lines"));
                            let compare_label = if state.comparison_open { i18n::t("Volver a la vista previa del merge", "Back to merge preview") } else { i18n::t("Comparar cambios", "Compare changes") };
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.visuals_mut().hyperlink_color = pal.accent_blue;
                                if ui.link(RichText::new(compare_label).underline()).clicked() { compare = true; }
                            });
                        });
                        if stats.binary_files > 0 { ui.label(format!("{} {}", stats.binary_files, i18n::t("archivos binarios", "binary files"))); }
                        ui.label(RichText::new(format!("{}  {}", icons::INFO, i18n::t("Comparación con la base común", "Compared with merge base"))).small().color(pal.text_muted)).on_hover_text(i18n::t("Comparación con la base común; el resultado final puede diferir.", "Compared with the merge base; the actual result may differ."));
                    } else {
                        ui.label(i18n::t("Estadísticas de archivos: no disponibles", "File statistics: unavailable"));
                    }
                    ui.add_space(ui::tokens::XS);
                    egui::Frame::NONE.fill(status_color.gamma_multiply(0.09)).stroke(Stroke::new(1.0_f32, status_color.gamma_multiply(0.35))).corner_radius(ui::tokens::CONTROL_RADIUS).inner_margin(egui::Margin::same(ui::tokens::SM as i8)).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.colored_label(status_color, format!("{}  {description}", if matches!(analysis.kind, MergeAnalysisKind::Clean | MergeAnalysisKind::FastForward | MergeAnalysisKind::AlreadyMerged) { icons::CHECK } else { icons::WARNING }));
                    });
                    if analysis.active_ref != analysis.target_ref {
                        ui.colored_label(pal.warn_box_fg, i18n::t("El destino no está activo. Cambia a esa rama explícitamente antes de fusionar.", "The target is not active. Switch to that branch explicitly before merging."));
                    }
                    if let Some(blocker) = analysis.blocker {
                        ui.colored_label(pal.warn_box_fg, match blocker {
                            MergeBlocker::DirtyWorktree => i18n::t("Hay cambios locales pendientes. Guárdalos antes de fusionar.", "There are local changes. Commit or stash them before merging."),
                            MergeBlocker::OperationInProgress => i18n::t("Hay otra operación Git en curso. Finalízala o abórtala primero.", "Another Git operation is in progress. Finish or abort it first."),
                        });
                    }
                } else if let Some(Err(error)) = &state.analysis {
                    ui.colored_label(pal.text_muted, error);
                } else {
                    ui.horizontal(|ui| { ui.spinner(); ui.label(i18n::t("Analizando referencias...", "Analyzing references...")); });
                }
                ui.add_space(6.0);
                ui.label(i18n::t("Estrategia", "Strategy"));
                let strategy_label = |strategy| match strategy {
                    MergeStrategy::Automatic => i18n::t("Automática", "Automatic"),
                    MergeStrategy::FastForwardOnly => "Fast-forward only",
                    MergeStrategy::MergeCommit => i18n::t("Commit de merge", "Merge commit"),
                    MergeStrategy::Squash => "Squash",
                };
                egui::ComboBox::from_id_salt("merge_preview_strategy")
                    .width((ui.available_width() - 24.0).max(60.0))
                    .selected_text(strategy_label(state.strategy))
                    .show_ui(ui, |ui| {
                        for strategy in [MergeStrategy::Automatic, MergeStrategy::FastForwardOnly, MergeStrategy::MergeCommit, MergeStrategy::Squash] {
                            ui.selectable_value(&mut state.strategy, strategy, strategy_label(strategy));
                        }
                    });
                if let Some(Ok(analysis)) = &state.analysis {
                    let expected = expected_merge_result(analysis.kind, state.strategy, analysis.automatic_mode);
                    let label = match expected {
                        MergeExpected::FastForward => "Fast-forward",
                        MergeExpected::MergeCommit => i18n::t("Commit de merge", "Merge commit"),
                        MergeExpected::Squash => i18n::t("Squash: commit pendiente", "Squash: commit pending"),
                        MergeExpected::AlreadyMerged => i18n::t("Ya integrada", "Already merged"),
                        MergeExpected::NotPossible => i18n::t("No disponible", "Not possible"),
                        MergeExpected::Unknown => i18n::t("Desconocido", "Unknown"),
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(i18n::t("Resultado previsto", "Expected result")).small().color(pal.text_muted));
                        ui::badge(ui, label, pal.card_selected_bg, pal.merge_preview_color());
                    });
                }
                if state.strategy == MergeStrategy::Squash {
                    ui.label(i18n::t("Squash prepara cambios para un commit posterior; los commits de origen no serán ancestros.", "Squash stages changes for a later commit; source commits will not become ancestors."));
                }
                if !self.changes.working_files.is_empty() {
                    ui.label(i18n::t("Hay cambios locales; el merge se bloqueará hasta que el árbol esté limpio.", "There are local changes; merge will be blocked until the worktree is clean."));
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let ready = matches!(&state.analysis, Some(Ok(a)) if a.active_ref == a.target_ref && a.blocker.is_none() && !matches!(expected_merge_result(a.kind, state.strategy, a.automatic_mode), MergeExpected::AlreadyMerged | MergeExpected::NotPossible)) && !self.is_running_git_action;
                    if ui.add_enabled(state.analysis.is_some(), ui::Button::icon(icons::REFRESH, i18n::t("Volver a analizar", "Analyze again")).compact()).clicked() { retry = true; }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(ready, ui::Button::primary(format!("{} {}", icons::GIT_BRANCH, i18n::t("Hacer Merge", "Merge")), &pal)).clicked() { confirm = true; }
                        if ui.add_sized([ui::tokens::BUTTON_HEIGHT * 2.0, ui::tokens::BUTTON_HEIGHT], egui::Button::new(i18n::t("Cancelar", "Cancel"))).clicked() { cancel = true; }
                    });
                });
            });
        if target_changed {
            let mut next = MergeBranchConfirmState::new(state.source_ref.clone());
            next.requested_target =
                target_choice.filter(|target| Some(target) != active_target.as_ref());
            next.strategy = state.strategy;
            self.branches.confirm_merge_branch = Some(next);
            ctx.request_repaint();
            return;
        }
        if compare {
            state.comparison_open = !state.comparison_open;
            if state.comparison_open {
                state.comparison_inspector_collapsed = true;
            }
            ctx.request_repaint();
            if state.comparison_open
                && state.comparison.is_none()
                && state.comparison_rx.is_none()
                && let Some(Ok(analysis)) = &state.analysis
            {
                let target = analysis.target_oid.clone();
                let source = analysis.source_oid.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let cancel = crate::git::executor::CancelToken::new();
                state.comparison_cancel = Some(crate::features::branches::CancelMergeAnalysis(
                    cancel.clone(),
                ));
                state.comparison_rx = Some(rx);
                let gate = self.task_coord.read_gate();
                let ctx_clone = ctx.clone();
                std::thread::spawn(move || {
                    let _permit = gate.acquire();
                    let result = crate::git::get_merge_comparison_files(
                        &repo_path, &target, &source, &cancel,
                    );
                    if !cancel.is_cancelled() {
                        let _ = tx.send(result);
                        ctx_clone.request_repaint();
                    }
                });
            }
        }
        if confirm {
            if let Some(Ok(analysis)) = state.analysis {
                self.spawn_merge_branch(ctx, analysis, state.strategy);
            }
        } else if retry {
            let mut next = MergeBranchConfirmState::new(state.source_ref);
            next.requested_target = state.requested_target;
            next.strategy = state.strategy;
            self.branches.confirm_merge_branch = Some(next);
            ctx.request_repaint();
        } else if !cancel {
            self.branches.confirm_merge_branch = Some(state);
        }
    }

    pub(crate) fn render_create_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.create_branch_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        ui::dialog(i18n::t("Nueva rama", "New branch"))
            .id(egui::Id::new("create_branch_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(440.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(i18n::t("Nombre de la nueva rama:", "New branch name:"));
                ui.add(
                    egui::TextEdit::singleline(&mut state.name)
                        .hint_text(i18n::t("Ej. feat/nueva-funcion", "e.g. feat/new-feature"))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                let current_head_label =
                    i18n::t("HEAD actual (rama activa)", "Current HEAD (active branch)");
                let base_label = state
                    .base_ref
                    .as_deref()
                    .unwrap_or(current_head_label)
                    .to_string();
                ui.horizontal(|ui| {
                    ui.label(i18n::t("Basada en:", "Based on:"));
                    egui::ComboBox::from_id_salt("create_branch_base_ref")
                        .width(260.0)
                        .selected_text(base_label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(&mut state.base_ref, None, current_head_label)
                                .clicked()
                            {
                                state.track_remote = false;
                            }
                            if !self.branches.catalog.local.is_empty() {
                                ui.separator();
                                for b in &self.branches.catalog.local {
                                    if ui
                                        .selectable_value(
                                            &mut state.base_ref,
                                            Some(b.name.clone()),
                                            format!("local: {}", b.name),
                                        )
                                        .clicked()
                                    {
                                        state.track_remote = false;
                                    }
                                }
                            }
                            if !self.branches.catalog.remote.is_empty() {
                                ui.separator();
                                for rb in &self.branches.catalog.remote {
                                    let remote_prefix = i18n::t("remota", "remote");
                                    if ui
                                        .selectable_value(
                                            &mut state.base_ref,
                                            Some(rb.full_name.clone()),
                                            format!("{remote_prefix}: {}", rb.full_name),
                                        )
                                        .clicked()
                                    {
                                        state.track_remote = true;
                                    }
                                }
                            }
                        });
                });

                if state.base_ref.is_some()
                    && self
                        .branches
                        .catalog
                        .remote
                        .iter()
                        .any(|r| Some(r.full_name.as_str()) == state.base_ref.as_deref())
                {
                    ui.checkbox(
                        &mut state.track_remote,
                        i18n::t(
                            "Configurar seguimiento (upstream) con la rama remota (--track)",
                            "Set upstream tracking for the remote branch (--track)",
                        ),
                    );
                }

                ui.add_space(4.0);
                ui.checkbox(
                    &mut state.switch_after_create,
                    i18n::t(
                        "Cambiar a la nueva rama al crearla",
                        "Switch to the new branch after creating it",
                    ),
                );
                if state.switch_after_create && !self.changes.working_files.is_empty() {
                    ui.checkbox(
                        &mut state.stash_first,
                        i18n::t(
                            "Guardar cambios locales en Stash antes de cambiar",
                            "Save local changes to Stash before switching",
                        ),
                    );
                }

                if state.name.trim().is_empty() {
                    ui.label(
                        RichText::new(i18n::t(
                            "Ingresa un nombre válido sin espacios.",
                            "Enter a valid name without spaces.",
                        ))
                        .small()
                        .color(pal.text_muted),
                    );
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let can_create = !state.name.trim().is_empty() && !self.is_running_git_action;
                    if ui
                        .add_enabled(
                            can_create,
                            egui::Button::new(i18n::t("Crear rama", "Create branch")),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button(i18n::t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_create_branch(
                ctx,
                state.name,
                state.base_ref,
                state.track_remote,
                state.switch_after_create,
                state.switch_after_create
                    && state.stash_first
                    && !self.changes.working_files.is_empty(),
            );
        } else if !cancel_clicked && open {
            self.branches.create_branch_modal = Some(state);
        }
    }

    pub(crate) fn render_rename_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.rename_branch_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        let title = match &state {
            RenameBranchModalState::Local { .. } => {
                i18n::t("Renombrar rama local", "Rename local branch")
            }
            RenameBranchModalState::Remote { .. } => {
                i18n::t("Renombrar rama remota", "Rename remote branch")
            }
        };

        ui::dialog(title)
            .id(egui::Id::new("rename_branch_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let can_submit = match &mut state {
                    RenameBranchModalState::Local {
                        old_name,
                        new_name,
                        upstream_remote,
                        also_rename_remote,
                    } => {
                        ui.label(if i18n::is_es() {
                            format!("Rama actual: {old_name}")
                        } else {
                            format!("Current branch: {old_name}")
                        });
                        ui.add_space(4.0);
                        ui.label(i18n::t("Nuevo nombre:", "New name:"));
                        ui.add(
                            egui::TextEdit::singleline(new_name).desired_width(f32::INFINITY),
                        );
                        if let Some((remote, remote_branch)) = upstream_remote {
                            ui.add_space(6.0);
                            ui.checkbox(
                                also_rename_remote,
                                if i18n::is_es() {
                                    format!("Renombrar también en remoto ({remote}/{remote_branch})")
                                } else {
                                    format!("Also rename on remote ({remote}/{remote_branch})")
                                },
                            );
                            if *also_rename_remote {
                                let note = if self.settings.enable_remote_branch_actions {
                                    i18n::t(
                                        "Subirá la nueva rama con -u y eliminará la antigua en el remoto.",
                                        "Will push the new branch with -u and delete the old one on the remote.",
                                    )
                                } else {
                                    i18n::t(
                                        "Las acciones remotas están desactivadas: se renombrará en local y se te dará el comando para el remoto.",
                                        "Remote actions are disabled: it will be renamed locally and you will get the command for the remote.",
                                    )
                                };
                                ui.label(RichText::new(note).small().color(pal.text_muted));
                            }
                        }
                        let trimmed = new_name.trim();
                        !trimmed.is_empty() && trimmed != old_name.as_str()
                    }
                    RenameBranchModalState::Remote {
                        remote,
                        old_branch,
                        new_branch,
                    } => {
                        ui.label(if i18n::is_es() {
                            format!("Rama remota: {remote}/{old_branch}")
                        } else {
                            format!("Remote branch: {remote}/{old_branch}")
                        });
                        ui.add_space(4.0);
                        ui.label(i18n::t(
                            "Nuevo nombre en el remoto:",
                            "New name on remote:",
                        ));
                        ui.add(
                            egui::TextEdit::singleline(new_branch).desired_width(f32::INFINITY),
                        );
                        ui.add_space(4.0);
                        let note = if self.settings.enable_remote_branch_actions {
                            i18n::t(
                                "Git no tiene un 'rename' remoto atómico: se creará la nueva rama en el remoto y se eliminará la antigua.",
                                "Git has no atomic remote rename: the new branch will be created on the remote and the old one deleted.",
                            )
                        } else {
                            i18n::t(
                                "Las acciones remotas están desactivadas en Configuración: al confirmar se generará el comando para tu terminal.",
                                "Remote actions are disabled in Settings: confirming will generate the command for your terminal.",
                            )
                        };
                        ui.label(RichText::new(note).small().color(pal.text_muted));
                        let trimmed = new_branch.trim();
                        !trimmed.is_empty() && trimmed != old_branch.as_str()
                    }
                };

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            can_submit && !self.is_running_git_action,
                            egui::Button::new(i18n::t("Renombrar", "Rename")),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button(i18n::t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            match state {
                RenameBranchModalState::Local {
                    old_name,
                    new_name,
                    upstream_remote,
                    also_rename_remote,
                } => {
                    let remote_target = if also_rename_remote {
                        upstream_remote
                    } else {
                        None
                    };
                    self.spawn_rename_local_branch(ctx, old_name, new_name, remote_target);
                }
                RenameBranchModalState::Remote {
                    remote,
                    old_branch,
                    new_branch,
                } => {
                    if self.settings.enable_remote_branch_actions {
                        self.spawn_rename_remote_branch(ctx, remote, old_branch, new_branch);
                    } else {
                        self.branches.error = Some(
                            i18n::t(
                                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                                "Remote actions are disabled in Settings. Run this command in your terminal:",
                            )
                            .to_string(),
                        );
                        self.branches.fallback_cmd = Some(git::build_remote_rename_command(
                            &remote,
                            &old_branch,
                            new_branch.trim(),
                            false,
                        ));
                    }
                }
            }
        } else if !cancel_clicked && open {
            self.branches.rename_branch_modal = Some(state);
        }
    }

    pub(crate) fn render_delete_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.delete_branch_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        let title = match &state {
            DeleteBranchModalState::Local { .. } => {
                i18n::t("Eliminar rama local", "Delete local branch")
            }
            DeleteBranchModalState::Remote { .. } => {
                i18n::t("Eliminar rama remota", "Delete remote branch")
            }
        };

        ui::dialog(title)
            .id(egui::Id::new("delete_branch_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                match &mut state {
                    DeleteBranchModalState::Local {
                        branch,
                        upstream_remote,
                        force,
                        also_delete_remote,
                        unmerged_hint,
                    } => {
                        ui.label(if i18n::is_es() {
                            format!("¿Eliminar la rama local '{branch}'?")
                        } else {
                            format!("Delete local branch '{branch}'?")
                        });
                        if *unmerged_hint {
                            ui.add_space(4.0);
                            egui::Frame::NONE
                                .fill(pal.warn_box_bg)
                                .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                                .corner_radius(4.0)
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(i18n::t(
                                            "Esta rama tiene commits que aún no están integrados (not fully merged). Marca 'Forzar eliminación (-D)' si estás seguro de descartarlos.",
                                            "This branch has unmerged commits. Check 'Force delete (-D)' if you are sure you want to discard them.",
                                        ))
                                        .small()
                                        .color(pal.warn_box_fg),
                                    );
                                });
                        }
                        ui.add_space(6.0);
                        ui.checkbox(
                            force,
                            i18n::t(
                                "Forzar eliminación (-D) aunque tenga commits sin fusionar",
                                "Force delete (-D) even if it has unmerged commits",
                            ),
                        );
                        if let Some((remote, remote_branch)) = upstream_remote {
                            ui.checkbox(
                                also_delete_remote,
                                if i18n::is_es() {
                                    format!("Eliminar también en remoto ({remote}/{remote_branch})")
                                } else {
                                    format!("Also delete on remote ({remote}/{remote_branch})")
                                },
                            );
                        }
                    }
                    DeleteBranchModalState::Remote { remote, branch } => {
                        ui.label(if i18n::is_es() {
                            format!("¿Eliminar la rama remota '{remote}/{branch}' en el servidor?")
                        } else {
                            format!("Delete remote branch '{remote}/{branch}' on the server?")
                        });
                        ui.add_space(4.0);
                        let note = if self.settings.enable_remote_branch_actions {
                            i18n::t(
                                "Esta acción ejecutará 'git push --delete' usando las credenciales configuradas en tu equipo.",
                                "This action will run 'git push --delete' using your system credentials.",
                            )
                        } else {
                            i18n::t(
                                "Las acciones remotas están desactivadas en Configuración: se generará el comando para copiar o ejecutar en Terminal.",
                                "Remote actions are disabled in Settings: a command will be generated to copy or run in Terminal.",
                            )
                        };
                        ui.label(RichText::new(note).small().color(pal.text_muted));
                    }
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            ui::Button::danger(i18n::t("Eliminar", "Delete"), &pal),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button(i18n::t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            match state {
                DeleteBranchModalState::Local {
                    branch,
                    upstream_remote,
                    force,
                    also_delete_remote,
                    ..
                } => {
                    let remote_target = if also_delete_remote {
                        upstream_remote
                    } else {
                        None
                    };
                    self.spawn_delete_local_branch(ctx, branch, force, remote_target);
                }
                DeleteBranchModalState::Remote { remote, branch } => {
                    if self.settings.enable_remote_branch_actions {
                        self.spawn_delete_remote_branch(ctx, remote, branch);
                    } else {
                        self.branches.error = Some(
                            i18n::t(
                                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                                "Remote actions are disabled in Settings. Run this command in your terminal:",
                            )
                            .to_string(),
                        );
                        self.branches.fallback_cmd =
                            Some(git::build_remote_delete_command(&remote, &branch));
                    }
                }
            }
        } else if !cancel_clicked && open {
            self.branches.delete_branch_modal = Some(state);
        }
    }

    pub(crate) fn render_create_tag_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.create_tag_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;
        let (next_patch, next_minor, next_major) = state.suggested_tags.clone();

        ui::dialog(format!(
            "{} {}",
            icons::TAG,
            i18n::t("Nuevo tag / versión", "New tag / version")
        ))
        .id(egui::Id::new("create_tag_window"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
        .open(&mut open)
        .resizable(false)
        .default_width(470.0_f32.min(max_w))
        .max_width(max_w)
        .max_height(max_h)
        .show(ctx, |ui| {
            ui.label(i18n::t("Nombre del tag:", "Tag name:"));
            ui.add(
                egui::TextEdit::singleline(&mut state.name)
                    .hint_text(format!(
                        "{} {next_patch}",
                        i18n::t("Ej.", "e.g.")
                    ))
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(i18n::t("Sugerencias:", "Suggestions:"))
                        .small()
                        .color(pal.text_muted),
                );
                for (kind, ver) in [
                    ("Patch", &next_patch),
                    ("Minor", &next_minor),
                    ("Major", &next_major),
                ] {
                    if ui.small_button(format!("{kind}: {ver}")).clicked() {
                        state.name = ver.clone();
                    }
                }
            });
            ui.add_space(4.0);
            ui.checkbox(
                &mut state.require_semver,
                i18n::t(
                    "Exigir versión SemVer válida (ej. v1.2.3 o v1.2.3-release)",
                    "Require valid SemVer version (e.g. v1.2.3 or v1.2.3-release)",
                ),
            );

            let trimmed_name = state.name.trim();
            let live_validation = if trimmed_name.is_empty() {
                None
            } else if trimmed_name.starts_with('-') {
                Some(Err(i18n::t(
                    "No puede empezar con '-'.",
                    "Cannot start with '-'.",
                )
                .to_string()))
            } else if trimmed_name.chars().any(char::is_whitespace)
                || trimmed_name.contains("..")
                || ['~', '^', ':', '\\', '?', '*', '[']
                    .iter()
                    .any(|ch| trimmed_name.contains(*ch))
            {
                Some(Err(i18n::t(
                    "Contiene caracteres inválidos para un tag Git.",
                    "Contains invalid characters for a Git tag.",
                )
                .to_string()))
            } else if self
                .branches.catalog
                .tags
                .iter()
                .any(|t| t.name == trimmed_name)
            {
                Some(Err(i18n::t(
                    "Ya existe un tag local con ese nombre.",
                    "A local tag with that name already exists.",
                )
                .to_string()))
            } else if state.require_semver {
                Some(git::parse_semver_tag(trimmed_name).map(|_| ()))
            } else {
                Some(Ok(()))
            };

            match &live_validation {
                Some(Ok(())) => {
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            icons::CHECK,
                            i18n::t("Nombre de versión/tag válido", "Valid version/tag name")
                        ))
                        .small()
                        .color(pal.accent_blue),
                    );
                }
                Some(Err(msg)) => {
                    ui.label(RichText::new(msg).small().color(pal.error_fg));
                }
                None => {}
            }

            ui.add_space(4.0);
            let target_label = state.target_ref.as_deref().unwrap_or_else(|| {
                i18n::t("HEAD actual (último commit)", "Current HEAD (latest commit)")
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n::t("Commit destino:", "Target commit:"))
                        .small()
                        .color(pal.text_muted),
                );
                ui.label(RichText::new(target_label).small().monospace());
            });

            ui.add_space(4.0);
            ui.label(i18n::t(
                "Mensaje de anotación (opcional; si lo dejas vacío será un tag ligero):",
                "Annotation message (optional; leave empty for a lightweight tag):",
            ));
            ui.add(
                egui::TextEdit::multiline(&mut state.annotation)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );

            let has_remote = self.default_remote_name().is_some();
            if has_remote {
                ui.add_space(4.0);
                ui.checkbox(
                    &mut state.push_after_create,
                    i18n::t(
                        "Hacer Push del tag al remoto inmediatamente",
                        "Push tag to remote immediately",
                    ),
                );
                if state.push_after_create {
                    if self.branches.catalog.remotes.len() > 1 {
                        ui.horizontal(|ui| {
                            ui.label(i18n::t("Remoto:", "Remote:"));
                            egui::ComboBox::from_id_salt("create_tag_remote_combo")
                                .selected_text(&state.remote_name)
                                .show_ui(ui, |ui| {
                                    for r in &self.branches.catalog.remotes {
                                        ui.selectable_value(&mut state.remote_name, r.clone(), r);
                                    }
                                });
                        });
                    }
                    if !self.settings.enable_remote_branch_actions {
                        ui.label(
                            RichText::new(i18n::t(
                                "Las acciones remotas están desactivadas: se creará en local y se mostrará el comando Push para Terminal.",
                                "Remote actions are disabled: it will be created locally and the Push command for Terminal will be shown.",
                            ))
                            .small()
                            .color(pal.text_muted),
                        );
                    }
                }
            }

            ui.separator();
            ui.horizontal(|ui| {
                let can_create = matches!(live_validation, Some(Ok(()))) && !self.is_running_git_action;
                let create_label = if compact_modal {
                    icons::TAG.to_string()
                } else {
                    format!("{} {}", icons::TAG, i18n::t("Crear tag", "Create tag"))
                };
                if ui
                    .add_enabled(can_create, egui::Button::new(create_label))
                    .on_hover_text(i18n::t("Crear tag", "Create tag"))
                    .clicked()
                {
                    confirm_clicked = true;
                }
                let cancel_label = if compact_modal {
                    icons::CLOSE.to_string()
                } else {
                    i18n::t("Cancelar", "Cancel").to_string()
                };
                if ui
                    .button(cancel_label)
                    .on_hover_text(i18n::t("Cancelar", "Cancel"))
                    .clicked()
                {
                    cancel_clicked = true;
                }
            });
        });

        if confirm_clicked {
            self.spawn_create_tag(
                ctx,
                crate::features::branches::actions::CreateTagParams {
                    name: state.name,
                    target_ref: state.target_ref,
                    annotation: state.annotation,
                    require_semver: state.require_semver,
                    push_after_create: state.push_after_create,
                    remote_name: state.remote_name,
                },
            );
        } else if !cancel_clicked && open {
            self.branches.create_tag_modal = Some(state);
        }
    }

    pub(crate) fn render_delete_tag_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.delete_tag_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        ui::dialog(i18n::t("Eliminar tag", "Delete tag"))
            .id(egui::Id::new("delete_tag_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(440.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("¿Eliminar el tag local '{}'?", state.tag_name)
                } else {
                    format!("Delete local tag '{}'?", state.tag_name)
                });
                if let Some(remote) = &state.remote_name {
                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut state.also_delete_remote,
                        if i18n::is_es() {
                            format!("Eliminar también en el remoto '{remote}'")
                        } else {
                            format!("Also delete on remote '{remote}'")
                        },
                    );
                    if state.also_delete_remote && !self.settings.enable_remote_branch_actions {
                        ui.label(
                            RichText::new(i18n::t(
                                "Las acciones remotas están desactivadas: se eliminará en local y se generará el comando para el remoto.",
                                "Remote actions are disabled: it will be deleted locally and the remote command will be generated.",
                            ))
                            .small()
                            .color(pal.text_muted),
                        );
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let del_label = if compact_modal {
                        icons::TRASH.to_string()
                    } else {
                        format!("{} {}", icons::TRASH, i18n::t("Eliminar", "Delete"))
                    };
                    if ui
                        .add_enabled(!self.is_running_git_action, egui::Button::new(del_label))
                        .on_hover_text(i18n::t("Eliminar tag", "Delete tag"))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    let cancel_label = if compact_modal {
                        icons::CLOSE.to_string()
                    } else {
                        i18n::t("Cancelar", "Cancel").to_string()
                    };
                    if ui
                        .button(cancel_label)
                        .on_hover_text(i18n::t("Cancelar", "Cancel"))
                        .clicked()
                    {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            let remote_target = if state.also_delete_remote {
                state.remote_name
            } else {
                None
            };
            self.spawn_delete_tag(ctx, state.tag_name, remote_target);
        } else if !cancel_clicked && open {
            self.branches.delete_tag_modal = Some(state);
        }
    }

    pub(crate) fn render_push_tag_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.confirm_push_tag.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        let title = match &state {
            PushTagConfirmState::Single { .. } => {
                i18n::t("Confirmar Push de Tag", "Confirm Tag Push")
            }
            PushTagConfirmState::All { .. } => {
                i18n::t("Confirmar Push de Tags", "Confirm Push All Tags")
            }
        };

        ui::dialog(title)
            .id(egui::Id::new("push_tag_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                match &mut state {
                    PushTagConfirmState::Single {
                        tag_name,
                        remote_name,
                    } => {
                        ui.label(if i18n::is_es() {
                            format!("Se subirá el tag '{tag_name}' al remoto '{remote_name}'.")
                        } else {
                            format!("Push tag '{tag_name}' to remote '{remote_name}'.")
                        });
                        if self.branches.catalog.remotes.len() > 1 {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(i18n::t("Remoto:", "Remote:"));
                                egui::ComboBox::from_id_salt("push_single_tag_remote")
                                    .selected_text(remote_name.as_str())
                                    .show_ui(ui, |ui| {
                                        for r in &self.branches.catalog.remotes {
                                            ui.selectable_value(remote_name, r.clone(), r);
                                        }
                                    });
                            });
                        }
                    }
                    PushTagConfirmState::All {
                        remote_name,
                        tag_count,
                    } => {
                        ui.label(if i18n::is_es() {
                            format!("Se subirán todos los tags locales ({tag_count}) al remoto '{remote_name}' (--tags).")
                        } else {
                            format!("Push all local tags ({tag_count}) to remote '{remote_name}' (--tags).")
                        });
                        if self.branches.catalog.remotes.len() > 1 {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(i18n::t("Remoto:", "Remote:"));
                                egui::ComboBox::from_id_salt("push_all_tags_remote")
                                    .selected_text(remote_name.as_str())
                                    .show_ui(ui, |ui| {
                                        for r in &self.branches.catalog.remotes {
                                            ui.selectable_value(remote_name, r.clone(), r);
                                        }
                                    });
                            });
                        }
                    }
                }
                let selected_remote_url = match &state {
                    PushTagConfirmState::Single { remote_name, .. }
                    | PushTagConfirmState::All { remote_name, .. } => {
                        self.remote_url_for_name(remote_name)
                    }
                };
                if let Some(url) = selected_remote_url {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{} {url}", icons::GLOBE))
                            .small()
                            .monospace()
                            .color(pal.text_muted),
                    );
                }
                ui.add_space(4.0);
                let note = if self.settings.enable_remote_branch_actions {
                    i18n::t(
                        "Usa las credenciales configuradas en tu equipo. Si el tag inicia un workflow de release (ej. v*), se ejecutará en el remoto.",
                        "Uses your system credentials. If the tag matches a release workflow (e.g. v*), it will trigger on the remote.",
                    )
                } else {
                    i18n::t(
                        "Las acciones de red están desactivadas en Configuración: se generará el comando listo para Terminal.",
                        "Network actions are disabled in Settings: a command ready for Terminal will be generated.",
                    )
                };
                ui.label(RichText::new(note).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    let push_label = if compact_modal {
                        icons::CLOUD_UPLOAD.to_string()
                    } else {
                        format!(
                            "{} {}",
                            icons::CLOUD_UPLOAD,
                            i18n::t("Hacer Push", "Push")
                        )
                    };
                    if ui
                        .add_enabled(!self.is_running_git_action, egui::Button::new(push_label))
                        .on_hover_text(i18n::t("Subir al remoto", "Push to remote"))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    let cancel_label = if compact_modal {
                        icons::CLOSE.to_string()
                    } else {
                        i18n::t("Cancelar", "Cancel").to_string()
                    };
                    if ui
                        .button(cancel_label)
                        .on_hover_text(i18n::t("Cancelar", "Cancel"))
                        .clicked()
                    {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            match state {
                PushTagConfirmState::Single {
                    tag_name,
                    remote_name,
                } => self.spawn_push_tag(ctx, remote_name, tag_name),
                PushTagConfirmState::All { remote_name, .. } => {
                    self.spawn_push_all_tags(ctx, remote_name);
                }
            }
        } else if !cancel_clicked && open {
            self.branches.confirm_push_tag = Some(state);
        }
    }

    pub(crate) fn render_remote_form_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.branches.remote_form_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        let title = if state.editing_name.is_some() {
            format!(
                "{} {}",
                icons::GLOBE,
                i18n::t("Editar remoto", "Edit remote")
            )
        } else {
            format!(
                "{} {}",
                icons::GLOBE,
                i18n::t("Agregar remoto", "Add remote")
            )
        };

        ui::dialog(title)
            .id(egui::Id::new("remote_form_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(480.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(i18n::t("Nombre del remoto:", "Remote name:"));
                ui.add(
                    egui::TextEdit::singleline(&mut state.name)
                        .hint_text("origin")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                ui.label(i18n::t("URL del repositorio (fetch):", "Repository URL (fetch):"));
                ui.add(
                    egui::TextEdit::singleline(&mut state.fetch_url)
                        .hint_text(i18n::t(
                            "https://github.com/usuario/repo.git  o  git@github.com:usuario/repo.git",
                            "https://github.com/user/repo.git  or  git@github.com:user/repo.git",
                        ))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                ui.checkbox(
                    &mut state.custom_push_url,
                    i18n::t(
                        "Usar URL diferente para Push (--push)",
                        "Use a different URL for Push (--push)",
                    ),
                );
                if state.custom_push_url {
                    ui.add_space(4.0);
                    ui.label(i18n::t("URL de Push:", "Push URL:"));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.push_url)
                            .hint_text(i18n::t(
                                "Ej. git@github.com:usuario/repo.git",
                                "e.g. git@github.com:user/repo.git",
                            ))
                            .desired_width(f32::INFINITY),
                    );
                }

                let trimmed_name = state.name.trim();
                let trimmed_fetch = state.fetch_url.trim();
                let duplicate_name = !trimmed_name.is_empty()
                    && state.editing_name.as_deref() != Some(trimmed_name)
                    && self
                        .branches.catalog
                        .remote_entries
                        .iter()
                        .any(|r| r.name == trimmed_name);

                let validation = if trimmed_name.is_empty() && trimmed_fetch.is_empty() {
                    None
                } else if duplicate_name {
                    Some(Err(if i18n::is_es() {
                        format!("Ya existe un remoto llamado '{trimmed_name}'.")
                    } else {
                        format!("A remote named '{trimmed_name}' already exists.")
                    }))
                } else if let Err(err) = git::validate_remote_name(&state.name) {
                    Some(Err(err))
                } else if let Err(err) = git::validate_remote_url(&state.fetch_url) {
                    Some(Err(err))
                } else if state.custom_push_url {
                    Some(git::validate_remote_url(&state.push_url).map(|_| ()))
                } else {
                    Some(Ok(()))
                };

                ui.add_space(4.0);
                match &validation {
                    Some(Ok(())) => {
                        let preview = git::RemoteEntry {
                            name: trimmed_name.to_string(),
                            fetch_url: trimmed_fetch.to_string(),
                            push_url: String::new(),
                        };
                        ui.label(
                            RichText::new(format!(
                                "{} {} ({})",
                                icons::CHECK,
                                i18n::t("Configuración de remoto válida", "Valid remote configuration"),
                                preview.protocol_badge()
                            ))
                            .small()
                            .color(pal.accent_blue),
                        );
                    }
                    Some(Err(msg)) => {
                        ui.label(RichText::new(msg).small().color(pal.error_fg));
                    }
                    None => {}
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let can_save =
                        matches!(validation, Some(Ok(()))) && !self.is_running_git_action;
                    let save_label = if compact_modal {
                        icons::CHECK.to_string()
                    } else {
                        format!(
                            "{} {}",
                            icons::CHECK,
                            if state.editing_name.is_some() {
                                i18n::t("Guardar cambios", "Save changes")
                            } else {
                                i18n::t("Agregar remoto", "Add remote")
                            }
                        )
                    };
                    if ui
                        .add_enabled(can_save, egui::Button::new(save_label))
                        .on_hover_text(i18n::t("Guardar remoto", "Save remote"))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    let cancel_label = if compact_modal {
                        icons::CLOSE.to_string()
                    } else {
                        i18n::t("Cancelar", "Cancel").to_string()
                    };
                    if ui
                        .button(cancel_label)
                        .on_hover_text(i18n::t("Cancelar", "Cancel"))
                        .clicked()
                    {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            let push_opt = state
                .custom_push_url
                .then(|| state.push_url.trim().to_string())
                .filter(|s| !s.is_empty());
            self.spawn_save_remote(
                ctx,
                state.editing_name,
                state.name,
                state.fetch_url,
                push_opt,
            );
        } else if !cancel_clicked && open {
            self.branches.remote_form_modal = Some(state);
        }
    }

    pub(crate) fn render_delete_remote_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(state) = self.branches.confirm_delete_remote.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);
        let compact_modal =
            self.settings.toolbar_density.resolve_compact_cards(max_w) || max_w < 640.0;

        ui::dialog(i18n::t("Eliminar remoto", "Remove remote"))
            .id(egui::Id::new("delete_remote_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("¿Quitar el remoto '{}' de este repositorio local?", state.remote_name)
                } else {
                    format!("Remove remote '{}' from this local repository?", state.remote_name)
                });
                if !state.fetch_url.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("{} {}", icons::GLOBE, state.fetch_url))
                            .small()
                            .monospace()
                            .color(pal.text_muted),
                    );
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::t(
                        "Solo elimina el enlace local (git remote remove); no borra nada en el servidor remoto.",
                        "Only removes the local remote link (git remote remove); nothing is deleted on the remote server.",
                    ))
                    .small()
                    .color(pal.text_muted),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    let del_label = if compact_modal {
                        icons::TRASH.to_string()
                    } else {
                        format!("{} {}", icons::TRASH, i18n::t("Eliminar", "Remove"))
                    };
                    if ui
                        .add_enabled(!self.is_running_git_action, egui::Button::new(del_label))
                        .on_hover_text(i18n::t("Eliminar remoto", "Remove remote"))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    let cancel_label = if compact_modal {
                        icons::CLOSE.to_string()
                    } else {
                        i18n::t("Cancelar", "Cancel").to_string()
                    };
                    if ui
                        .button(cancel_label)
                        .on_hover_text(i18n::t("Cancelar", "Cancel"))
                        .clicked()
                    {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_remove_remote(ctx, state.remote_name);
        } else if !cancel_clicked && open {
            self.branches.confirm_delete_remote = Some(state);
        }
    }
}
