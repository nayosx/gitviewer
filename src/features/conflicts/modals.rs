use eframe::egui::{self, RichText, Stroke};

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::i18n::{self, t};
use crate::icons;
use crate::theme;
use crate::ui;

impl GitDiffApp {
    pub(crate) fn render_merge_banner(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
    ) {
        if !self.conflicts.merge_state.is_active() {
            return;
        }
        let conflict_count = self.conflicts.merge_state.conflicted_files.len();
        let ready = conflict_count == 0;
        let (bg, border, fg) = if ready {
            (
                pal.conflict_resolved_bg,
                pal.conflict_resolved_border,
                pal.conflict_resolved_fg,
            )
        } else {
            (pal.warn_box_bg, pal.warn_box_border, pal.warn_box_fg)
        };

        let mut open_resolver = false;
        let mut back_to_changes = false;
        let mut continue_op = false;
        let mut abort_op = false;

        egui::Frame::NONE
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let op_text = self
                        .conflicts
                        .merge_state
                        .operation
                        .map(|op| op.label())
                        .unwrap_or_else(|| t("Conflictos detectados", "Conflicts detected"));
                    ui.label(
                        RichText::new(format!(
                            "{} {op_text}",
                            if ready { icons::CHECK } else { icons::WARNING }
                        ))
                        .strong()
                        .color(fg),
                    );
                    if let Some(src) = &self.conflicts.merge_state.source_label {
                        ui.label(
                            RichText::new(format!("({src})"))
                                .small()
                                .monospace()
                                .color(pal.ref_fg)
                                .background_color(pal.ref_local_bg),
                        );
                    }
                    let count_msg = if ready {
                        t(
                            "· Todos los conflictos resueltos",
                            "· All conflicts resolved",
                        )
                        .to_string()
                    } else if i18n::is_es() {
                        format!("· {conflict_count} archivo(s) con conflictos")
                    } else {
                        format!("· {conflict_count} conflicted file(s)")
                    };
                    ui.label(RichText::new(count_msg).small().color(fg));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.conflicts.merge_state.operation.is_some()
                            && ui
                                .add_enabled(
                                    !self.is_running_git_action,
                                    egui::Button::new(
                                        RichText::new(t("Abortar", "Abort")).color(pal.error_fg),
                                    )
                                    .small(),
                                )
                                .clicked()
                        {
                            abort_op = true;
                        }

                        if self.conflicts.merge_state.operation.is_some() {
                            let finish_lbl = t("Finalizar / Continuar", "Finalize / Continue");
                            let fin_btn = ui.add_enabled(
                                ready && !self.is_running_git_action,
                                egui::Button::new(
                                    RichText::new(format!("{} {finish_lbl}", icons::CHECK)).color(
                                        if ready {
                                            pal.commit_btn_fg
                                        } else {
                                            pal.text_muted
                                        },
                                    ),
                                )
                                .fill(if ready {
                                    pal.commit_btn_enabled
                                } else {
                                    pal.commit_btn_disabled
                                })
                                .small(),
                            );
                            let fin_clicked = fin_btn.clicked();
                            if !ready {
                                fin_btn.on_disabled_hover_text(t(
                                    "Resuelve todos los conflictos antes de continuar",
                                    "Resolve all conflicts before continuing",
                                ));
                            }
                            if fin_clicked {
                                continue_op = true;
                            }
                        }

                        if self.active_view == MainWorkspaceView::Changes {
                            let res_lbl = if i18n::is_es() {
                                format!("Resolver conflictos ({conflict_count})")
                            } else {
                                format!("Resolve conflicts ({conflict_count})")
                            };
                            if ui
                                .small_button(format!("{} {res_lbl}", icons::DIFF))
                                .clicked()
                            {
                                open_resolver = true;
                            }
                        } else if ui
                            .add(
                                ui::Button::icon(
                                    icons::CHEVRON_LEFT,
                                    t("Volver a cambios", "Back to changes"),
                                )
                                .compact(),
                            )
                            .clicked()
                        {
                            back_to_changes = true;
                        }
                    });
                });
            });
        ui.add_space(4.0);

        if open_resolver {
            self.open_conflict_resolver_for(ctx, None);
        } else if back_to_changes {
            self.active_view = MainWorkspaceView::Changes;
        }
        if continue_op {
            self.request_continue_merge(ctx);
        }
        if abort_op {
            self.conflicts.confirm_abort_merge = true;
        }
    }

    pub(crate) fn render_finish_merge_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.conflicts.confirm_finish_merge.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        ui::dialog(i18n::t("Finalizar Merge", "Finalize Merge"))
            .id(egui::Id::new("finish_merge_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(480.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(i18n::t(
                    "Mensaje del commit de merge:",
                    "Merge commit message:",
                ));
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::multiline(&mut state.commit_message)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::t(
                        "Si lo dejas vacío, Git usará el mensaje predeterminado del merge (--no-edit).",
                        "If left empty, Git will use the default merge message (--no-edit).",
                    ))
                    .small()
                    .color(pal.text_muted),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(
                                RichText::new(i18n::t("Confirmar merge", "Commit merge"))
                                    .color(pal.commit_btn_fg),
                            )
                            .fill(pal.commit_btn_enabled),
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
            let msg = (!state.commit_message.trim().is_empty()).then_some(state.commit_message);
            self.spawn_continue_merge(ctx, state.operation, msg);
        } else if !cancel_clicked && open {
            self.conflicts.confirm_finish_merge = Some(state);
        }
    }

    pub(crate) fn render_abort_merge_confirm_modal(&mut self, ctx: &egui::Context) {
        if !self.conflicts.confirm_abort_merge {
            return;
        }
        let Some(op) = self.conflicts.merge_state.operation else {
            self.conflicts.confirm_abort_merge = false;
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        ui::dialog(i18n::t("Abortar operación", "Abort operation"))
            .id(egui::Id::new("abort_merge_confirm_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .resizable(false)
            .default_width(440.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!(
                        "¿Abortar la operación actual ({}) y revertir los cambios de resolución sin confirmar?",
                        op.label()
                    )
                } else {
                    format!(
                        "Abort the active operation ({}) and discard uncommitted resolution changes?",
                        op.label()
                    )
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::t(
                        "Esto restaurará el repositorio al estado previo al conflicto.",
                        "This will restore the repository to the state before the conflict.",
                    ))
                    .small()
                    .color(pal.warn_box_fg),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            ui::Button::danger(t("Abortar", "Abort"), &pal),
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
            self.conflicts.confirm_abort_merge = false;
            self.spawn_abort_merge(ctx, op);
        } else if cancel_clicked || !open {
            self.conflicts.confirm_abort_merge = false;
        }
    }
}
