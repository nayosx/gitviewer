use std::collections::{HashMap, HashSet};
use std::path::Path;

use eframe::egui;
use eframe::egui::{Color32, FontId, RichText, ScrollArea, Stroke};

use crate::features::conflicts::parser::{
    ConflictBlock, ConflictChoice, HoverPreview, MergeSegment, ParsedConflictFile,
};
use crate::git::{DeleteModifyResolution, RepoMergeState, WorkingFile};
use crate::i18n::{self, t};
use crate::icons;
use crate::theme::ThemePalette;
use crate::ui::{self, tokens, typography};

pub enum MergeViewAction {
    BackToChanges,
    SelectFile(String),
    ReloadFile(String),
    SaveAndStage {
        rel_path: String,
        content: String,
    },
    SaveDraftOnly {
        rel_path: String,
        content: String,
    },
    ResolveDeleteModify {
        rel_path: String,
        resolution: DeleteModifyResolution,
    },
    MarkResolvedWithoutWrite(String),
    OpenInEditor(String),
    OpenExplorer(String),
    CopyPath(String),
    ContinueOperation,
    AbortOperation,
}

#[derive(Clone, Copy)]
struct SideVisuals {
    bg: Color32,
    fg: Color32,
    border: Color32,
    border_width: f32,
    tag: Option<(&'static str, Color32)>,
}

fn compute_side_visuals(hover: HoverPreview, pal: &ThemePalette) -> (SideVisuals, SideVisuals) {
    let cur_base = SideVisuals {
        bg: pal.conflict_current_bg,
        fg: pal.conflict_current_fg,
        border: pal.conflict_current_border,
        border_width: 1.0_f32,
        tag: None,
    };
    let inc_base = SideVisuals {
        bg: pal.conflict_incoming_bg,
        fg: pal.conflict_incoming_fg,
        border: pal.conflict_incoming_border,
        border_width: 1.0_f32,
        tag: None,
    };

    match hover {
        HoverPreview::None | HoverPreview::Manual => (cur_base, inc_base),
        HoverPreview::Current => (
            SideVisuals {
                bg: pal.conflict_current_hover_bg,
                fg: pal.conflict_current_fg,
                border: pal.conflict_current_hover_border,
                border_width: 2.0_f32,
                tag: Some((t("✓ Se conserva", "✓ Kept"), pal.success_fg)),
            },
            SideVisuals {
                bg: pal.conflict_dim_bg,
                fg: pal.conflict_dim_fg,
                border: pal.divider,
                border_width: 1.0_f32,
                tag: Some((t("✕ Se descarta", "✕ Discarded"), pal.text_muted)),
            },
        ),
        HoverPreview::Incoming => (
            SideVisuals {
                bg: pal.conflict_dim_bg,
                fg: pal.conflict_dim_fg,
                border: pal.divider,
                border_width: 1.0_f32,
                tag: Some((t("✕ Se descarta", "✕ Discarded"), pal.text_muted)),
            },
            SideVisuals {
                bg: pal.conflict_incoming_hover_bg,
                fg: pal.conflict_incoming_fg,
                border: pal.conflict_incoming_hover_border,
                border_width: 2.0_f32,
                tag: Some((t("✓ Se conserva", "✓ Kept"), pal.success_fg)),
            },
        ),
        HoverPreview::BothCurrentFirst => (
            SideVisuals {
                bg: pal.conflict_current_hover_bg,
                fg: pal.conflict_current_fg,
                border: pal.conflict_current_hover_border,
                border_width: 2.0_f32,
                tag: Some((t("✓ 1º", "✓ 1st"), pal.success_fg)),
            },
            SideVisuals {
                bg: pal.conflict_incoming_hover_bg,
                fg: pal.conflict_incoming_fg,
                border: pal.conflict_incoming_hover_border,
                border_width: 2.0_f32,
                tag: Some((t("✓ 2º", "✓ 2nd"), pal.success_fg)),
            },
        ),
        HoverPreview::BothIncomingFirst => (
            SideVisuals {
                bg: pal.conflict_current_hover_bg,
                fg: pal.conflict_current_fg,
                border: pal.conflict_current_hover_border,
                border_width: 2.0_f32,
                tag: Some((t("✓ 2º", "✓ 2nd"), pal.success_fg)),
            },
            SideVisuals {
                bg: pal.conflict_incoming_hover_bg,
                fg: pal.conflict_incoming_fg,
                border: pal.conflict_incoming_hover_border,
                border_width: 2.0_f32,
                tag: Some((t("✓ 1º", "✓ 1st"), pal.success_fg)),
            },
        ),
    }
}

fn choice_badge_text(choice: &ConflictChoice) -> &'static str {
    match choice {
        ConflictChoice::Current => t("✓ Actual", "✓ Current"),
        ConflictChoice::Incoming => t("✓ Entrante", "✓ Incoming"),
        ConflictChoice::BothCurrentFirst => t("Ambos (actual primero)", "Both (current first)"),
        ConflictChoice::BothIncomingFirst => t("Ambos (entrante primero)", "Both (incoming first)"),
        ConflictChoice::Manual(_) => t("✓ Manual", "✓ Manual"),
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = s.chars().take(keep).collect();
    format!("{prefix}…")
}

#[allow(clippy::too_many_arguments)]
pub fn render_merge_resolver(
    ui: &mut egui::Ui,
    merge_state: &RepoMergeState,
    file_cache: &mut HashMap<String, ParsedConflictFile>,
    selected_file: &mut Option<String>,
    active_conflict_idx: &mut usize,
    pending_scroll_conflict: &mut Option<usize>,
    expanded_contexts: &mut HashSet<(String, usize)>,
    pal: &ThemePalette,
    word_wrap: bool,
    git_action_busy: bool,
    editor_label: Option<&str>,
) -> Option<MergeViewAction> {
    let mut action: Option<MergeViewAction> = None;

    if merge_state.conflicted_files.is_empty() {
        render_all_resolved_empty_state(ui, merge_state, pal, git_action_busy, &mut action);
        return action;
    }

    // Ensure selected_file is valid
    if selected_file
        .as_deref()
        .is_none_or(|p| !merge_state.conflicted_files.iter().any(|f| f.path == p))
    {
        *selected_file = Some(merge_state.conflicted_files[0].path.clone());
        *active_conflict_idx = 0;
        *pending_scroll_conflict = None;
    }

    let avail_w = ui.available_width();
    if avail_w >= 760.0 {
        let avail_h = ui.available_height().max(200.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(248.0, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    render_file_sidebar(
                        ui,
                        &merge_state.conflicted_files,
                        file_cache,
                        selected_file.as_deref(),
                        pal,
                        &mut action,
                    );
                },
            );
            ui.separator();
            ui.vertical(|ui| {
                ui.set_min_width(ui.available_width());
                if let Some(rel_path) = selected_file.clone() {
                    render_active_file_pane(
                        ui,
                        &rel_path,
                        file_cache,
                        active_conflict_idx,
                        pending_scroll_conflict,
                        expanded_contexts,
                        pal,
                        word_wrap,
                        git_action_busy,
                        editor_label,
                        &mut action,
                    );
                }
            });
        });
    } else {
        render_compact_file_strip(
            ui,
            &merge_state.conflicted_files,
            file_cache,
            selected_file.as_deref(),
            pal,
            &mut action,
        );
        ui.separator();
        if let Some(rel_path) = selected_file.clone() {
            render_active_file_pane(
                ui,
                &rel_path,
                file_cache,
                active_conflict_idx,
                pending_scroll_conflict,
                expanded_contexts,
                pal,
                word_wrap,
                git_action_busy,
                editor_label,
                &mut action,
            );
        }
    }

    action
}

