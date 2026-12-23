use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, ScrollArea, Stroke};

use crate::app::{GitDiffApp, MainWorkspaceView};
use crate::features::changes::diff_view::{self, DiffCardAction};
use crate::features::search::engine::{self, DiffLineFilter, MatchOrigin, SearchScope};
use crate::i18n::{self, t};
use crate::icons;
use crate::platform::{self, file_manager_label};
use crate::syntax;
use crate::theme;
use crate::ui;

struct SearchListActions<'a> {
    toggle_group: &'a mut Option<(bool, String)>,
    select_match_idx: &'a mut Option<usize>,
    jump_to_diff: &'a mut Option<(bool, String)>,
    copy_location: &'a mut Option<String>,
    open_editor_path: &'a mut Option<String>,
}

fn split_display_path(path: &str) -> (&str, &str) {
    match path.rsplit_once(['/', '\\']) {
        Some((dir, file)) if !file.is_empty() => (file, dir),
        _ => (path, ""),
    }
}

struct PreviewHeaderOutput {
    path_rect: egui::Rect,
    line_badge_rect: egui::Rect,
    open_editor: bool,
    open_explorer: bool,
    copy_loc: bool,
    go_to_diff: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_preview_header_bar(
    ui: &mut egui::Ui,
    pal: &theme::ThemePalette,
    file_path: &str,
    target_line_num: Option<usize>,
    total_lines_opt: Option<usize>,
    in_diff: bool,
    copied_path: &str,
    editor_name: Option<&str>,
) -> PreviewHeaderOutput {
    let mut out = PreviewHeaderOutput {
        path_rect: egui::Rect::NOTHING,
        line_badge_rect: egui::Rect::NOTHING,
        open_editor: false,
        open_explorer: false,
        copy_loc: false,
        go_to_diff: false,
    };
    let header_bg = if ui.visuals().dark_mode {
        pal.card_header_bg
    } else {
        pal.card_bg
    };
    let frame_resp = egui::Frame::NONE
        .fill(header_bg)
        .corner_radius(egui::CornerRadius {
            nw: ui::tokens::CONTROL_RADIUS,
            ne: ui::tokens::CONTROL_RADIUS,
            sw: 0,
            se: 0,
        })
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let loc_str = match target_line_num {
                    Some(n) => format!("{file_path}:{n}"),
                    None => file_path.to_string(),
                };

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if let Some(ed_name) = editor_name {
                        let ed_hover = if i18n::is_es() {
                            format!("Abrir {file_path} en {ed_name}")
                        } else {
                            format!("Open {file_path} in {ed_name}")
                        };
                        if ui
                            .add(ui::Button::icon(icons::LINK_EXTERNAL, ed_hover).compact())
                            .clicked()
                        {
                            out.open_editor = true;
                        }
                    }
                    if ui
                        .add(
                            ui::Button::icon(
                                icons::FOLDER,
                                format!("{} ({file_path})", file_manager_label()),
                            )
                            .compact(),
                        )
                        .clicked()
                    {
                        out.open_explorer = true;
                    }
                    let copy_lbl = if copied_path == loc_str {
                        icons::CHECK
                    } else {
                        icons::COPY
                    };
                    let copy_hover = if i18n::is_es() {
                        format!("Copiar {loc_str}")
                    } else {
                        format!("Copy {loc_str}")
                    };
                    if ui
                        .add(ui::Button::icon(copy_lbl, copy_hover).compact())
                        .clicked()
                    {
                        out.copy_loc = true;
                    }
                    if in_diff
                        && ui
                            .add(
                                ui::Button::new(
                                    format!("{} {}", icons::DIFF, t("Ir al diff", "Go to diff")),
                                    ui::Variant::Secondary,
                                )
                                .compact(),
                            )
                            .on_hover_text(t(
                                "Volver a Cambios y saltar a la tarjeta del diff",
                                "Return to Changes and jump to the diff card",
                            ))
                            .clicked()
                    {
                        out.go_to_diff = true;
                    }
                    if let Some(total) = total_lines_opt {
                        let lines_lbl = if i18n::is_es() {
                            format!("{total} líneas")
                        } else {
                            format!("{total} lines")
                        };
                        ui.label(
                            RichText::new(lines_lbl)
                                .small()
                                .monospace()
                                .color(pal.text_muted),
                        );
                    }
                    if let Some(n) = target_line_num {
                        out.line_badge_rect = ui::badge(
                            ui,
                            RichText::new(format!("L{n}")).monospace().strong(),
                            pal.diff_hunk_bg,
                            pal.diff_hunk_fg,
                        )
                        .rect;
                    }

                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let resp = ui
                            .add(
                                egui::Label::new(RichText::new(file_path).monospace().strong())
                                    .truncate(),
                            )
                            .on_hover_text(file_path);
                        out.path_rect = resp.rect;
                    });
                });
            });
        });

    let r = frame_resp.response.rect;
    ui.painter().line_segment(
        [
            egui::pos2(r.left(), r.bottom()),
            egui::pos2(r.right(), r.bottom()),
        ],
        Stroke::new(1.0_f32, pal.divider),
    );
    out
}

