use std::collections::HashSet;
use std::path::Path;

use eframe::egui::{self, RichText};

use crate::app::GitDiffApp;
use crate::cache::CacheInsertOutcome;
use crate::features::branches::{CancelMergeAnalysis, MergeBranchConfirmState};
use crate::features::changes::diff_view::{self, DiffCardAction, DiffRenderOptions};
use crate::git::merge::MergeComparisonFile;
use crate::i18n::t;
use crate::icons;
use crate::persistence::DiffViewMode;
use crate::theme::ThemePalette;
use crate::ui::{self, tokens};

fn matches_filter(file: &MergeComparisonFile, query: &str, status: &str) -> bool {
    let text = query.trim().to_lowercase();
    (status.is_empty()
        || if status == "B" {
            file.is_binary
        } else {
            file.status == status
        })
        && (text.is_empty()
            || file.path.to_lowercase().contains(&text)
            || file
                .old_path
                .as_ref()
                .is_some_and(|old| old.to_lowercase().contains(&text)))
}

fn file_row(
    ui: &mut egui::Ui,
    file: &MergeComparisonFile,
    selected: bool,
    inline: bool,
    expanded: bool,
    pal: &ThemePalette,
) -> (egui::Response, Option<DiffCardAction>) {
    let name = Path::new(&file.path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&file.path);
    let parent = Path::new(&file.path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("");
    let display = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{name}  ·  {parent}")
    };
    let mark = if file.is_binary {
        format!("{} B", file.status)
    } else {
        file.status.clone()
    };
    let color = match file.status.as_str() {
        "A" => pal.success_fg,
        "D" => pal.error_fg,
        "R" | "C" => pal.warn_box_fg,
        _ => pal.accent_blue,
    };
    let mut action = None;
    let result = ui.horizontal(|ui| {
        if inline {
            ui.label(
                RichText::new(if selected && expanded {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                })
                .small(),
            );
        }
        ui.label(RichText::new(mark).strong().color(color));
        let reserve = if file.is_binary { 0.0 } else { 76.0 };
        let width = (ui.available_width() - reserve).max(24.0);
        let response = ui.add_sized(
            [width, tokens::BUTTON_HEIGHT],
            egui::Button::new(RichText::new(display).small())
                .selected(selected)
                .truncate(),
        );
        let location = file.old_path.as_ref().map_or_else(
            || file.path.clone(),
            |old| format!("{old} -> {}", file.path),
        );
        let status = match file.status.as_str() {
            "A" => t("Agregado", "Added"),
            "D" => t("Eliminado", "Deleted"),
            "R" => t("Renombrado", "Renamed"),
            "C" => t("Copiado", "Copied"),
            "T" => t("Tipo cambiado", "Type changed"),
            _ => t("Modificado", "Modified"),
        };
        let tooltip = if file.is_binary {
            format!("{status} · {}\n{location}", t("Binario", "Binary"))
        } else {
            format!("{status}\n{location}")
        };
        let response = response.on_hover_text(tooltip);
        response.context_menu(|ui| {
            if ui.button(t("Copiar ruta", "Copy path")).clicked() {
                action = Some(DiffCardAction::CopyPath(file.path.clone()));
                ui.close_menu();
            }
            if ui.button(t("Abrir carpeta", "Open folder")).clicked() {
                action = Some(DiffCardAction::OpenExplorer(file.path.clone()));
                ui.close_menu();
            }
        });
        if !file.is_binary {
            ui.colored_label(pal.success_fg, format!("+{}", file.additions));
            ui.colored_label(pal.error_fg, format!("−{}", file.deletions));
        }
        response
    });
    (result.inner, action)
}

fn cache_key(state: &MergeBranchConfirmState, path: &str) -> Option<(i64, String, String, String)> {
    let analysis = state.analysis.as_ref()?.as_ref().ok()?;
    Some((
        state.project_id?,
        analysis.target_oid.clone(),
        analysis.source_oid.clone(),
        path.to_owned(),
    ))
}