fn render_all_resolved_empty_state(
    ui: &mut egui::Ui,
    merge_state: &RepoMergeState,
    pal: &ThemePalette,
    git_action_busy: bool,
    action: &mut Option<MergeViewAction>,
) {
    ui.add_space(24.0);
    egui::Frame::NONE
        .fill(pal.conflict_resolved_bg)
        .stroke(Stroke::new(1.0_f32, pal.conflict_resolved_border))
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(20, 18))
        .show(ui, |ui| {
            ui.set_max_width(580.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::CHECK)
                        .size(20.0)
                        .color(pal.conflict_resolved_fg),
                );
                ui.strong(
                    RichText::new(t(
                        "Todos los conflictos están resueltos",
                        "All conflicts are resolved",
                    ))
                    .size(16.0)
                    .color(pal.conflict_resolved_fg),
                );
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(if let Some(op) = merge_state.operation {
                    if i18n::is_es() {
                        format!(
                            "No quedan archivos en conflicto ({}). Ya puedes finalizar la operación o volver a revisar tus cambios.",
                            op.label()
                        )
                    } else {
                        format!(
                            "No conflicted files remain ({}). You can finalize the operation or return to review your changes.",
                            op.label()
                        )
                    }
                } else {
                    t(
                        "No quedan archivos marcados en conflicto.",
                        "No conflicted files remain.",
                    )
                    .to_string()
                })
                .color(pal.text_muted),
            );
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if merge_state.operation.is_some()
                    && ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(
                                RichText::new(format!(
                                    "{} {}",
                                    icons::CHECK,
                                    t("Finalizar / Continuar", "Finalize / Continue")
                                ))
                                .color(pal.commit_btn_fg),
                            )
                            .fill(pal.commit_btn_enabled),
                        )
                        .clicked()
                {
                    *action = Some(MergeViewAction::ContinueOperation);
                }
                if ui
                    .add(ui::Button::icon(icons::CHEVRON_LEFT, t("Volver a cambios", "Back to changes")).compact())
                    .clicked()
                {
                    *action = Some(MergeViewAction::BackToChanges);
                }
                if merge_state.operation.is_some()
                    && ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(
                                RichText::new(t("Abortar", "Abort")).color(pal.error_fg),
                            ),
                        )
                        .clicked()
                {
                    *action = Some(MergeViewAction::AbortOperation);
                }
            });
        });
}

fn file_progress_badge(
    file: &WorkingFile,
    cached: Option<&ParsedConflictFile>,
    pal: &ThemePalette,
) -> (String, Color32) {
    let Some(parsed) = cached else {
        return (file.status.clone(), pal.status_modified);
    };
    let total = parsed.conflict_count();
    if parsed.is_delete_modify() || parsed.is_binary || total == 0 {
        return (file.status.clone(), pal.warn_box_fg);
    }
    let resolved = parsed.resolved_count();
    let label = if resolved == total {
        format!("✓ {resolved}/{total}")
    } else {
        format!("{resolved}/{total}")
    };
    let color = if resolved == total {
        pal.success_fg
    } else {
        pal.warn_box_fg
    };
    (label, color)
}