impl GitDiffApp {
    fn render_search_results_list(
        &mut self,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
        editor_info: &Option<(String, String, String)>,
        actions: SearchListActions<'_>,
    ) {
        let SearchListActions {
            toggle_group,
            select_match_idx,
            jump_to_diff,
            copy_location,
            open_editor_path,
        } = actions;
        enum SearchDisplayRow {
            GroupHeader(usize),
            MatchRow {
                group_idx: usize,
                match_idx: usize,
                flat_idx: usize,
            },
        }

        let mut display_rows = Vec::new();
        let mut flat_idx = 0usize;
        let mut active_display_row = None;
        for (g_idx, group) in self.search.results.groups.iter().enumerate() {
            display_rows.push(SearchDisplayRow::GroupHeader(g_idx));
            let key = (group.is_staged, group.file_path.clone());
            let is_collapsed = self.search.collapsed_groups.contains(&key);
            if is_collapsed {
                flat_idx += group.matches.len();
            } else {
                for m_idx in 0..group.matches.len() {
                    if Some(flat_idx) == self.search.active_match_idx {
                        active_display_row = Some(display_rows.len());
                    }
                    display_rows.push(SearchDisplayRow::MatchRow {
                        group_idx: g_idx,
                        match_idx: m_idx,
                        flat_idx,
                    });
                    flat_idx += 1;
                }
            }
        }

        egui::Frame::NONE
            .fill(pal.file_preview_bg)
            .stroke(Stroke::new(1.0_f32, pal.card_border))
            .corner_radius(egui::CornerRadius::same(ui::tokens::CONTROL_RADIUS))
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());

                if display_rows.is_empty() && !self.search.is_searching {
                    ui.centered_and_justified(|ui| {
                        let msg = if self.search.query.trim().is_empty() {
                            t(
                                "Escribe texto arriba para buscar en los cambios o en todo el proyecto.",
                                "Type text above to search in changes or across the whole project.",
                            )
                        } else {
                            t("Sin coincidencias para mostrar.", "No matches to display.")
                        };
                        ui.label(RichText::new(msg).color(pal.text_muted));
                    });
                    return;
                }

                let active_query = self.search.results.query.as_str();
                let hl_opts = diff_view::SearchHighlight {
                    query: active_query,
                    case_sensitive: self.search.results.options.case_sensitive,
                    whole_word: self.search.results.options.whole_word,
                };
                let mono_font = egui::FontId::monospace(11.5);
                let row_h = 24.0_f32;
                let row_step = row_h;
                let header_bg = if ui.visuals().dark_mode {
                    pal.card_header_bg
                } else {
                    pal.card_bg
                };