fn poll_comparison_files(state: &mut MergeBranchConfirmState) {
    let Some(rx) = &state.comparison_rx else {
        return;
    };
    let result = match rx.try_recv() {
        Ok(result) => result.map(std::sync::Arc::new),
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(t(
            "No se pudo cargar la comparación.",
            "Could not load the comparison.",
        )
        .to_owned()),
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
    };
    state.comparison = Some(result);
    state.comparison_rx = None;
    state.comparison_cancel = None;
}

impl GitDiffApp {
    pub(crate) fn render_merge_comparison(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
    ) {
        let repo = self
            .selected_project()
            .map(|project| project.record.path.clone());
        let gate = self.task_coord.read_gate();
        let Some(state) = self.branches.confirm_merge_branch.as_mut() else {
            return;
        };
        poll_comparison_files(state);
        if state.comparison_rx.is_some() || state.comparison_file_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(rx) = &state.comparison_file_rx {
            match rx.try_recv() {
                Ok((path, result)) => {
                    state.comparison_file_rx = None;
                    state.comparison_file_cancel = None;
                    state.comparison_loading = None;
                    if state.comparison_selected.as_deref() == Some(path.as_str()) {
                        match result {
                            Ok(diff) => {
                                if let Some(key) = cache_key(state, &path) {
                                    let size = diff.estimated_heap_bytes()
                                        + diff.old_path.as_ref().map_or(0, String::capacity)
                                        + key.1.len()
                                        + key.2.len()
                                        + key.3.len();
                                    if matches!(
                                        state.comparison_cache.insert_tracked(key, diff, size),
                                        CacheInsertOutcome::RejectedOversize
                                    ) {
                                        state.comparison_error = Some((
                                            path,
                                            t(
                                                "El diff supera el límite de memoria.",
                                                "The diff exceeds the memory limit.",
                                            )
                                            .to_owned(),
                                        ));
                                    }
                                }
                            }
                            Err(error) => state.comparison_error = Some((path, error)),
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.comparison_file_rx = None;
                    state.comparison_file_cancel = None;
                    if let Some(path) = state.comparison_loading.take() {
                        state.comparison_error = Some((
                            path,
                            t("No se pudo cargar el diff.", "Could not load the diff.").to_owned(),
                        ));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(ui::Button::icon(
                    icons::CHEVRON_LEFT,
                    t(
                        "Volver a la vista previa del merge",
                        "Back to merge preview",
                    ),
                ))
                .clicked()
            {
                back = true;
            }
            if ui
                .link(t(
                    "Volver a la vista previa del merge",
                    "Back to merge preview",
                ))
                .clicked()
            {
                back = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = if state.comparison_inspector_collapsed {
                    t("Mostrar panel de merge", "Show merge panel")
                } else {
                    t("Contraer panel de merge", "Collapse merge panel")
                };
                if ui.small_button(text).clicked() {
                    state.comparison_inspector_collapsed = !state.comparison_inspector_collapsed;
                    ctx.request_repaint();
                }
            });
        });
        if back {
            state.comparison_open = false;
            ctx.request_repaint();
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(ui::typography::section(t(
                "Comparación de cambios",
                "Changes comparison",
            )));
            if let Some(Ok(analysis)) = &state.analysis
                && let Some(stats) = &analysis.comparison
            {
                ui.label(format!("{} {}", stats.files, t("archivos", "files")));
                ui.colored_label(pal.success_fg, format!("+{}", stats.additions));
                ui.colored_label(pal.error_fg, format!("−{}", stats.deletions));
            }
        });
        ui.label(
            RichText::new(format!(
                "{}  {}",
                icons::INFO,
                t(
                    "Cambios entrantes · Comparación con la base común",
                    "Incoming changes · Compared with merge base"
                )
            ))
            .small()
            .color(pal.text_muted),
        )
        .on_hover_text(t(
            "Esta comparación puede diferir del resultado final del merge.",
            "This comparison may differ from the final merge result.",
        ));
        ui.horizontal_wrapped(|ui| {
            let mut inline = state.comparison_inline;
            if ui::segmented(
                ui,
                &mut inline,
                [
                    (false, t("Dividido", "Split")),
                    (true, t("En línea", "Inline")),
                ],
            ) {
                state.comparison_inline = inline;
                self.settings.merge_comparison_inline = inline;
                let _ = self
                    .db
                    .set_setting("merge_comparison_inline", &inline.to_string());
            }
            let mut unified = self
                .settings
                .diff_view_mode
                .resolve_unified(ui.available_width());
            if ui::segmented(
                ui,
                &mut unified,
                [
                    (true, t("Unificado", "Unified")),
                    (false, t("Lado a lado", "Side by side")),
                ],
            ) {
                self.settings.diff_view_mode = if unified {
                    DiffViewMode::Unified
                } else {
                    DiffViewMode::SideBySide
                };
                self.settings_ui.draft_diff_view_mode = self.settings.diff_view_mode;
                let _ = self
                    .db
                    .set_setting("diff_view_mode", self.settings.diff_view_mode.as_str());
            }
        });
        ui.separator();
        let Some(comparison) = &state.comparison else {
            ui.spinner();
            ui.label(t("Cargando archivos...", "Loading files..."));
            return;
        };
        let files = match comparison {
            Ok(files) => std::sync::Arc::clone(files),
            Err(error) => {
                ui.colored_label(pal.error_fg, error);
                return;
            }
        };
        ui.horizontal_wrapped(|ui| {
            let status_width = (ui.available_width() * 0.25).clamp(70.0, 110.0);
            let search_width =
                (ui.available_width() - status_width - ui.spacing().item_spacing.x).max(60.0);
            ui.add_sized(
                [search_width, tokens::INPUT_HEIGHT],
                ui::search_input(
                    &mut state.comparison_filter,
                    t("Filtrar archivos...", "Filter files..."),
                )
                .desired_width((search_width - tokens::SM * 2.0).max(0.0)),
            );
            egui::ComboBox::from_id_salt("merge_comparison_status")
                .width((status_width - tokens::SM * 2.0).max(40.0))
                .selected_text(if state.comparison_status_filter.is_empty() {
                    t("Todos", "All")
                } else {
                    &state.comparison_status_filter
                })
                .show_ui(ui, |ui| {
                    for (value, label) in [
                        ("", t("Todos", "All")),
                        ("M", t("Modificados", "Modified")),
                        ("A", t("Agregados", "Added")),
                        ("D", t("Eliminados", "Deleted")),
                        ("R", t("Renombrados", "Renamed")),
                        ("C", t("Copiados", "Copied")),
                        ("T", t("Tipo cambiado", "Type changed")),
                        ("B", t("Binarios", "Binary")),
                    ] {
                        ui.selectable_value(
                            &mut state.comparison_status_filter,
                            value.to_owned(),
                            label,
                        );
                    }
                });
        });
        let filtered: Vec<usize> = files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                matches_filter(f, &state.comparison_filter, &state.comparison_status_filter)
                    .then_some(i)
            })
            .collect();
        if state
            .comparison_selected
            .as_ref()
            .is_none_or(|path| !filtered.iter().any(|&i| files[i].path == *path))
        {
            state.comparison_selected = filtered.first().map(|&i| files[i].path.clone());
        }
        let current = state
            .comparison_selected
            .as_ref()
            .and_then(|path| filtered.iter().position(|&i| files[i].path == *path));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    current.is_some_and(|i| i > 0),
                    ui::Button::icon(icons::CHEVRON_LEFT, t("Archivo anterior", "Previous file")),
                )
                .clicked()
                && let Some(i) = current
            {
                state.comparison_selected = Some(files[filtered[i - 1]].path.clone());
                state.comparison_scroll_to_selected = true;
                state.comparison_inline_expanded = true;
            }
            ui.label(format!(
                "{} / {}",
                current.map_or(0, |i| i + 1),
                filtered.len()
            ));
            if ui
                .add_enabled(
                    current.is_some_and(|i| i + 1 < filtered.len()),
                    ui::Button::icon(icons::CHEVRON_RIGHT, t("Archivo siguiente", "Next file")),
                )
                .clicked()
                && let Some(i) = current
            {
                state.comparison_selected = Some(files[filtered[i + 1]].path.clone());
                state.comparison_scroll_to_selected = true;
                state.comparison_inline_expanded = true;
            }
        });
        let current = state
            .comparison_selected
            .as_ref()
            .and_then(|path| filtered.iter().position(|&i| files[i].path == *path));
        if state.comparison_loading.as_ref().is_some_and(|loading| {
            Some(loading) != state.comparison_selected.as_ref()
                || (state.comparison_inline && !state.comparison_inline_expanded)
        }) {
            state.comparison_file_cancel = None;
            state.comparison_file_rx = None;
            state.comparison_loading = None;
        }
        let selected_file = state
            .comparison_selected
            .as_ref()
            .and_then(|path| files.iter().find(|file| &file.path == path))
            .cloned();
        if let Some(file) = &selected_file
            && (!state.comparison_inline || state.comparison_inline_expanded)
            && let Some(key) = cache_key(state, &file.path)
            && state.comparison_cache.peek(&key).is_none()
            && state.comparison_file_rx.is_none()
            && !state
                .comparison_error
                .as_ref()
                .is_some_and(|(path, _)| path == &file.path)
            && let Some(repo) = repo
        {
            let (tx, rx) = std::sync::mpsc::channel();
            let cancel = crate::git::executor::CancelToken::new();
            state.comparison_file_cancel = Some(CancelMergeAnalysis(cancel.clone()));
            state.comparison_file_rx = Some(rx);
            state.comparison_loading = Some(file.path.clone());
            let selected = file.clone();
            let target = key.1.clone();
            let source = key.2.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _permit = gate.acquire();
                let result = crate::git::get_merge_comparison_file(
                    &repo, &target, &source, &selected, &cancel,
                )
                .and_then(|raw| {
                    let mut statuses = std::collections::HashMap::new();
                    statuses.insert(selected.path.clone(), selected.status.clone());
                    let mut parsed = crate::features::changes::parser::parse_side_by_side_diff(
                        &raw, &statuses, false,
                    );
                    if parsed.len() != 1 {
                        return Err(t(
                            "No se pudo asociar el diff al archivo.",
                            "Could not associate the diff with the file.",
                        )
                        .to_owned());
                    }
                    let mut diff = parsed.remove(0);
                    diff.file_path = selected.path.clone();
                    diff.old_path = selected.old_path.clone();
                    diff.status = selected.status.clone();
                    Ok(diff)
                });
                if !cancel.is_cancelled() {
                    let _ = tx.send((selected.path, result));
                    ctx.request_repaint();
                }
            });
        }
        let selected_key = state
            .comparison_selected
            .as_ref()
            .and_then(|path| cache_key(state, path));
        let mut card_action = None;
        let mut next_selection = None;
        let mut list_has_focus = false;
        let scroll_to_selected = std::mem::take(&mut state.comparison_scroll_to_selected);
        let focus_selected = std::mem::take(&mut state.comparison_focus_selected);
        let mut list = |ui: &mut egui::Ui, inline: bool, state: &mut MergeBranchConfirmState| {
            let mut render_row = |ui: &mut egui::Ui, i: usize| {
                let file = &files[filtered[i]];
                let (response, action) = file_row(
                    ui,
                    file,
                    state.comparison_selected.as_deref() == Some(&file.path),
                    inline,
                    state.comparison_inline_expanded,
                    pal,
                );
                if state.comparison_selected.as_deref() == Some(&file.path) {
                    if scroll_to_selected && inline {
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                    if focus_selected {
                        response.request_focus();
                    }
                }
                list_has_focus |= response.has_focus();
                if response.clicked() {
                    if inline && state.comparison_selected.as_deref() == Some(&file.path) {
                        state.comparison_inline_expanded = !state.comparison_inline_expanded;
                        ctx.request_repaint();
                    } else {
                        next_selection = Some(file.path.clone());
                    }
                    response.request_focus();
                }
                if action.is_some() {
                    card_action = action;
                }
                if inline
                    && state.comparison_inline_expanded
                    && state.comparison_selected.as_deref() == Some(&file.path)
                {
                    render_detail(ui, state, selected_key.as_ref(), file, pal, &self.settings);
                }
            };
            if inline {
                egui::ScrollArea::vertical()
                    .id_salt("merge_comparison_inline")
                    .show(ui, |ui| {
                        for i in 0..filtered.len() {
                            render_row(ui, i);
                        }
                    });
            } else {
                let mut area = egui::ScrollArea::vertical()
                    .id_salt("merge_comparison_file_list")
                    .auto_shrink([false, false]);
                if scroll_to_selected && let Some(index) = current {
                    area = area.vertical_scroll_offset(
                        index as f32 * (tokens::BUTTON_HEIGHT + ui.spacing().item_spacing.y),
                    );
                }
                area.show_rows(ui, tokens::BUTTON_HEIGHT, filtered.len(), |ui, range| {
                    for i in range {
                        render_row(ui, i);
                    }
                });
            }
        };
        if filtered.is_empty() {
            ui.label(if files.is_empty() {
                t("No hay cambios para comparar.", "No changes to compare.")
            } else {
                t("No hay archivos que coincidan.", "No matching files.")
            });
        } else if state.comparison_inline {
            list(ui, true, state);
        } else if ui.available_width() < 520.0 {
            let height = (ui.available_height() * 0.32)
                .clamp(tokens::BUTTON_HEIGHT * 2.0, tokens::BUTTON_HEIGHT * 6.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| list(ui, false, state),
            );
            ui.separator();
            if let Some(file) = &selected_file {
                render_detail(ui, state, selected_key.as_ref(), file, pal, &self.settings);
            }
        } else {
            let height = ui.available_height();
            let list_width = (ui.available_width() * 0.34).clamp(180.0, 330.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(list_width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| list(ui, false, state),
                );
                ui.separator();
                ui.vertical(|ui| {
                    if let Some(file) = &selected_file {
                        render_detail(ui, state, selected_key.as_ref(), file, pal, &self.settings);
                    }
                });
            });
        }
        if list_has_focus && let Some(i) = current {
            if ui.input(|input| input.key_pressed(egui::Key::ArrowDown)) && i + 1 < filtered.len() {
                next_selection = Some(files[filtered[i + 1]].path.clone());
                state.comparison_scroll_to_selected = true;
                state.comparison_focus_selected = true;
            }
            if ui.input(|input| input.key_pressed(egui::Key::ArrowUp)) && i > 0 {
                next_selection = Some(files[filtered[i - 1]].path.clone());
                state.comparison_scroll_to_selected = true;
                state.comparison_focus_selected = true;
            }
        }
        if let Some(path) = next_selection {
            state.comparison_selected = Some(path);
            state.comparison_inline_expanded = true;
            ctx.request_repaint();
        }
        if let Some(action) = card_action {
            self.handle_card_action(ctx, action);
        }
    }
}