fn render_file_sidebar(
    ui: &mut egui::Ui,
    conflicted_files: &[WorkingFile],
    file_cache: &HashMap<String, ParsedConflictFile>,
    selected_path: Option<&str>,
    pal: &ThemePalette,
    action: &mut Option<MergeViewAction>,
) {
    let count = conflicted_files.len();
    ui.strong(if i18n::is_es() {
        format!("Archivos en conflicto ({count})")
    } else {
        format!("Conflicted files ({count})")
    });
    ui.add_space(6.0);

    ScrollArea::vertical()
        .id_salt("merge_files_sidebar_scroll")
        .show(ui, |ui| {
            for f in conflicted_files {
                let is_selected = selected_path == Some(f.path.as_str());
                let cached = file_cache.get(&f.path);
                let (prog_text, prog_color) = file_progress_badge(f, cached, pal);

                let p = Path::new(&f.path);
                let file_name = p.file_name().and_then(|n| n.to_str()).unwrap_or(&f.path);
                let parent_dir = p
                    .parent()
                    .and_then(|d| d.to_str())
                    .filter(|s| !s.is_empty());

                let frame = egui::Frame::NONE
                    .fill(if is_selected {
                        pal.card_selected_bg
                    } else {
                        pal.card_bg
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if is_selected {
                            pal.card_selected_border
                        } else {
                            pal.card_border
                        },
                    ))
                    .corner_radius(tokens::CARD_RADIUS)
                    .inner_margin(egui::Margin::symmetric(8, 6));

                let resp = frame
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&f.status)
                                    .small()
                                    .monospace()
                                    .strong()
                                    .color(pal.warn_box_fg)
                                    .background_color(pal.warn_box_bg),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(prog_text).small().strong().color(prog_color),
                                    );
                                },
                            );
                        });
                        ui.add(egui::Label::new(RichText::new(file_name).strong()).truncate());
                        if let Some(dir) = parent_dir {
                            ui.add(
                                egui::Label::new(RichText::new(dir).small().color(pal.text_muted))
                                    .truncate(),
                            );
                        }
                    })
                    .response
                    .interact(egui::Sense::click())
                    .on_hover_text(&f.path);

                if resp.clicked() && !is_selected {
                    *action = Some(MergeViewAction::SelectFile(f.path.clone()));
                }
                ui.add_space(4.0);
            }
        });
}