                ui.scope(|ui| {
                    if self.search.is_searching {
                        ui.multiply_opacity(0.55);
                    }
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ScrollArea::vertical()
                        .id_salt("text_search_results_scroll")
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, display_rows.len(), |ui, row_range| {
                            if self.search.pending_scroll_panel {
                                self.search.pending_scroll_panel = false;
                                if let Some(target_row) = active_display_row {
                                    let target_rect = egui::Rect::from_min_size(
                                        egui::pos2(
                                            ui.min_rect().left(),
                                            ui.min_rect().top() + target_row as f32 * row_step,
                                        ),
                                        egui::vec2(ui.available_width().max(100.0), row_h),
                                    );
                                    ui.scroll_to_rect(target_rect, None);
                                }
                            }

                            for row_idx in row_range {
                                match display_rows[row_idx] {
                                    SearchDisplayRow::GroupHeader(g_idx) => {
                                        let group = &self.search.results.groups[g_idx];
                                        let key = (group.is_staged, group.file_path.clone());
                                        let is_collapsed =
                                            self.search.collapsed_groups.contains(&key);
                                        let arrow = if is_collapsed {
                                            icons::CHEVRON_RIGHT
                                        } else {
                                            icons::CHEVRON_DOWN
                                        };
                                        let (file_name, parent_dir) =
                                            split_display_path(&group.file_path);

                                        let frame_resp = egui::Frame::NONE
                                            .fill(header_bg)
                                            .inner_margin(egui::Margin::symmetric(8, 0))
                                            .show(ui, |ui| {
                                                ui.set_height(row_h);
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.spacing_mut().item_spacing.x = 4.0;
                                                            ui::count_badge(
                                                                ui,
                                                                group.matches.len(),
                                                                false,
                                                                pal,
                                                            );
                                                            if group.in_diff {
                                                                let lbl = if group.is_staged {
                                                                    t("Staged", "Staged")
                                                                } else {
                                                                    t("En diff", "In diff")
                                                                };
                                                                ui::badge(
                                                                    ui,
                                                                    lbl,
                                                                    pal.diff_hunk_bg,
                                                                    pal.diff_hunk_fg,
                                                                );
                                                            }

                                                            ui.with_layout(
                                                                egui::Layout::left_to_right(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.spacing_mut()
                                                                        .item_spacing
                                                                        .x = 5.0;
                                                                    if ui
                                                                        .add(
                                                                            ui::Button::icon(
                                                                                arrow,
                                                                                t(
                                                                                    "Expandir o colapsar archivo",
                                                                                    "Expand or collapse file",
                                                                                ),
                                                                            )
                                                                            .compact(),
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        *toggle_group =
                                                                            Some(key.clone());
                                                                    }
                                                                    if ui
                                                                        .add(
                                                                            egui::Label::new(
                                                                                RichText::new(
                                                                                    file_name,
                                                                                )
                                                                                .monospace()
                                                                                .strong(),
                                                                            )
                                                                            .truncate()
                                                                            .sense(
                                                                                egui::Sense::click(
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .on_hover_text(
                                                                            &group.file_path,
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        *toggle_group = Some(key);
                                                                    }
                                                                    if !parent_dir.is_empty() {
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                RichText::new(
                                                                                    parent_dir,
                                                                                )
                                                                                .small()
                                                                                .color(
                                                                                    pal.text_muted,
                                                                                ),
                                                                            )
                                                                            .truncate(),
                                                                        )
                                                                        .on_hover_text(
                                                                            &group.file_path,
                                                                        );
                                                                    }
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                            });
                                        let r = frame_resp.response.rect;
                                        ui.painter().line_segment(
                                            [
                                                egui::pos2(r.left(), r.bottom()),
                                                egui::pos2(r.right(), r.bottom()),
                                            ],
                                            Stroke::new(1.0_f32, pal.divider),
                                        );
                                    }
                                    SearchDisplayRow::MatchRow {
                                        group_idx,
                                        match_idx,
                                        flat_idx,
                                    } => {
                                        let m = &self.search.results.groups[group_idx].matches
                                            [match_idx];
                                        let is_active =
                                            Some(flat_idx) == self.search.active_match_idx;
                                        let row_w = ui.available_width().max(100.0);
                                        let probe_rect = egui::Rect::from_min_size(
                                            ui.cursor().min,
                                            egui::vec2(row_w, row_h),
                                        );
                                        let row_hovered = ui.rect_contains_pointer(probe_rect);
                                        let row_bg = if is_active {
                                            pal.card_selected_bg
                                        } else if row_hovered {
                                            ui.visuals().widgets.hovered.weak_bg_fill
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        let show_row_actions = is_active || row_hovered;

                                        let frame_resp = egui::Frame::NONE
                                            .fill(row_bg)
                                            .inner_margin(egui::Margin::symmetric(8, 0))
                                            .show(ui, |ui| {
                                                ui.set_height(row_h);
                                                ui.horizontal(|ui| {
                                                    ui.add_space(10.0);
                                                    let line_lbl = match m.line_number {
                                                        Some(n) => format!("L{n:<4}"),
                                                        None => "L-   ".to_string(),
                                                    };
                                                    let line_color = if is_active {
                                                        pal.accent_blue
                                                    } else {
                                                        pal.line_num_fg
                                                    };
                                                    let mut line_rt = RichText::new(line_lbl)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(line_color);
                                                    if is_active {
                                                        line_rt = line_rt.strong();
                                                    }
                                                    ui.label(line_rt);

                                                    match m.origin {
                                                        MatchOrigin::DiffAdd => {
                                                            ui.label(
                                                                RichText::new("+")
                                                                    .monospace()
                                                                    .strong()
                                                                    .color(pal.status_added),
                                                            );
                                                        }
                                                        MatchOrigin::DiffDel => {
                                                            ui.label(
                                                                RichText::new("-")
                                                                    .monospace()
                                                                    .strong()
                                                                    .color(pal.status_deleted),
                                                            );
                                                        }
                                                        MatchOrigin::DiffCtx => {
                                                            ui.label(
                                                                RichText::new("·")
                                                                    .monospace()
                                                                    .color(pal.text_muted),
                                                            );
                                                        }
                                                        MatchOrigin::RepoFile => {}
                                                    }

                                                    let snippet = engine::build_centered_snippet(
                                                        &m.line_text,
                                                        hl_opts.query,
                                                        hl_opts.case_sensitive,
                                                        hl_opts.whole_word,
                                                        140,
                                                    );
                                                    let mut job = egui::text::LayoutJob::default();
                                                    diff_view::append_with_search_highlights(
                                                        &mut job,
                                                        &snippet,
                                                        &mono_font,
                                                        pal.diff_ctx_fg,
                                                        Color32::TRANSPARENT,
                                                        hl_opts,
                                                        pal,
                                                    );

                                                    let loc_str = match m.line_number {
                                                        Some(n) => {
                                                            format!("{}:{n}", m.file_path)
                                                        }
                                                        None => m.file_path.clone(),
                                                    };

                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if show_row_actions {
                                                                if !self.search.show_preview
                                                                    && let Some((ed_name, _, _)) =
                                                                        editor_info
                                                                {
                                                                    let ed_hover = if i18n::is_es()
                                                                    {
                                                                        format!(
                                                                            "Abrir {} en {ed_name}",
                                                                            m.file_path
                                                                        )
                                                                    } else {
                                                                        format!(
                                                                            "Open {} in {ed_name}",
                                                                            m.file_path
                                                                        )
                                                                    };
                                                                    if ui
                                                                        .add(
                                                                            ui::Button::icon(
                                                                                icons::LINK_EXTERNAL,
                                                                                ed_hover,
                                                                            )
                                                                            .compact(),
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        *open_editor_path = Some(
                                                                            m.file_path.clone(),
                                                                        );
                                                                    }
                                                                }
                                                                let copy_lbl =
                                                                    if self.copied_path == loc_str {
                                                                        icons::CHECK
                                                                    } else {
                                                                        icons::COPY
                                                                    };
                                                                let copy_hover = if i18n::is_es() {
                                                                    format!("Copiar {loc_str}")
                                                                } else {
                                                                    format!("Copy {loc_str}")
                                                                };
                                                                if ui
                                                                    .add(
                                                                        ui::Button::icon(
                                                                            copy_lbl, copy_hover,
                                                                        )
                                                                        .compact(),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    *copy_location = Some(loc_str);
                                                                }
                                                            }

                                                            ui.with_layout(
                                                                egui::Layout::left_to_right(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    let snippet_resp = ui.add(
                                                                        egui::Label::new(job)
                                                                            .truncate()
                                                                            .sense(
                                                                                egui::Sense::click(
                                                                                ),
                                                                            ),
                                                                    );
                                                                    if snippet_resp.double_clicked()
                                                                        && m.in_diff
                                                                    {
                                                                        *jump_to_diff = Some((
                                                                            m.is_staged,
                                                                            m.file_path.clone(),
                                                                        ));
                                                                    } else if snippet_resp.clicked()
                                                                    {
                                                                        *select_match_idx =
                                                                            Some(flat_idx);
                                                                    }
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                            });
                                        if is_active {
                                            let r = frame_resp.response.rect;
                                            ui.painter().rect_filled(
                                                egui::Rect::from_min_size(
                                                    r.min,
                                                    egui::vec2(2.0, r.height()),
                                                ),
                                                0.0,
                                                pal.accent_blue,
                                            );
                                        }
                                        let row_resp =
                                            frame_resp.response.interact(egui::Sense::click());
                                        if row_resp.double_clicked() && m.in_diff {
                                            *jump_to_diff =
                                                Some((m.is_staged, m.file_path.clone()));
                                        } else if row_resp.clicked() {
                                            *select_match_idx = Some(flat_idx);
                                        }
                                    }
                                }
                            }
                        });
                });
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_search_preview_pane(
        &mut self,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
        active_match_meta: Option<(String, Option<usize>, bool, bool)>,
        editor_info: &Option<(String, String, String)>,
        jump_to_diff: &mut Option<(bool, String)>,
        copy_location: &mut Option<String>,
        open_explorer_path: &mut Option<String>,
        open_editor_path: &mut Option<String>,
    ) {
        let preview_bg = pal.file_preview_bg;

        egui::Frame::NONE
            .fill(preview_bg)
            .stroke(Stroke::new(1.0_f32, pal.card_border))
            .corner_radius(egui::CornerRadius::same(ui::tokens::CONTROL_RADIUS))
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                let Some((file_path, target_line_num, in_diff, is_staged)) = active_match_meta
                else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(t(
                                "Selecciona una coincidencia para previsualizar el archivo.",
                                "Select a match to preview the file.",
                            ))
                            .color(pal.text_muted),
                        );
                    });
                    return;
                };

                let preview_arc = self.workspace.selected_project_id.and_then(|pid| {
                    let key = (pid, self.changes.diff_generation, file_path.clone());
                    self.search.preview_cache.peek(&key).cloned().or_else(|| {
                        self.search
                            .active_preview_fallback
                            .as_ref()
                            .filter(|(k, _)| k == &key)
                            .map(|(_, d)| d.clone())
                    })
                });
                let total_lines_opt = preview_arc.as_ref().and_then(|c| match &c.content {
                    engine::FilePreviewContent::Lines { lines, .. } => Some(lines.len()),
                    _ => None,
                });

                let loc_str = match target_line_num {
                    Some(n) => format!("{file_path}:{n}"),
                    None => file_path.clone(),
                };
                let hdr = render_preview_header_bar(
                    ui,
                    pal,
                    &file_path,
                    target_line_num,
                    total_lines_opt,
                    in_diff,
                    &self.copied_path,
                    editor_info.as_ref().map(|(n, _, _)| n.as_str()),
                );
                if hdr.open_editor {
                    *open_editor_path = Some(file_path.clone());
                }
                if hdr.open_explorer {
                    *open_explorer_path = Some(file_path.clone());
                }
                if hdr.copy_loc {
                    *copy_location = Some(loc_str);
                }
                if hdr.go_to_diff {
                    *jump_to_diff = Some((is_staged, file_path.clone()));
                }

                let Some(preview) = preview_arc.as_deref() else {
                    return;
                };

                match &preview.content {
                    engine::FilePreviewContent::Lines {
                        lines,
                        truncated_bytes,
                    } => {
                        if *truncated_bytes {
                            egui::Frame::NONE
                                .fill(pal.warn_box_bg)
                                .inner_margin(egui::Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(t(
                                            "Vista previa limitada a los primeros 2 MB del archivo.",
                                            "Preview limited to the first 2 MB of the file.",
                                        ))
                                        .small()
                                        .color(pal.warn_box_fg),
                                    );
                                });
                        }

                        if lines.is_empty() {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    RichText::new(t("Archivo vacío.", "Empty file."))
                                        .color(pal.text_muted),
                                );
                            });
                            return;
                        }

                        let active_query = self.search.results.query.as_str();
                        let hl_opts = diff_view::SearchHighlight {
                            query: active_query,
                            case_sensitive: self.search.results.options.case_sensitive,
                            whole_word: self.search.results.options.whole_word,
                        };
                        let mono_font = egui::FontId::monospace(12.0);
                        let line_h = 18.0_f32;
                        let digits = lines.len().max(1).to_string().len().max(3);
                        let preview_lang = syntax::detect_language(&file_path);
                        let scroll_salt = file_path.clone();
                        let mut pending_scroll = self.search.pending_scroll_preview_line.take();
                        let is_dark = ui.visuals().dark_mode;

                        ScrollArea::both()
                            .id_salt(("search_file_preview_scroll", scroll_salt))
                            .auto_shrink([false, false])
                            .show_rows(ui, line_h, lines.len(), |ui, row_range| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                if let Some(target_line) = pending_scroll.take() {
                                    let target_idx = target_line
                                        .saturating_sub(1)
                                        .min(lines.len().saturating_sub(1));
                                    let target_rect = egui::Rect::from_min_size(
                                        egui::pos2(
                                            ui.min_rect().left(),
                                            ui.min_rect().top() + target_idx as f32 * line_h,
                                        ),
                                        egui::vec2(ui.available_width().max(120.0), line_h),
                                    );
                                    ui.scroll_to_rect(target_rect, None);
                                }

                                for idx in row_range {
                                    let line_num = idx + 1;
                                    let is_target = target_line_num == Some(line_num);
                                    let row_bg = if is_target {
                                        if is_dark {
                                            pal.card_selected_bg
                                        } else {
                                            pal.diff_hunk_bg
                                        }
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let line_text: std::borrow::Cow<'_, str> =
                                        if lines[idx].contains('\t') {
                                            std::borrow::Cow::Owned(
                                                lines[idx].replace('\t', "    "),
                                            )
                                        } else {
                                            std::borrow::Cow::Borrowed(&lines[idx])
                                        };

                                    egui::Frame::NONE
                                        .fill(row_bg)
                                        .inner_margin(egui::Margin::ZERO)
                                        .show(ui, |ui| {
                                            ui.set_height(line_h);
                                            ui.horizontal(|ui| {
                                                let (bar_rect, _) = ui.allocate_exact_size(
                                                    egui::vec2(3.0, line_h),
                                                    egui::Sense::hover(),
                                                );
                                                if is_target {
                                                    ui.painter().rect_filled(
                                                        bar_rect,
                                                        0.0,
                                                        pal.accent_blue,
                                                    );
                                                }
                                                let num_col = if is_target {
                                                    pal.accent_blue
                                                } else {
                                                    pal.line_num_fg
                                                };
                                                let mut num_rt =
                                                    RichText::new(format!("{line_num:>digits$}"))
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(num_col);
                                                if is_target {
                                                    num_rt = num_rt.strong();
                                                }
                                                ui.label(num_rt);

                                                let mut job = egui::text::LayoutJob::default();
                                                syntax::append_syntax_highlighted_line(
                                                    &mut job,
                                                    &line_text,
                                                    preview_lang,
                                                    &mono_font,
                                                    hl_opts,
                                                    pal,
                                                );
                                                ui.add(egui::Label::new(job).extend());
                                            });
                                        });
                                }
                            });
                    }
                    engine::FilePreviewContent::Binary { byte_len } => {
                        ui.centered_and_justified(|ui| {
                            let msg = if i18n::is_es() {
                                format!(
                                    "Archivo binario ({byte_len} bytes) — no se puede previsualizar como texto."
                                )
                            } else {
                                format!(
                                    "Binary file ({byte_len} bytes) — cannot preview as text."
                                )
                            };
                            ui.label(RichText::new(msg).color(pal.text_muted));
                        });
                    }
                    engine::FilePreviewContent::Missing => {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new(t(
                                    "El archivo ya no existe en el disco (posiblemente eliminado).",
                                    "The file no longer exists on disk (possibly deleted).",
                                ))
                                .color(pal.text_muted),
                            );
                        });
                    }
                    engine::FilePreviewContent::Error(err) => {
                        ui.centered_and_justified(|ui| {
                            ui.colored_label(
                                pal.error_fg,
                                format!(
                                    "{}: {err}",
                                    t("Error al leer archivo", "Error reading file")
                                ),
                            );
                        });
                    }
                }
            });
    }

    pub(crate) fn render_text_search_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let pal = theme::palette(self.settings.theme);

        let mut back_to_changes = false;
        let mut scope_changed = false;
        let mut query_changed = false;
        let mut enter_pressed = false;
        let mut shift_enter = false;
        let mut options_changed = false;
        let mut exclude_toggled = false;
        let mut exclude_changed = false;
        let mut exclude_lost_focus = false;
        let mut clear_exclude_clicked = false;
        let mut nav_delta: isize = 0;
        let mut clear_clicked = false;
        let mut expand_all_groups = false;
        let mut collapse_all_groups = false;
        let mut toggle_group: Option<(bool, String)> = None;
        let mut select_match_idx: Option<usize> = None;
        let mut jump_to_diff: Option<(bool, String)> = None;
        let mut copy_location: Option<String> = None;
        let mut open_explorer_path: Option<String> = None;
        let mut open_editor_path: Option<String> = None;

        let editor_info = self.settings.resolved_editor();

        // Row 1: Top bar — navigation, scope, diff filters, status, and account control
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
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
                back_to_changes = true;
            }

            ui.separator();

            scope_changed |= ui::segmented(
                ui,
                &mut self.search.options.scope,
                [
                    (SearchScope::DiffOnly, t("En cambios", "In changes")),
                    (
                        SearchScope::WholeRepo,
                        t("Todo el proyecto", "Whole project"),
                    ),
                ],
            );
            if self.search.options.scope == SearchScope::DiffOnly {
                ui.separator();
                let prev_line_filter = self.search.options.diff_line_filter;
                ui.selectable_value(
                    &mut self.search.options.diff_line_filter,
                    DiffLineFilter::All,
                    t("Todas", "All"),
                )
                .on_hover_text(t(
                    "Buscar en todas las líneas del diff",
                    "Search in all diff lines",
                ));
                ui.selectable_value(
                    &mut self.search.options.diff_line_filter,
                    DiffLineFilter::AddedOnly,
                    "+",
                )
                .on_hover_text(t("Solo líneas agregadas (+)", "Added lines only (+)"));
                ui.selectable_value(
                    &mut self.search.options.diff_line_filter,
                    DiffLineFilter::DeletedOnly,
                    "-",
                )
                .on_hover_text(t("Solo líneas eliminadas (-)", "Deleted lines only (-)"));
                if self.search.options.diff_line_filter != prev_line_filter {
                    options_changed = true;
                }

                if ui
                    .checkbox(
                        &mut self.search.filter_diff_cards,
                        t("Filtrar tarjetas", "Filter cards"),
                    )
                    .on_hover_text(t(
                        "Ocultar en Cambios los archivos sin coincidencias en el diff",
                        "Hide files without diff matches in Changes",
                    ))
                    .changed()
                {
                    self.ensure_diff_match_counts(Some(ctx));
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                self.render_github_account(ctx, ui, true);

                if !self.search.results.groups.is_empty() {
                    if ui
                        .add(
                            ui::Button::new(t("Colapsar", "Collapse"), ui::Variant::Secondary)
                                .compact(),
                        )
                        .clicked()
                    {
                        collapse_all_groups = true;
                    }
                    if ui
                        .add(
                            ui::Button::new(t("Expandir", "Expand"), ui::Variant::Secondary)
                                .compact(),
                        )
                        .clicked()
                    {
                        expand_all_groups = true;
                    }
                }

                if self.search.is_searching {
                    ui.label(
                        RichText::new(t("Buscando...", "Searching..."))
                            .small()
                            .color(pal.text_muted),
                    );
                    ui.spinner();
                } else if let Some(err) = &self.search.results.error {
                    ui.colored_label(pal.error_fg, format!("Error: {err}"));
                } else if !self.search.query.trim().is_empty() {
                    if self.search.results.total_matches == 0 {
                        let zero_lbl = if i18n::is_es() {
                            format!(
                                "{} 0 coincidencias · {} ms",
                                icons::CHECK,
                                self.search.results.elapsed_ms
                            )
                        } else {
                            format!(
                                "{} 0 matches · {} ms",
                                icons::CHECK,
                                self.search.results.elapsed_ms
                            )
                        };
                        ui.label(
                            RichText::new(zero_lbl)
                                .small()
                                .strong()
                                .color(pal.success_fg),
                        );
                    } else {
                        if let Some(notice) = &self.search.results.incomplete_notice {
                            ui::badge(ui, notice.as_str(), pal.warn_box_bg, pal.warn_box_fg);
                        }
                        if self.search.results.truncated {
                            let trunc_lbl = if i18n::is_es() {
                                format!("Límite {} alcanzado", engine::MAX_SEARCH_RESULTS)
                            } else {
                                format!("Limit {} reached", engine::MAX_SEARCH_RESULTS)
                            };
                            ui::badge(ui, trunc_lbl, pal.warn_box_bg, pal.warn_box_fg);
                        }
                        let summary_lbl = if i18n::is_es() {
                            format!(
                                "{} coincidencia(s) en {} archivo(s) · {} ms",
                                self.search.results.total_matches,
                                self.search.results.total_files,
                                self.search.results.elapsed_ms
                            )
                        } else {
                            format!(
                                "{} matches in {} files · {} ms",
                                self.search.results.total_matches,
                                self.search.results.total_files,
                                self.search.results.elapsed_ms
                            )
                        };
                        ui.label(RichText::new(summary_lbl).small().color(pal.text_muted));
                    }
                }
            });
        });

        ui.add_space(4.0);

        // Row 2: Unified Search + Options + Exclusions + Preview toggle
        let avail_w = ui.available_width();
        let label_col_w = 72.0_f32;
        let input_w = (avail_w - 490.0_f32).clamp(140.0, 420.0);
        let input_h = ui::tokens::COMPACT_HEIGHT;
        let total = self.search.results.total_matches;
        let cur_num = self.search.active_match_idx.map_or(0, |i| i + 1);
        let has_patterns = !self.search.options.exclude_patterns.trim().is_empty();
        if self.search.cached_exclude_rule_count.0 != self.search.options.exclude_patterns {
            let count =
                engine::ExcludeMatcher::compile(&self.search.options.exclude_patterns).rule_count();
            self.search.cached_exclude_rule_count =
                (self.search.options.exclude_patterns.clone(), count);
        }
        let compiled_rules = self.search.cached_exclude_rule_count.1;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let search_resp = ui::search_input_with_icon(
                ui,
                egui::Id::new("text_search_panel_input"),
                &mut self.search.query,
                t(
                    "Buscar texto exacto (ej. OldClass)...",
                    "Search exact text (e.g. OldClass)...",
                ),
                input_w,
                input_h,
                None,
                &pal,
            );
            if self.search.pending_focus {
                search_resp.request_focus();
                self.search.pending_focus = false;
            }
            if search_resp.changed() {
                query_changed = true;
            }
            if search_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                enter_pressed = true;
                shift_enter = ui.input(|i| i.modifiers.shift);
                search_resp.request_focus();
            }

            if ui
                .add(
                    ui::Button::toggle(icons::CASE_SENSITIVE, self.search.options.case_sensitive)
                        .compact(),
                )
                .on_hover_text(t(
                    "Distinguir mayúsculas y minúsculas (Aa)",
                    "Match case (Aa)",
                ))
                .clicked()
            {
                self.search.options.case_sensitive = !self.search.options.case_sensitive;
                options_changed = true;
            }
            if ui
                .add(
                    ui::Button::toggle(icons::WHOLE_WORD, self.search.options.whole_word).compact(),
                )
                .on_hover_text(t("Coincidir palabra completa", "Match whole word"))
                .clicked()
            {
                self.search.options.whole_word = !self.search.options.whole_word;
                options_changed = true;
            }
            ui.label(
                RichText::new(format!("{cur_num} / {total}"))
                    .small()
                    .monospace()
                    .color(pal.text_muted),
            );
            if ui
                .add_enabled(
                    total > 0,
                    ui::Button::icon(
                        icons::ARROW_UP,
                        t(
                            "Coincidencia anterior (Shift+Enter)",
                            "Previous match (Shift+Enter)",
                        ),
                    )
                    .compact(),
                )
                .clicked()
            {
                nav_delta = -1;
            }
            if ui
                .add_enabled(
                    total > 0,
                    ui::Button::icon(
                        icons::ARROW_DOWN,
                        t("Siguiente coincidencia (Enter)", "Next match (Enter)"),
                    )
                    .compact(),
                )
                .clicked()
            {
                nav_delta = 1;
            }
            if !self.search.query.is_empty()
                && ui
                    .add(
                        ui::Button::icon(icons::CLOSE, t("Limpiar búsqueda", "Clear search"))
                            .compact(),
                    )
                    .clicked()
            {
                clear_clicked = true;
            }

            let exclude_title = if !self.search.options.exclude_enabled && has_patterns {
                t("Exclusiones · pausadas", "Exclusions · paused").to_owned()
            } else if compiled_rules > 0 && self.search.options.exclude_enabled {
                format!(
                    "{} · {compiled_rules}",
                    t("Exclusiones", "Exclusions")
                )
            } else {
                t("Exclusiones", "Exclusions").to_owned()
            };
            let exclusions_id = egui::Id::new("text_search_exclusions_popup");
            let exclusions_response =
                ui.add(ui::Button::new(exclude_title, ui::Variant::Secondary).compact());
            if exclusions_response.clicked() {
                ui.memory_mut(|m| m.toggle_popup(exclusions_id));
            }
            egui::popup_below_widget(
                ui,
                exclusions_id,
                &exclusions_response,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(label_col_w, input_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if ui
                                    .checkbox(
                                        &mut self.search.options.exclude_enabled,
                                        t("Excluir:", "Exclude:"),
                                    )
                                    .on_hover_text(t(
                                        "Activar o pausar temporalmente las exclusiones sin borrar tus patrones guardados",
                                        "Temporarily enable or pause exclusions without erasing your saved patterns",
                                    ))
                                    .changed()
                                {
                                    exclude_toggled = true;
                                }
                            },
                        );

                        let exclude_edit = ui
                            .add_enabled_ui(self.search.options.exclude_enabled, |ui| {
                                ui.add_sized(
                                    egui::vec2(280.0, input_h),
                                    egui::TextEdit::singleline(
                                        &mut self.search.options.exclude_patterns,
                                    )
                                    .id(egui::Id::new("text_search_exclude_input"))
                                    .hint_text(t(
                                        "Ej: spec, mock, json, *.lock, dist/ (separados por coma)",
                                        "e.g. spec, mock, json, *.lock, dist/ (comma-separated)",
                                    ))
                                    .desired_width(280.0),
                                )
                            })
                            .inner;
                        if exclude_edit.changed() {
                            exclude_changed = true;
                        }
                        if exclude_edit.lost_focus() {
                            exclude_lost_focus = true;
                        }
                        exclude_edit.on_hover_text(t(
                            "Aplica en 'En cambios' y 'Todo el proyecto'. Acepta palabras clave (spec, mock), extensiones (.json), globs (*.spec.*, **/dist/**) y carpetas (dist/). Se guarda automáticamente.",
                            "Applies to 'In changes' and 'Whole project'. Supports keywords (spec, mock), extensions (.json), globs (*.spec.*, **/dist/**) and folders (dist/). Saved automatically.",
                        ));

                        if has_patterns
                            && ui
                                .add(
                                    ui::Button::icon(
                                        icons::CLOSE,
                                        t("Limpiar exclusiones", "Clear exclusions"),
                                    )
                                    .compact(),
                                )
                                .clicked()
                        {
                            clear_exclude_clicked = true;
                        }
                        if self.search.options.exclude_enabled && compiled_rules > 0 {
                            ui::count_badge(ui, compiled_rules, true, &pal);
                        } else if !self.search.options.exclude_enabled && has_patterns {
                            ui.label(
                                RichText::new(t("Pausado", "Paused"))
                                    .small()
                                    .italics()
                                    .color(pal.text_muted),
                            );
                        }
                    });
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let preview_lbl = format!("{} {}", icons::DIFF, t("Vista previa", "Preview"));
                let preview_btn = if self.search.show_preview {
                    ui::Button::primary(preview_lbl, &pal).compact()
                } else {
                    ui::Button::new(preview_lbl, ui::Variant::Secondary).compact()
                };
                if ui
                    .add(preview_btn)
                    .on_hover_text(t(
                        "Mostrar u ocultar el visualizador dividido de archivos (se guarda en Configuración)",
                        "Show or hide the split file preview viewer (saved in Settings)",
                    ))
                    .clicked()
                {
                    self.search.show_preview = !self.search.show_preview;
                    self.settings.search_file_preview = self.search.show_preview;
                    let _ = self.db.set_setting(
                        "search_file_preview",
                        &self.search.show_preview.to_string(),
                    );
                }
            });
        });

        ui.add_space(4.0);

        // Populate preview cache asynchronously before split rendering
        if self.search.show_preview {
            self.ensure_search_preview_loaded(ctx, false);
        }
        let active_match_meta = self.active_search_match_info();

        // Resizable Split Body
        let avail = ui.available_rect_before_wrap();
        let body_size = egui::vec2(avail.width().max(0.0), avail.height().max(0.0));
        let (total_rect, _) = ui.allocate_exact_size(body_size, egui::Sense::hover());

        if self.search.show_preview && total_rect.width() >= 560.0 {
            let splitter_w = 6.0_f32;
            let usable_w = (total_rect.width() - splitter_w).max(200.0);
            let left_w =
                (usable_w * self.search.split_ratio).clamp(240.0, (usable_w - 260.0).max(240.0));

            let left_rect =
                egui::Rect::from_min_size(total_rect.min, egui::vec2(left_w, total_rect.height()));
            let splitter_rect = egui::Rect::from_min_size(
                egui::pos2(left_rect.max.x, total_rect.min.y),
                egui::vec2(splitter_w, total_rect.height()),
            );
            let right_rect = egui::Rect::from_min_size(
                egui::pos2(splitter_rect.max.x, total_rect.min.y),
                egui::vec2(
                    (total_rect.max.x - splitter_rect.max.x).max(60.0),
                    total_rect.height(),
                ),
            );

            // Left pane: results list
            let mut left_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            left_ui.set_clip_rect(left_rect);
            self.render_search_results_list(
                &mut left_ui,
                &pal,
                &editor_info,
                SearchListActions {
                    toggle_group: &mut toggle_group,
                    select_match_idx: &mut select_match_idx,
                    jump_to_diff: &mut jump_to_diff,
                    copy_location: &mut copy_location,
                    open_editor_path: &mut open_editor_path,
                },
            );

            // Draggable vertical splitter
            let split_resp = ui.interact(
                splitter_rect,
                egui::Id::new("text_search_split_divider"),
                egui::Sense::drag(),
            );
            if split_resp.hovered() || split_resp.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if split_resp.dragged() {
                let delta_x = split_resp.drag_delta().x;
                self.search.split_ratio = ((left_w + delta_x) / usable_w).clamp(0.24, 0.76);
            }
            let (line_stroke_w, line_col) = if split_resp.hovered() || split_resp.dragged() {
                (2.0_f32, pal.accent_blue)
            } else {
                (1.0_f32, pal.divider)
            };
            let cx = splitter_rect.center().x;
            ui.painter().line_segment(
                [
                    egui::pos2(cx, splitter_rect.top()),
                    egui::pos2(cx, splitter_rect.bottom()),
                ],
                Stroke::new(line_stroke_w, line_col),
            );

            // Right pane: read-only file preview
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            right_ui.set_clip_rect(right_rect);
            self.render_search_preview_pane(
                &mut right_ui,
                &pal,
                active_match_meta,
                &editor_info,
                &mut jump_to_diff,
                &mut copy_location,
                &mut open_explorer_path,
                &mut open_editor_path,
            );
        } else {
            let mut full_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(total_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            full_ui.set_clip_rect(total_rect);
            self.render_search_results_list(
                &mut full_ui,
                &pal,
                &editor_info,
                SearchListActions {
                    toggle_group: &mut toggle_group,
                    select_match_idx: &mut select_match_idx,
                    jump_to_diff: &mut jump_to_diff,
                    copy_location: &mut copy_location,
                    open_editor_path: &mut open_editor_path,
                },
            );
        }

        if back_to_changes {
            if self.search.pending_save_exclude_at.take().is_some() {
                let _ = self.db.save_search_exclude(
                    &self.settings.search_exclude_patterns,
                    self.settings.search_exclude_enabled,
                );
            }
            self.clear_text_search();
            self.active_view = MainWorkspaceView::Changes;
            return;
        }
        if let Some((is_staged, path)) = jump_to_diff {
            self.active_view = MainWorkspaceView::Changes;
            self.jump_to_diff_card(is_staged, &path);
            return;
        }
        if clear_clicked {
            self.clear_text_search();
            return;
        }
        if expand_all_groups {
            self.search.collapsed_groups.clear();
        }
        if collapse_all_groups {
            for g in &self.search.results.groups {
                self.search
                    .collapsed_groups
                    .insert((g.is_staged, g.file_path.clone()));
            }
        }
        if let Some(key) = toggle_group
            && !self.search.collapsed_groups.remove(&key)
        {
            self.search.collapsed_groups.insert(key);
        }
        if let Some(loc) = copy_location {
            ctx.copy_text(loc.clone());
            self.copied_path = loc;
            self.copied_until = Some(Instant::now() + Duration::from_millis(1600));
            self.show_toast(t("Copiado al portapapeles", "Copied to clipboard"));
        }
        if let Some(rel) = open_explorer_path {
            self.handle_card_action(ctx, DiffCardAction::OpenExplorer(rel));
        }
        if let Some(rel) = open_editor_path
            && let (Some((_, cmd, args)), Some(proj)) =
                (self.settings.resolved_editor(), self.selected_project())
        {
            match crate::git::paths::resolve_repo_path_for_external_open(&proj.record.path, &rel) {
                Ok(target_path) => {
                    let target = target_path.to_string_lossy().into_owned();
                    if let Err(e) = platform::open_in_editor(&cmd, &args, &target) {
                        self.error = Some(e);
                    }
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                }
            }
        }
        if let Some(idx) = select_match_idx {
            self.search.active_match_idx = Some(idx);
            self.ensure_search_preview_loaded(ctx, true);
        } else if nav_delta != 0 {
            self.navigate_search_match(ctx, nav_delta);
        }

        if clear_exclude_clicked {
            self.search.options.exclude_patterns.clear();
            self.settings.search_exclude_patterns.clear();
            self.search.pending_save_exclude_at = None;
            let _ = self.db.save_search_exclude(
                &self.settings.search_exclude_patterns,
                self.settings.search_exclude_enabled,
            );
            self.search.cached_diff_counts_key = None;
            if !self.search.query.trim().is_empty() {
                self.schedule_text_search(ctx, true);
            }
        }
        if exclude_toggled {
            self.settings.search_exclude_enabled = self.search.options.exclude_enabled;
            self.search.pending_save_exclude_at = None;
            let _ = self.db.save_search_exclude(
                &self.settings.search_exclude_patterns,
                self.settings.search_exclude_enabled,
            );
            self.search.cached_diff_counts_key = None;
            if !self.search.query.trim().is_empty() {
                self.schedule_text_search(ctx, true);
            }
        }
        if exclude_changed {
            self.settings.search_exclude_patterns = self.search.options.exclude_patterns.clone();
            let save_delay = Duration::from_millis(350);
            self.search.pending_save_exclude_at = Some(Instant::now() + save_delay);
            ctx.request_repaint_after(save_delay);
            self.search.cached_diff_counts_key = None;
            if !self.search.query.trim().is_empty() {
                self.schedule_text_search(ctx, false);
            }
        } else if exclude_lost_focus && self.search.pending_save_exclude_at.take().is_some() {
            let _ = self.db.save_search_exclude(
                &self.settings.search_exclude_patterns,
                self.settings.search_exclude_enabled,
            );
        }

        if scope_changed || options_changed {
            self.schedule_text_search(ctx, true);
        } else if enter_pressed {
            if self.search.pending_at.is_some()
                || self.search.results.query != self.search.query.trim()
            {
                self.schedule_text_search(ctx, true);
            } else {
                self.navigate_search_match(ctx, if shift_enter { -1 } else { 1 });
            }
        } else if query_changed {
            self.schedule_text_search(ctx, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Pos2, RawInput, Rect};

    use super::{render_preview_header_bar, split_display_path};
    use crate::persistence::ThemeMode;
    use crate::theme::palette;

    #[test]
    fn split_display_path_handles_nested_and_root_files() {
        assert_eq!(
            split_display_path("src/app/modules/payment.ts"),
            ("payment.ts", "src/app/modules")
        );
        assert_eq!(split_display_path("Cargo.toml"), ("Cargo.toml", ""));
    }

    #[test]
    fn preview_header_never_overlaps_long_path() {
        let ctx = egui::Context::default();
        let pal = palette(ThemeMode::Light);
        let long_path = "src/app/modules/payments/pages/payment-tcr/shared/services/very-long-payment-tcr-service-handler.ts";
        let mut path_rect = Rect::NOTHING;
        let mut line_badge_rect = Rect::NOTHING;

        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(520.0, 120.0))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let hdr = render_preview_header_bar(
                    ui,
                    &pal,
                    long_path,
                    Some(188),
                    Some(540),
                    true,
                    "",
                    Some("VS Code"),
                );
                path_rect = hdr.path_rect;
                line_badge_rect = hdr.line_badge_rect;
            });
        });

        assert!(
            path_rect.right() <= line_badge_rect.left() + 0.5,
            "path overlaps line badge: path={path_rect:?}, badge={line_badge_rect:?}"
        );
    }
}