fn render_detail(
    ui: &mut egui::Ui,
    state: &mut MergeBranchConfirmState,
    key: Option<&(i64, String, String, String)>,
    file: &MergeComparisonFile,
    pal: &ThemePalette,
    settings: &crate::persistence::AppSettings,
) {
    ui.add(egui::Label::new(RichText::new(&file.path).strong()).truncate())
        .on_hover_text(&file.path);
    if let Some(old) = &file.old_path {
        ui.label(
            RichText::new(format!("{old} {} {}", icons::CHEVRON_RIGHT, file.path))
                .small()
                .color(pal.text_muted),
        );
    }
    if let Some((path, error)) = &state.comparison_error
        && path == &file.path
    {
        ui.colored_label(pal.error_fg, error);
        if ui.button(t("Reintentar", "Retry")).clicked() {
            state.comparison_error = None;
            ui.ctx().request_repaint();
        }
        return;
    }
    let Some(diff) = key.and_then(|key| state.comparison_cache.get(key)) else {
        ui.spinner();
        ui.label(t("Cargando diff...", "Loading diff..."));
        return;
    };
    if diff.unified_len() == 0 {
        ui.label(t(
            "Sin cambios de texto para mostrar.",
            "No text changes to display.",
        ));
        return;
    }
    let selected = HashSet::new();
    let opts = DiffRenderOptions {
        word_wrap: settings.word_wrap,
        unified_mode: settings
            .diff_view_mode
            .resolve_unified(ui.available_width()),
        default_collapsed: false,
        compact_buttons: true,
        inline_header_actions: false,
        git_action_busy: true,
        show_stage_actions: false,
        selected_stage_files: &selected,
        allow_discard: false,
        editor_label: None,
        search_query: "",
        search_case_sensitive: false,
        search_whole_word: false,
        search_match_counts: None,
        scroll_to_card: None,
        scroll_salt_prefix: "merge_comparison_detail",
        left_title: t("Base común", "Merge base"),
        right_title: t("Origen", "Source"),
        copied_path: "",
        empty_hint: "",
    };
    egui::Frame::NONE.fill(pal.diff_card_bg).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt(("merge_comparison_diff", &file.path))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                diff_view::render_readonly_diff_body(
                    ui,
                    diff,
                    &mut state.comparison_expanded,
                    pal,
                    &opts,
                );
            });
    });
}