fn render_compact_file_strip(
    ui: &mut egui::Ui,
    conflicted_files: &[WorkingFile],
    file_cache: &HashMap<String, ParsedConflictFile>,
    selected_path: Option<&str>,
    pal: &ThemePalette,
    action: &mut Option<MergeViewAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(if i18n::is_es() {
            format!("Conflictos ({}):", conflicted_files.len())
        } else {
            format!("Conflicts ({}):", conflicted_files.len())
        });
        for f in conflicted_files {
            let is_selected = selected_path == Some(f.path.as_str());
            let (prog_text, _) = file_progress_badge(f, file_cache.get(&f.path), pal);
            let name = Path::new(&f.path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&f.path);
            let lbl = format!("{} · {name} ({prog_text})", f.status);
            if ui
                .selectable_label(is_selected, lbl)
                .on_hover_text(&f.path)
                .clicked()
                && !is_selected
            {
                *action = Some(MergeViewAction::SelectFile(f.path.clone()));
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_active_file_pane(
    ui: &mut egui::Ui,
    rel_path: &str,
    file_cache: &mut HashMap<String, ParsedConflictFile>,
    active_conflict_idx: &mut usize,
    pending_scroll_conflict: &mut Option<usize>,
    expanded_contexts: &mut HashSet<(String, usize)>,
    pal: &ThemePalette,
    word_wrap: bool,
    git_action_busy: bool,
    editor_label: Option<&str>,
    action: &mut Option<MergeViewAction>,
) {
    // Top file bar
    ui.horizontal_wrapped(|ui| {
        if ui
            .add(
                ui::Button::icon(
                    icons::CHEVRON_LEFT,
                    t("Volver a cambios", "Back to changes"),
                )
                .compact(),
            )
            .clicked()
        {
            *action = Some(MergeViewAction::BackToChanges);
        }
        ui.separator();
        ui.label(RichText::new(rel_path).monospace().strong());

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button(format!("{} {}", icons::REFRESH, t("Recargar", "Reload")))
                .on_hover_text(t(
                    "Recargar archivo desde el disco (descarta decisiones sin guardar)",
                    "Reload file from disk (discards unsaved choices)",
                ))
                .clicked()
            {
                *action = Some(MergeViewAction::ReloadFile(rel_path.to_string()));
            }
            if ui
                .small_button(format!("{} {}", icons::COPY, t("Copiar ruta", "Copy path")))
                .clicked()
            {
                *action = Some(MergeViewAction::CopyPath(rel_path.to_string()));
            }
            if ui
                .small_button(format!("{} {}", icons::FOLDER, t("Carpeta", "Folder")))
                .clicked()
            {
                *action = Some(MergeViewAction::OpenExplorer(rel_path.to_string()));
            }
            if let Some(ed) = editor_label
                && ui
                    .small_button(format!("{} {ed}", icons::LINK_EXTERNAL))
                    .on_hover_text(if i18n::is_es() {
                        format!("Abrir {rel_path} en {ed}")
                    } else {
                        format!("Open {rel_path} in {ed}")
                    })
                    .clicked()
            {
                *action = Some(MergeViewAction::OpenInEditor(rel_path.to_string()));
            }
        });
    });

    let Some(parsed) = file_cache.get_mut(rel_path) else {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new(t(
                    "Cargando archivo en conflicto...",
                    "Loading conflicted file...",
                ))
                .color(pal.text_muted),
            );
        });
        return;
    };

    if let Some(err) = &parsed.read_error {
        ui.add_space(8.0);
        ui.colored_label(pal.error_fg, err);
        return;
    }

    let total_conflicts = parsed.conflict_count();
    let resolved_conflicts = parsed.resolved_count();
    let all_resolved = parsed.all_resolved();
    let is_special = parsed.is_delete_modify() || parsed.is_binary || parsed.missing_on_disk;

    if is_special || total_conflicts == 0 {
        ui.separator();
        render_special_conflict_card(ui, parsed, pal, git_action_busy, editor_label, action);
        return;
    }

    if *active_conflict_idx >= total_conflicts {
        *active_conflict_idx = total_conflicts.saturating_sub(1);
    }

    // Second action bar: progress + prev/next + bulk + save
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        let prog_label = if i18n::is_es() {
            format!("Resueltos: {resolved_conflicts} / {total_conflicts}")
        } else {
            format!("Resolved: {resolved_conflicts} / {total_conflicts}")
        };
        ui.label(RichText::new(prog_label).strong().color(if all_resolved {
            pal.success_fg
        } else {
            pal.warn_box_fg
        }));

        ui.separator();
        if ui
            .small_button(format!("{} {}", icons::ARROW_UP, t("Anterior", "Prev")))
            .clicked()
        {
            if *active_conflict_idx == 0 {
                *active_conflict_idx = total_conflicts - 1;
            } else {
                *active_conflict_idx -= 1;
            }
            *pending_scroll_conflict = Some(*active_conflict_idx);
        }
        if ui
            .small_button(format!("{} {}", icons::ARROW_DOWN, t("Siguiente", "Next")))
            .clicked()
        {
            *active_conflict_idx = (*active_conflict_idx + 1) % total_conflicts;
            *pending_scroll_conflict = Some(*active_conflict_idx);
        }

        ui.separator();
        let bulk_enabled = !git_action_busy;
        if ui
            .add_enabled(
                bulk_enabled,
                egui::Button::new(t("Todos Actual", "All Current")).small(),
            )
            .on_hover_text(t(
                "Aplicar la versión local (HEAD) a todos los conflictos de este archivo",
                "Apply local version (HEAD) to all conflicts in this file",
            ))
            .clicked()
        {
            parsed.apply_all(ConflictChoice::Current);
        }
        if ui
            .add_enabled(
                bulk_enabled,
                egui::Button::new(t("Todos Entrante", "All Incoming")).small(),
            )
            .on_hover_text(t(
                "Aplicar la versión entrante a todos los conflictos de este archivo",
                "Apply incoming version to all conflicts in this file",
            ))
            .clicked()
        {
            parsed.apply_all(ConflictChoice::Incoming);
        }
        if ui
            .add_enabled(
                bulk_enabled,
                egui::Button::new(t("Todos Ambos", "All Both")).small(),
            )
            .on_hover_text(t(
                "Conservar ambos bloques (Actual seguido de Entrante) en todo el archivo",
                "Keep both blocks (Current followed by Incoming) in the entire file",
            ))
            .clicked()
        {
            parsed.apply_all(ConflictChoice::BothCurrentFirst);
        }
        if resolved_conflicts > 0
            && ui
                .add_enabled(
                    bulk_enabled,
                    egui::Button::new(t("Reiniciar", "Reset")).small(),
                )
                .on_hover_text(t(
                    "Deshacer todas las decisiones de este archivo",
                    "Undo all conflict choices in this file",
                ))
                .clicked()
        {
            parsed.reset_all();
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let remaining = total_conflicts.saturating_sub(resolved_conflicts);
            let save_btn = ui.add_enabled(
                all_resolved && !git_action_busy,
                egui::Button::new(
                    RichText::new(format!(
                        "{} {}",
                        icons::CHECK,
                        t(
                            "Guardar y marcar resuelto (git add)",
                            "Save & mark resolved (git add)"
                        )
                    ))
                    .color(if all_resolved {
                        pal.commit_btn_fg
                    } else {
                        pal.text_muted
                    }),
                )
                .fill(if all_resolved {
                    pal.commit_btn_enabled
                } else {
                    pal.commit_btn_disabled
                }),
            );
            let save_clicked = save_btn.clicked();
            if !all_resolved {
                let tip = if i18n::is_es() {
                    format!(
                        "Falta resolver {remaining} conflicto(s) antes de marcar como resuelto."
                    )
                } else {
                    format!("Resolve {remaining} remaining conflict(s) before marking resolved.")
                };
                save_btn.on_disabled_hover_text(tip);
            }
            if save_clicked {
                *action = Some(MergeViewAction::SaveAndStage {
                    rel_path: parsed.rel_path.clone(),
                    content: parsed.render_resolved_text(),
                });
            }

            if parsed.dirty
                && !all_resolved
                && ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(t("Guardar borrador", "Save draft")).small(),
                    )
                    .on_hover_text(t(
                        "Guarda las resoluciones actuales en el archivo sin hacer git add",
                        "Writes current choices to disk without running git add",
                    ))
                    .clicked()
            {
                *action = Some(MergeViewAction::SaveDraftOnly {
                    rel_path: parsed.rel_path.clone(),
                    content: parsed.render_resolved_text(),
                });
            }
        });
    });

    ui.separator();

    // Main conflict body scroll area
    let rel_owned = parsed.rel_path.clone();
    let mut dirty_after = parsed.dirty;
    let mut edit_rev_after = parsed.edit_revision;

    ScrollArea::vertical()
        .id_salt(("merge_file_body", &rel_owned))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for (seg_idx, seg) in parsed.segments.iter_mut().enumerate() {
                match seg {
                    MergeSegment::Context { start_line, lines } => {
                        render_context_segment(
                            ui,
                            &rel_owned,
                            seg_idx,
                            *start_line,
                            lines,
                            expanded_contexts,
                            pal,
                            word_wrap,
                        );
                    }
                    MergeSegment::Conflict(block) => {
                        let block_changed = render_conflict_card(
                            ui,
                            &rel_owned,
                            block,
                            total_conflicts,
                            active_conflict_idx,
                            pending_scroll_conflict,
                            pal,
                            word_wrap,
                            git_action_busy,
                        );
                        if block_changed {
                            dirty_after = true;
                            edit_rev_after = edit_rev_after.wrapping_add(1);
                        }
                    }
                }
                ui.add_space(6.0);
            }
        });

    parsed.dirty = dirty_after;
    parsed.edit_revision = edit_rev_after;
}

fn render_special_conflict_card(
    ui: &mut egui::Ui,
    parsed: &ParsedConflictFile,
    pal: &ThemePalette,
    git_action_busy: bool,
    editor_label: Option<&str>,
    action: &mut Option<MergeViewAction>,
) {
    ui.add_space(8.0);
    egui::Frame::NONE
        .fill(pal.warn_box_bg)
        .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_max_width(720.0);
            let title = if parsed.is_binary {
                t("Conflicto en archivo binario", "Binary file conflict")
            } else if parsed.is_delete_modify() {
                t(
                    "Conflicto de eliminación / modificación",
                    "Delete / modify conflict",
                )
            } else {
                t(
                    "Sin marcadores de conflicto en el archivo",
                    "No conflict markers found in file",
                )
            };
            ui.strong(RichText::new(title).size(15.0).color(pal.warn_box_fg));
            ui.add_space(6.0);

            let desc = if parsed.is_binary {
                t(
                    "Este archivo es binario y no puede fusionarse línea por línea. Elige qué versión conservar.",
                    "This file is binary and cannot be merged line by line. Choose which version to keep.",
                )
            } else if parsed.is_delete_modify() {
                t(
                    "El archivo fue eliminado en una rama y modificado o agregado en la otra. Elige conservar nuestra versión, la entrante o eliminarlo.",
                    "The file was deleted on one branch and modified or added on the other. Choose to keep ours, keep theirs, or delete it.",
                )
            } else {
                t(
                    "No se detectaron marcadores <<<<<<< / ======= / >>>>>>> en el disco (posiblemente ya fue editado manualmente). Puedes revisarlo o marcarlo como resuelto con git add.",
                    "No <<<<<<< / ======= / >>>>>>> markers were found on disk (it may have been resolved manually). You can review it or mark it resolved with git add.",
                )
            };
            ui.label(RichText::new(desc).color(pal.diff_ctx_fg));
            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                if parsed.is_delete_modify() || parsed.is_binary {
                    if ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(t(
                                "Conservar nuestra versión (ours)",
                                "Keep our version (ours)",
                            )),
                        )
                        .clicked()
                    {
                        *action = Some(MergeViewAction::ResolveDeleteModify {
                            rel_path: parsed.rel_path.clone(),
                            resolution: DeleteModifyResolution::KeepOurs,
                        });
                    }
                    if ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(t(
                                "Conservar versión entrante (theirs)",
                                "Keep incoming version (theirs)",
                            )),
                        )
                        .clicked()
                    {
                        *action = Some(MergeViewAction::ResolveDeleteModify {
                            rel_path: parsed.rel_path.clone(),
                            resolution: DeleteModifyResolution::KeepTheirs,
                        });
                    }
                    if parsed.is_delete_modify()
                        && ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(
                                    RichText::new(t(
                                        "Eliminar archivo (git rm)",
                                        "Delete file (git rm)",
                                    ))
                                    .color(pal.error_fg),
                                ),
                            )
                            .clicked()
                    {
                        *action = Some(MergeViewAction::ResolveDeleteModify {
                            rel_path: parsed.rel_path.clone(),
                            resolution: DeleteModifyResolution::DeleteFile,
                        });
                    }
                } else {
                    if ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(
                                RichText::new(format!(
                                    "{} {}",
                                    icons::CHECK,
                                    t(
                                        "Marcar como resuelto (git add)",
                                        "Mark as resolved (git add)"
                                    )
                                ))
                                .color(pal.commit_btn_fg),
                            )
                            .fill(pal.commit_btn_enabled),
                        )
                        .clicked()
                    {
                        *action = Some(MergeViewAction::MarkResolvedWithoutWrite(
                            parsed.rel_path.clone(),
                        ));
                    }
                    if let Some(ed) = editor_label
                        && ui
                            .button(format!("{} {ed}", icons::LINK_EXTERNAL))
                            .clicked()
                    {
                        *action = Some(MergeViewAction::OpenInEditor(parsed.rel_path.clone()));
                    }
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_context_segment(
    ui: &mut egui::Ui,
    rel_path: &str,
    seg_idx: usize,
    start_line: usize,
    lines: &[String],
    expanded_contexts: &mut HashSet<(String, usize)>,
    pal: &ThemePalette,
    word_wrap: bool,
) {
    if lines.is_empty() {
        return;
    }
    let key = (rel_path.to_string(), seg_idx);
    let expanded = lines.len() <= 14 || expanded_contexts.contains(&key);

    egui::Frame::NONE
        .fill(pal.diff_card_bg)
        .stroke(Stroke::new(1.0_f32, pal.divider))
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if expanded {
                render_numbered_lines(
                    ui,
                    ("ctx_full", rel_path, seg_idx),
                    start_line,
                    lines,
                    pal.diff_ctx_fg,
                    pal.line_num_fg,
                    word_wrap,
                );
            } else {
                let top_count = 5usize;
                let bot_count = 5usize;
                let hidden = lines.len() - top_count - bot_count;
                render_numbered_lines(
                    ui,
                    ("ctx_top", rel_path, seg_idx),
                    start_line,
                    &lines[..top_count],
                    pal.diff_ctx_fg,
                    pal.line_num_fg,
                    word_wrap,
                );
                let expand_lbl = if i18n::is_es() {
                    format!("⋯ Mostrar {hidden} líneas ocultas ⋯")
                } else {
                    format!("⋯ Show {hidden} hidden lines ⋯")
                };
                if ui
                    .small_button(RichText::new(expand_lbl).color(pal.accent_blue))
                    .clicked()
                {
                    expanded_contexts.insert(key);
                }
                let bot_start = start_line + lines.len() - bot_count;
                render_numbered_lines(
                    ui,
                    ("ctx_bot", rel_path, seg_idx),
                    bot_start,
                    &lines[lines.len() - bot_count..],
                    pal.diff_ctx_fg,
                    pal.line_num_fg,
                    word_wrap,
                );
            }
        });
}