#[cfg(test)]
mod tests {
    use super::{file_row, matches_filter, poll_comparison_files};
    use crate::features::branches::MergeBranchConfirmState;
    use crate::git::merge::MergeComparisonFile;
    use crate::persistence::ThemeMode;
    use crate::theme;
    use eframe::egui;

    #[test]
    fn comparison_starts_with_merge_inspector_collapsed() {
        let state = MergeBranchConfirmState::new("refs/heads/feature".to_owned());
        assert!(state.comparison_inspector_collapsed);
    }

    #[test]
    fn file_list_finishes_loading_while_inspector_is_collapsed() {
        let mut state = MergeBranchConfirmState::new("refs/heads/feature".to_owned());
        let (tx, rx) = std::sync::mpsc::channel();
        state.comparison_open = true;
        state.comparison_rx = Some(rx);
        poll_comparison_files(&mut state);
        assert!(state.comparison.is_none());
        assert!(state.comparison_rx.is_some());
        tx.send(Ok(vec![MergeComparisonFile {
            path: "src/example.rs".into(),
            old_path: None,
            status: "M".into(),
            additions: 1,
            deletions: 0,
            is_binary: false,
        }]))
        .unwrap();
        poll_comparison_files(&mut state);
        assert!(state.comparison_inspector_collapsed);
        assert_eq!(
            state.comparison.as_ref().unwrap().as_ref().unwrap()[0].path,
            "src/example.rs"
        );
        assert!(state.comparison_rx.is_none());
    }