fn render_numbered_lines(
    ui: &mut egui::Ui,
    scroll_salt: (&str, &str, usize),
    start_line: usize,
    lines: &[String],
    fg: Color32,
    line_num_fg: Color32,
    word_wrap: bool,
) {
    let render_rows = |ui: &mut egui::Ui| {
        for (offset, text) in lines.iter().enumerate() {
            let line_no = start_line + offset;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(format!("{line_no:>4}"))
                        .font(FontId::monospace(11.5))
                        .color(line_num_fg),
                );
                let rt = RichText::new(text)
                    .font(FontId::monospace(typography::CODE))
                    .color(fg);
                if word_wrap {
                    ui.add(egui::Label::new(rt).wrap());
                } else {
                    ui.label(rt);
                }
            });
        }
    };

    if word_wrap {
        render_rows(ui);
    } else {
        ScrollArea::horizontal()
            .id_salt(scroll_salt)
            .show(ui, |ui| {
                render_rows(ui);
            });
    }
}

#[allow(clippy::too_many_arguments)]
fn render_conflict_card(
    ui: &mut egui::Ui,
    rel_path: &str,
    block: &mut ConflictBlock,
    total_conflicts: usize,
    active_conflict_idx: &mut usize,
    pending_scroll_conflict: &mut Option<usize>,
    pal: &ThemePalette,
    word_wrap: bool,
    git_action_busy: bool,
) -> bool {
    let mut changed = false;

    // Header hover memory (for hovering directly over `<<<<<<< HEAD` or `>>>>>>> branch` sub-headers)
    let hdr_hover_id = egui::Id::new(("conflict_hdr_hover", rel_path, block.id));
    let stored_hdr_hover = ui
        .ctx()
        .data(|d| d.get_temp::<HoverPreview>(hdr_hover_id))
        .unwrap_or(HoverPreview::None);

    let card_border = if block.choice.is_some() {
        pal.conflict_resolved_border
    } else {
        pal.warn_box_border
    };

    let card_resp = egui::Frame::NONE
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.0_f32, card_border))
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            // 1. Action bar rendered FIRST so `.hovered()` is immediate (zero frame lag)
            let mut button_hover = HoverPreview::None;
            ui.horizontal_wrapped(|ui| {
                let badge = format!("#{} / {total_conflicts}", block.id + 1);
                ui.label(
                    RichText::new(badge)
                        .small()
                        .strong()
                        .color(pal.accent_blue),
                );
                if let Some(choice) = &block.choice {
                    ui::badge(ui, choice_badge_text(choice), pal.conflict_resolved_bg, pal.conflict_resolved_fg);
                } else {
                    ui::badge(ui, t("Pendiente", "Pending"), pal.warn_box_bg, pal.warn_box_fg);
                }
                ui.label(
                    RichText::new(format!("L{}", block.start_line))
                        .small()
                        .monospace()
                        .color(pal.line_num_fg),
                );

                ui.separator();

                let cur_short = truncate_label(&block.current_label, 18);
                let inc_short = truncate_label(&block.incoming_label, 18);

                let cur_selected = matches!(block.choice, Some(ConflictChoice::Current));
                let cur_btn = ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(if i18n::is_es() {
                            format!("Actual ({cur_short})")
                        } else {
                            format!("Current ({cur_short})")
                        })
                        .small()
                        .selected(cur_selected),
                    )
                    .on_hover_text(t(
                        "Conservar solo el bloque local (Actual) — pasa el mouse para previsualizar",
                        "Keep only the local block (Current) — hover to preview",
                    ));
                if cur_btn.hovered() {
                    button_hover = HoverPreview::Current;
                }
                if cur_btn.clicked() {
                    block.choice = Some(ConflictChoice::Current);
                    block.editing_manual = false;
                    *active_conflict_idx = block.id;
                    changed = true;
                }

                let inc_selected = matches!(block.choice, Some(ConflictChoice::Incoming));
                let inc_btn = ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(if i18n::is_es() {
                            format!("Entrante ({inc_short})")
                        } else {
                            format!("Incoming ({inc_short})")
                        })
                        .small()
                        .selected(inc_selected),
                    )
                    .on_hover_text(t(
                        "Conservar solo el bloque entrante (rama / servidor) — pasa el mouse para previsualizar",
                        "Keep only the incoming block (branch / server) — hover to preview",
                    ));
                if inc_btn.hovered() {
                    button_hover = HoverPreview::Incoming;
                }
                if inc_btn.clicked() {
                    block.choice = Some(ConflictChoice::Incoming);
                    block.editing_manual = false;
                    *active_conflict_idx = block.id;
                    changed = true;
                }

                let both_ci_selected =
                    matches!(block.choice, Some(ConflictChoice::BothCurrentFirst));
                let both_ci_btn = ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(t("Ambos (actual primero)", "Both (current first)"))
                            .small()
                            .selected(both_ci_selected),
                    )
                    .on_hover_text(t(
                        "Conservar ambos: Actual primero y Entrante después — pasa el mouse para resaltar ambos",
                        "Keep both: Current first then Incoming — hover to highlight both",
                    ));
                if both_ci_btn.hovered() {
                    button_hover = HoverPreview::BothCurrentFirst;
                }
                if both_ci_btn.clicked() {
                    block.choice = Some(ConflictChoice::BothCurrentFirst);
                    block.editing_manual = false;
                    *active_conflict_idx = block.id;
                    changed = true;
                }

                let both_ic_selected =
                    matches!(block.choice, Some(ConflictChoice::BothIncomingFirst));
                let both_ic_btn = ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(t("Ambos (entrante primero)", "Both (incoming first)"))
                            .small()
                            .selected(both_ic_selected),
                    )
                    .on_hover_text(t(
                        "Conservar ambos: Entrante primero y Actual después — pasa el mouse para resaltar ambos",
                        "Keep both: Incoming first then Current — hover to highlight both",
                    ));
                if both_ic_btn.hovered() {
                    button_hover = HoverPreview::BothIncomingFirst;
                }
                if both_ic_btn.clicked() {
                    block.choice = Some(ConflictChoice::BothIncomingFirst);
                    block.editing_manual = false;
                    *active_conflict_idx = block.id;
                    changed = true;
                }

                let manual_selected =
                    block.editing_manual || matches!(block.choice, Some(ConflictChoice::Manual(_)));
                let edit_btn = ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(format!("{} {}", icons::EDIT, t("Editar", "Edit")))
                            .small()
                            .selected(manual_selected),
                    )
                    .on_hover_text(t(
                        "Editar este bloque manualmente",
                        "Edit this conflict block manually",
                    ));
                if edit_btn.hovered() && button_hover == HoverPreview::None {
                    button_hover = HoverPreview::Manual;
                }
                if edit_btn.clicked() {
                    if !block.editing_manual {
                        block.manual_draft = block.initial_manual_text();
                    }
                    block.editing_manual = !block.editing_manual;
                    *active_conflict_idx = block.id;
                }

                if block.choice.is_some()
                    && ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(t("Deshacer", "Undo")).small(),
                        )
                        .on_hover_text(t(
                            "Volver a dejar este conflicto pendiente",
                            "Reset this conflict back to pending",
                        ))
                        .clicked()
                {
                    block.choice = None;
                    block.editing_manual = false;
                    *active_conflict_idx = block.id;
                    changed = true;
                }

                if let Some(prev_lines) = block.preview_lines(button_hover) {
                    let count = prev_lines.len();
                    let hint = if i18n::is_es() {
                        format!("Vista previa: {count} línea(s)")
                    } else {
                        format!("Preview: {count} line(s)")
                    };
                    ui.label(RichText::new(hint).small().color(pal.accent_blue));
                }
            });

            ui.add_space(6.0);

            // Effective hover preview prioritizes action buttons, falling back to direct header hover
            let is_comparing_view =
                !block.editing_manual && (block.choice.is_none() || button_hover != HoverPreview::None);
            let effective_hover = if button_hover != HoverPreview::None {
                button_hover
            } else if is_comparing_view {
                stored_hdr_hover
            } else {
                HoverPreview::None
            };

            let mut next_hdr_hover = HoverPreview::None;

            if block.editing_manual {
                // Case A: Manual editor with reference blocks above
                ui.collapsing(
                    t(
                        "Referencia (Actual / Entrante)",
                        "Reference (Current / Incoming)",
                    ),
                    |ui| {
                        let (cur_vis, inc_vis) = compute_side_visuals(HoverPreview::None, pal);
                        render_side_block(
                            ui,
                            ("manual_ref_cur", rel_path, block.id),
                            &format!("{} · {}", t("Actual", "Current"), block.current_label),
                            &block.current_lines,
                            cur_vis,
                            word_wrap,
                            pal.line_num_fg,
                        );
                        ui.add_space(4.0);
                        render_side_block(
                            ui,
                            ("manual_ref_inc", rel_path, block.id),
                            &format!("{} · {}", t("Entrante", "Incoming"), block.incoming_label),
                            &block.incoming_lines,
                            inc_vis,
                            word_wrap,
                            pal.line_num_fg,
                        );
                    },
                );
                ui.add_space(4.0);
                let row_count = block.manual_draft.lines().count().clamp(4, 16);
                ui.add_enabled(
                    !git_action_busy,
                    egui::TextEdit::multiline(&mut block.manual_draft)
                        .font(FontId::monospace(typography::CODE))
                        .desired_rows(row_count)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !git_action_busy,
                            egui::Button::new(
                                RichText::new(format!(
                                    "{} {}",
                                    icons::CHECK,
                                    t("Aplicar edición", "Apply edit")
                                ))
                                .color(pal.commit_btn_fg),
                            )
                            .fill(pal.commit_btn_enabled),
                        )
                        .clicked()
                    {
                        block.choice = Some(ConflictChoice::Manual(block.manual_draft.clone()));
                        block.editing_manual = false;
                        changed = true;
                    }
                    if ui
                        .add_enabled(!git_action_busy, egui::Button::new(t("Cancelar", "Cancel")))
                        .clicked()
                    {
                        block.editing_manual = false;
                    }
                });
            } else if let (Some(resolved), true) =
                (block.resolved_lines(), button_hover == HoverPreview::None)
            {
                // Case B: Resolved view (shown cleanly when not hovering another option to preview switching)
                let cur_lines_empty = resolved.is_empty();
                egui::Frame::NONE
                    .fill(pal.conflict_resolved_bg)
                    .stroke(Stroke::new(1.0_f32, pal.conflict_resolved_border))
                    .corner_radius(tokens::CARD_RADIUS)
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if cur_lines_empty {
                            ui.label(
                                RichText::new(t(
                                    "(bloque vacío — líneas eliminadas)",
                                    "(empty block — lines removed)",
                                ))
                                .small()
                                .italics()
                                .color(pal.conflict_resolved_fg),
                            );
                        } else {
                            render_plain_code_lines(
                                ui,
                                ("resolved_code", rel_path, block.id),
                                &resolved,
                                pal.conflict_resolved_fg,
                                word_wrap,
                            );
                        }
                    });
            } else {
                // Case C: Comparison view with base coloring + interactive hover highlight
                let (cur_vis, inc_vis) = compute_side_visuals(effective_hover, pal);

                let cur_hdr_hovered = render_side_block(
                    ui,
                    ("cmp_cur", rel_path, block.id),
                    &format!("{} · {}", t("Actual", "Current"), block.current_label),
                    &block.current_lines,
                    cur_vis,
                    word_wrap,
                    pal.line_num_fg,
                );
                if cur_hdr_hovered {
                    next_hdr_hover = HoverPreview::Current;
                }

                if let Some(base_lines) = &block.base_lines {
                    ui.add_space(4.0);
                    let base_hdr = match &block.base_label {
                        Some(lbl) if !lbl.is_empty() => format!("Base · {lbl}"),
                        _ => t("Base común", "Common base").to_string(),
                    };
                    let base_vis = SideVisuals {
                        bg: pal.conflict_base_bg,
                        fg: pal.conflict_base_fg,
                        border: pal.divider,
                        border_width: 1.0_f32,
                        tag: None,
                    };
                    render_side_block(
                        ui,
                        ("cmp_base", rel_path, block.id),
                        &base_hdr,
                        base_lines,
                        base_vis,
                        word_wrap,
                        pal.line_num_fg,
                    );
                }

                ui.add_space(4.0);

                let inc_hdr_hovered = render_side_block(
                    ui,
                    ("cmp_inc", rel_path, block.id),
                    &format!("{} · {}", t("Entrante", "Incoming"), block.incoming_label),
                    &block.incoming_lines,
                    inc_vis,
                    word_wrap,
                    pal.line_num_fg,
                );
                if inc_hdr_hovered {
                    next_hdr_hover = HoverPreview::Incoming;
                }
            }

            if next_hdr_hover != stored_hdr_hover {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(hdr_hover_id, next_hdr_hover));
                ui.ctx().request_repaint();
            }
        })
        .response;

    if *pending_scroll_conflict == Some(block.id) {
        card_resp.scroll_to_me(Some(egui::Align::Center));
        *pending_scroll_conflict = None;
    }

    changed
}

fn render_side_block(
    ui: &mut egui::Ui,
    scroll_salt: (&str, &str, usize),
    header_text: &str,
    lines: &[String],
    vis: SideVisuals,
    word_wrap: bool,
    _muted_fg: Color32,
) -> bool {
    let mut header_hovered = false;
    let frame_resp = egui::Frame::NONE
        .fill(vis.bg)
        .stroke(Stroke::new(vis.border_width, vis.border))
        .corner_radius(tokens::CARD_RADIUS)
        .inner_margin(egui::Margin {
            left: 11,
            right: 8,
            top: 5,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let hdr_resp = ui
                .horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(header_text)
                            .small()
                            .monospace()
                            .strong()
                            .color(vis.fg),
                    );
                    if let Some((tag_text, tag_color)) = vis.tag {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(tag_text).small().strong().color(tag_color));
                        });
                    }
                })
                .response
                .interact(egui::Sense::hover());
            header_hovered = hdr_resp.hovered();

            ui.add_space(2.0);
            if lines.is_empty() {
                ui.label(
                    RichText::new(t("(sin líneas)", "(empty)"))
                        .small()
                        .italics()
                        .color(vis.fg),
                );
            } else {
                render_plain_code_lines(ui, scroll_salt, lines, vis.fg, word_wrap);
            }
        });

    // Draw crisp 3px colored left accent bar
    let r = frame_resp.response.rect;
    let bar = egui::Rect::from_min_max(r.min, egui::pos2((r.min.x + 3.0).min(r.max.x), r.max.y));
    ui.painter().rect_filled(bar, 2.0, vis.border);

    header_hovered
}