    #[test]
    fn disconnected_file_list_worker_reports_error_without_opening_inspector() {
        let mut state = MergeBranchConfirmState::new("refs/heads/feature".to_owned());
        let (tx, rx) = std::sync::mpsc::channel();
        state.comparison_rx = Some(rx);
        drop(tx);
        poll_comparison_files(&mut state);
        assert!(matches!(state.comparison, Some(Err(_))));
        assert!(state.comparison_rx.is_none());
        assert!(state.comparison_inspector_collapsed);
    }

    #[test]
    fn filters_paths_old_names_statuses_and_binary_without_git() {
        let file = MergeComparisonFile {
            path: "new/Report.TS".into(),
            old_path: Some("old/Report.TS".into()),
            status: "R".into(),
            additions: 1,
            deletions: 2,
            is_binary: false,
        };
        assert!(matches_filter(&file, ".ts", "R"));
        assert!(matches_filter(&file, "OLD/", ""));
        assert!(!matches_filter(&file, "", "B"));
        assert!(!matches_filter(&file, "", "M"));
    }

    #[test]
    fn compact_file_rows_fit_available_width_in_light_and_dark_themes() {
        let file = MergeComparisonFile {
            path: "deep/path/with/a/very-long-filename.component.ts".into(),
            old_path: None,
            status: "M".into(),
            additions: 12,
            deletions: 3,
            is_binary: false,
        };
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 160.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (response, _) =
                        file_row(ui, &file, true, false, false, &theme::palette(mode));
                    assert!(response.rect.right() <= ui.max_rect().right());
                    assert!(response.rect.height() <= crate::ui::tokens::BUTTON_HEIGHT + 1.0);
                });
            });
        }
    }
}