fn render_plain_code_lines(
    ui: &mut egui::Ui,
    scroll_salt: (&str, &str, usize),
    lines: &[String],
    fg: Color32,
    word_wrap: bool,
) {
    let font = FontId::monospace(typography::CODE);
    if word_wrap {
        if lines.len() > 80 {
            ui.spacing_mut().item_spacing.y = 0.0;
            for line in lines {
                ui.add(
                    egui::Label::new(RichText::new(line.as_str()).font(font.clone()).color(fg))
                        .wrap(),
                );
            }
        } else {
            let joined = lines.join("\n");
            let rt = RichText::new(joined).font(font).color(fg);
            ui.add(egui::Label::new(rt).wrap());
        }
    } else if lines.len() > 80 {
        let row_h = 18.0_f32;
        ScrollArea::horizontal().id_salt(scroll_salt).show_rows(
            ui,
            row_h,
            lines.len(),
            |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for line in &lines[range] {
                    ui.label(RichText::new(line.as_str()).font(font.clone()).color(fg));
                }
            },
        );
    } else {
        let joined = lines.join("\n");
        let rt = RichText::new(joined).font(font).color(fg);
        ScrollArea::horizontal()
            .id_salt(scroll_salt)
            .show(ui, |ui| {
                ui.label(rt);
            });
    }
}
