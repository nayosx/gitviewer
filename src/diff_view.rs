use std::collections::{HashMap, HashSet};

use eframe::egui;
use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontId, Rect, RichText, Stroke, TextFormat};

use crate::diff_parser::{DiffSegment, FileDiff, RowType, UnifiedRow};
use crate::i18n::{self, t};
use crate::icons;
use crate::theme::ThemePalette;

const ROW_HEIGHT: f32 = 18.0;
const MAX_WRAPPED_FILE_ROWS: usize = 250;

pub enum DiffCardAction {
    OpenExplorer(String),
    OpenInEditor(String),
    CopyPath(String),
    StageFile(String),
    UnstageFile(String),
    DiscardFile { path: String, is_untracked: bool },
    ResolveConflict(String),
}

fn is_conflicted_status(status: &str) -> bool {
    matches!(status, "UU" | "AA" | "DD" | "AU" | "UA" | "DU" | "UD")
}

#[derive(Clone, Copy)]
pub struct SearchHighlight<'a> {
    pub query: &'a str,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

pub struct DiffRenderOptions<'a> {
    pub word_wrap: bool,
    pub unified_mode: bool,
    pub default_collapsed: bool,
    pub compact_buttons: bool,
    pub git_action_busy: bool,
    pub show_stage_actions: bool,
    pub allow_discard: bool,
    pub editor_label: Option<&'a str>,
    pub search_query: &'a str,
    pub search_case_sensitive: bool,
    pub search_whole_word: bool,
    pub search_match_counts: Option<&'a HashMap<(bool, String), usize>>,
    pub scroll_to_card: Option<&'a (bool, String)>,
    pub scroll_salt_prefix: &'a str,
    pub left_title: &'a str,
    pub right_title: &'a str,
    pub copied_path: &'a str,
    pub empty_hint: &'a str,
}

fn format_line_num(buf: &mut [u8; 16], line_num: Option<usize>) -> &str {
    let Some(mut n) = line_num else {
        buf[..4].copy_from_slice(b"    ");
        return std::str::from_utf8(&buf[..4]).unwrap_or("    ");
    };

    let mut pos = buf.len();
    if n == 0 {
        pos -= 1;
        buf[pos] = b'0';
    } else {
        while n > 0 && pos > 0 {
            pos -= 1;
            buf[pos] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    while buf.len() - pos < 4 && pos > 0 {
        pos -= 1;
        buf[pos] = b' ';
    }
    std::str::from_utf8(&buf[pos..]).unwrap_or("")
}

fn row_colors(row_type: RowType, pal: &ThemePalette) -> (Color32, Color32, Color32) {
    match row_type {
        RowType::Del => (pal.diff_del_bg, pal.diff_del_fg, pal.diff_del_inline),
        RowType::Add => (pal.diff_add_bg, pal.diff_add_fg, pal.diff_add_inline),
        RowType::Hunk => (pal.diff_hunk_bg, pal.diff_hunk_fg, Color32::TRANSPARENT),
        RowType::Empty => (pal.diff_empty_bg, pal.diff_empty_fg, Color32::TRANSPARENT),
        RowType::Ctx => (Color32::TRANSPARENT, pal.diff_ctx_fg, Color32::TRANSPARENT),
    }
}

/// Finds non-overlapping byte ranges `[start, end)` in `text` matching `needle_lower`
/// case-insensitively on Unicode character boundaries.
#[cfg_attr(not(test), allow(dead_code))]
pub fn find_case_insensitive_ranges(text: &str, needle_lower: &str) -> Vec<(usize, usize)> {
    crate::search::find_match_ranges(text, needle_lower, false, false)
}

pub fn append_with_search_highlights(
    job: &mut LayoutJob,
    text: &str,
    font_id: &FontId,
    base_fg: Color32,
    base_bg: Color32,
    search: SearchHighlight<'_>,
    pal: &ThemePalette,
) {
    if text.is_empty() {
        return;
    }
    if search.query.is_empty() {
        let mut fmt = TextFormat::simple(font_id.clone(), base_fg);
        if base_bg != Color32::TRANSPARENT {
            fmt.background = base_bg;
        }
        job.append(text, 0.0, fmt);
        return;
    }

    let ranges = crate::search::find_match_ranges(
        text,
        search.query,
        search.case_sensitive,
        search.whole_word,
    );
    if ranges.is_empty() {
        let mut fmt = TextFormat::simple(font_id.clone(), base_fg);
        if base_bg != Color32::TRANSPARENT {
            fmt.background = base_bg;
        }
        job.append(text, 0.0, fmt);
        return;
    }

    let mut cursor = 0usize;
    for (start, end) in ranges {
        if start > cursor {
            let mut fmt = TextFormat::simple(font_id.clone(), base_fg);
            if base_bg != Color32::TRANSPARENT {
                fmt.background = base_bg;
            }
            job.append(&text[cursor..start], 0.0, fmt);
        }
        if end > start {
            let mut match_fmt = TextFormat::simple(font_id.clone(), pal.search_match_fg);
            match_fmt.background = pal.search_match_bg;
            job.append(&text[start..end], 0.0, match_fmt);
        }
        cursor = end.max(cursor);
    }
    if cursor < text.len() {
        let mut fmt = TextFormat::simple(font_id.clone(), base_fg);
        if base_bg != Color32::TRANSPARENT {
            fmt.background = base_bg;
        }
        job.append(&text[cursor..], 0.0, fmt);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_cell_job(
    text: &str,
    row_type: RowType,
    lang: crate::syntax::SyntaxLang,
    fg: Color32,
    inline_bg: Color32,
    parts: Option<&[DiffSegment]>,
    search: SearchHighlight<'_>,
    pal: &ThemePalette,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font_id = FontId::monospace(12.0);
    if let Some(segs) = parts {
        for seg in segs {
            let bg = if seg.changed {
                inline_bg
            } else {
                Color32::TRANSPARENT
            };
            append_with_search_highlights(&mut job, &seg.text, &font_id, fg, bg, search, pal);
        }
    } else if row_type == RowType::Ctx && lang != crate::syntax::SyntaxLang::Plain {
        crate::syntax::append_syntax_highlighted_line(
            &mut job,
            text,
            lang,
            &font_id,
            search,
            pal,
        );
    } else {
        append_with_search_highlights(
            &mut job,
            text,
            &font_id,
            fg,
            Color32::TRANSPARENT,
            search,
            pal,
        );
    }
    job
}

pub fn render_file_cards(
    ui: &mut egui::Ui,
    files: &[&FileDiff],
    collapsed: &mut HashMap<(bool, String), bool>,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    opts: &DiffRenderOptions<'_>,
) -> Option<DiffCardAction> {
    if files.is_empty() {
        ui.label(RichText::new(opts.empty_hint).color(pal.text_muted));
        return None;
    }

    let search = SearchHighlight {
        query: opts.search_query.trim(),
        case_sensitive: opts.search_case_sensitive,
        whole_word: opts.search_whole_word,
    };
    let mut action = None;

    for file in files {
        let card_key = (file.is_staged, file.file_path.clone());
        let is_conflicted = is_conflicted_status(&file.status);
        let is_collapsed = *collapsed.get(&card_key).unwrap_or(&opts.default_collapsed);
        let search_matches = if !search.query.is_empty() {
            if let Some(counts) = opts.search_match_counts {
                counts.get(&card_key).copied().unwrap_or(0)
            } else {
                file.unified_rows
                    .iter()
                    .map(|r| {
                        crate::search::count_matches(
                            &r.text,
                            search.query,
                            search.case_sensitive,
                            search.whole_word,
                        )
                    })
                    .sum()
            }
        } else {
            0
        };

        egui::Frame::NONE
            .fill(pal.diff_card_bg)
            .stroke(Stroke::new(1.0_f32, pal.divider))
            .corner_radius(6.0)
            .show(ui, |ui| {
                // Header: right-aligned buttons and stats first so long paths truncate cleanly
                let header_resp = egui::Frame::NONE
                    .fill(pal.card_header_bg)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let is_copied = opts.copied_path == file.file_path;
                                    let copy_label = if opts.compact_buttons {
                                        if is_copied {
                                            icons::CHECK.to_string()
                                        } else {
                                            icons::COPY.to_string()
                                        }
                                    } else if is_copied {
                                        format!("{} {}", icons::CHECK, t("Copiado", "Copied"))
                                    } else {
                                        format!("{} {}", icons::COPY, t("Copiar", "Copy"))
                                    };
                                    if ui
                                        .small_button(copy_label)
                                        .on_hover_text(if is_copied {
                                            t("Ruta copiada", "Path copied")
                                        } else {
                                            t("Copiar ruta del archivo", "Copy file path")
                                        })
                                        .clicked()
                                    {
                                        action =
                                            Some(DiffCardAction::CopyPath(file.file_path.clone()));
                                    }
                                    let folder_label = if opts.compact_buttons {
                                        icons::FOLDER.to_string()
                                    } else {
                                        format!("{} {}", icons::FOLDER, t("Carpeta", "Folder"))
                                    };
                                    #[cfg(target_os = "macos")]
                                    let folder_hover = t("Mostrar archivo en Finder", "Show file in Finder");
                                    #[cfg(target_os = "windows")]
                                    let folder_hover = t("Mostrar archivo en el Explorador", "Show file in Explorer");
                                    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                                    let folder_hover = t("Mostrar archivo en carpeta", "Show file in folder");
                                    if ui
                                        .small_button(folder_label)
                                        .on_hover_text(folder_hover)
                                        .clicked()
                                    {
                                        action = Some(DiffCardAction::OpenExplorer(
                                            file.file_path.clone(),
                                        ));
                                    }
                                    if let Some(ed_name) = opts.editor_label {
                                        let ed_btn_label = if opts.compact_buttons {
                                            icons::LINK_EXTERNAL.to_string()
                                        } else {
                                            format!("{} {ed_name}", icons::LINK_EXTERNAL)
                                        };
                                        let ed_hover = if i18n::is_es() {
                                            format!("Abrir {} en {ed_name}", file.file_path)
                                        } else {
                                            format!("Open {} in {ed_name}", file.file_path)
                                        };
                                        if ui
                                            .small_button(ed_btn_label)
                                            .on_hover_text(ed_hover)
                                            .clicked()
                                        {
                                            action = Some(DiffCardAction::OpenInEditor(
                                                file.file_path.clone(),
                                            ));
                                        }
                                    }
                                    if opts.allow_discard && !file.is_staged {
                                        let discard_label = if opts.compact_buttons {
                                            icons::DISCARD.to_string()
                                        } else {
                                            format!("{} {}", icons::DISCARD, t("Descartar", "Discard"))
                                        };
                                        if ui
                                            .add_enabled(
                                                !opts.git_action_busy,
                                                egui::Button::new(discard_label).small(),
                                            )
                                            .on_hover_text(t(
                                                "Descartar cambios locales de este archivo",
                                                "Discard local changes for this file",
                                            ))
                                            .clicked()
                                        {
                                            action = Some(DiffCardAction::DiscardFile {
                                                path: file.file_path.clone(),
                                                is_untracked: file.status == "??",
                                            });
                                        }
                                    }
                                    if is_conflicted {
                                        let resolve_label = if opts.compact_buttons {
                                            format!("{} {}", icons::WARNING, t("Resolver", "Resolve"))
                                        } else {
                                            format!(
                                                "{} {}",
                                                icons::WARNING,
                                                t("Resolver conflicto", "Resolve conflict")
                                            )
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(resolve_label)
                                                        .strong()
                                                        .color(pal.warn_box_fg),
                                                )
                                                .fill(pal.warn_box_bg)
                                                .small(),
                                            )
                                            .on_hover_text(t(
                                                "Abrir este archivo en el resolvedor de conflictos",
                                                "Open this file in the conflict resolver",
                                            ))
                                            .clicked()
                                        {
                                            action = Some(DiffCardAction::ResolveConflict(
                                                file.file_path.clone(),
                                            ));
                                        }
                                    } else if opts.show_stage_actions {
                                        if file.is_staged {
                                            let unstage_label = if opts.compact_buttons {
                                                icons::REMOVE.to_string()
                                            } else {
                                                format!("{} {}", icons::REMOVE, t("Quitar", "Unstage"))
                                            };
                                            if ui
                                                .add_enabled(
                                                    !opts.git_action_busy,
                                                    egui::Button::new(unstage_label).small(),
                                                )
                                                .on_hover_text(t(
                                                    "Quitar de preparados (unstage)",
                                                    "Remove from staged (unstage)",
                                                ))
                                                .clicked()
                                            {
                                                action = Some(DiffCardAction::UnstageFile(
                                                    file.file_path.clone(),
                                                ));
                                            }
                                        } else {
                                            let stage_label = if opts.compact_buttons {
                                                icons::ADD.to_string()
                                            } else {
                                                format!("{} {}", icons::ADD, t("Agregar", "Stage"))
                                            };
                                            if ui
                                                .add_enabled(
                                                    !opts.git_action_busy,
                                                    egui::Button::new(stage_label).small(),
                                                )
                                                .on_hover_text(t(
                                                    "Agregar al stage (git add)",
                                                    "Add to stage (git add)",
                                                ))
                                                .clicked()
                                            {
                                                action = Some(DiffCardAction::StageFile(
                                                    file.file_path.clone(),
                                                ));
                                            }
                                        }
                                    }

                                    ui.add_space(4.0);
                                    if search_matches > 0 {
                                        let match_text = if opts.compact_buttons {
                                            format!("{search_matches}")
                                        } else if i18n::is_es() {
                                            format!("{search_matches} coinc.")
                                        } else {
                                            format!("{search_matches} match(es)")
                                        };
                                        ui.label(
                                            RichText::new(match_text)
                                                .small()
                                                .strong()
                                                .color(pal.search_match_fg)
                                                .background_color(pal.search_match_bg),
                                        );
                                    }
                                    if file.deletions > 0 {
                                        ui.label(
                                            RichText::new(format!("-{}", file.deletions))
                                                .small()
                                                .monospace()
                                                .color(pal.status_deleted),
                                        );
                                    }
                                    if file.additions > 0 {
                                        ui.label(
                                            RichText::new(format!("+{}", file.additions))
                                                .small()
                                                .monospace()
                                                .color(pal.status_added),
                                        );
                                    }

                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            let arrow = if is_collapsed {
                                                icons::CHEVRON_RIGHT
                                            } else {
                                                icons::CHEVRON_DOWN
                                            };
                                            if ui.small_button(arrow).clicked() {
                                                collapsed.insert(card_key.clone(), !is_collapsed);
                                            }

                                            let status_color = match file.status.as_str() {
                                                "A" | "??" => pal.status_added,
                                                "D" => pal.status_deleted,
                                                "R" => pal.status_renamed,
                                                _ => pal.status_modified,
                                            };
                                            ui.label(
                                                RichText::new(&file.status)
                                                    .monospace()
                                                    .strong()
                                                    .color(status_color),
                                            );
                                            if is_conflicted {
                                                ui.label(
                                                    RichText::new(t("Conflicto", "Conflict"))
                                                        .small()
                                                        .strong()
                                                        .color(pal.warn_box_fg)
                                                        .background_color(pal.warn_box_bg),
                                                );
                                            } else if opts.show_stage_actions && file.is_staged {
                                                ui.label(
                                                    RichText::new("Staged")
                                                        .small()
                                                        .strong()
                                                        .color(pal.staged_badge_fg)
                                                        .background_color(pal.staged_badge_bg),
                                                );
                                            }
                                            if ui
                                                .add(
                                                    egui::Label::new(
                                                        RichText::new(&file.file_path).strong(),
                                                    )
                                                    .truncate()
                                                    .sense(egui::Sense::click()),
                                                )
                                                .on_hover_text(&file.file_path)
                                                .clicked()
                                            {
                                                collapsed.insert(card_key.clone(), !is_collapsed);
                                            }
                                        },
                                    );
                                },
                            );
                        });
                    });

                if opts.scroll_to_card == Some(&card_key) {
                    header_resp.response.scroll_to_me(Some(egui::Align::TOP));
                }

                if !is_collapsed {
                    let (eff_left, eff_right) = if file.is_staged {
                        ("HEAD", t("Preparado (Staged)", "Staged"))
                    } else if file.status == "??" {
                        (t("Archivo nuevo (no existía)", "New file (untracked)"), opts.right_title)
                    } else {
                        (opts.left_title, opts.right_title)
                    };
                    let total_w = ui.available_width();

                    if opts.unified_mode {
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!(
                                    "{eff_left}  →  {eff_right}  {}",
                                    t("(Vista unificada)", "(Unified view)")
                                ))
                                .small()
                                .strong()
                                .color(pal.text_muted),
                            );
                        });
                        ui.separator();

                        if opts.word_wrap {
                            render_wrapped_unified_rows(
                                ui,
                                file,
                                total_w.max(240.0),
                                expanded_large_files,
                                pal,
                                search,
                            );
                        } else {
                            egui::ScrollArea::horizontal()
                                .id_salt((opts.scroll_salt_prefix, "uni", file.is_staged, &file.file_path))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    render_virtualized_unified_rows(
                                        ui,
                                        file,
                                        total_w.max(240.0),
                                        pal,
                                        search,
                                    );
                                });
                        }
                    } else {
                        let col_w = ((total_w - 8.0) * 0.5).max(160.0);

                        // Column headers
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_w, 20.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(eff_left)
                                            .small()
                                            .strong()
                                            .color(pal.text_muted),
                                    );
                                },
                            );
                            ui.separator();
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_w, 20.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(eff_right)
                                            .small()
                                            .strong()
                                            .color(pal.text_muted),
                                    );
                                },
                            );
                        });

                        ui.separator();

                        egui::ScrollArea::horizontal()
                            .id_salt((opts.scroll_salt_prefix, file.is_staged, &file.file_path))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;

                                if !opts.word_wrap {
                                    render_virtualized_rows(
                                        ui,
                                        file,
                                        col_w,
                                        pal,
                                        search,
                                    );
                                } else {
                                    render_wrapped_rows(
                                        ui,
                                        file,
                                        col_w,
                                        expanded_large_files,
                                        pal,
                                        search,
                                    );
                                }
                            });
                    }
                }
            });

        ui.add_space(8.0);
    }

    action
}

fn render_virtualized_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    base_col_w: f32,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.rows.len();
    if total_rows == 0 {
        return;
    }

    let char_w = ui.fonts(|f| f.glyph_width(&FontId::monospace(12.0), '0'));
    let gutter_w = char_w * 5.0 + 18.0;
    let eff_col_w = base_col_w.max(file.max_col_chars as f32 * char_w + gutter_w);
    let divider_w = 5.0;
    let total_row_w = eff_col_w * 2.0 + divider_w;

    let start_y = ui.cursor().top();
    let clip = ui.clip_rect();
    let first_row = if clip.min.y > start_y {
        (((clip.min.y - start_y) / ROW_HEIGHT).floor() as usize).min(total_rows)
    } else {
        0
    };
    let last_row = if clip.max.y > start_y {
        ((((clip.max.y - start_y) / ROW_HEIGHT).ceil() as usize) + 1)
            .min(total_rows)
            .max(first_row)
    } else {
        first_row
    };

    if first_row > 0 {
        ui.allocate_space(egui::vec2(total_row_w, first_row as f32 * ROW_HEIGHT));
    }

    let div_stroke = Stroke::new(1.0_f32, pal.divider);
    let mut num_buf = [0u8; 16];
    let lang = crate::syntax::detect_language(&file.file_path);

    for row in &file.rows[first_row..last_row] {
        let (row_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_row_w, ROW_HEIGHT), egui::Sense::hover());

        let left_rect = Rect::from_min_size(row_rect.min, egui::vec2(eff_col_w, ROW_HEIGHT));
        let div_x = row_rect.min.x + eff_col_w + divider_w * 0.5;
        let right_rect = Rect::from_min_size(
            egui::pos2(row_rect.min.x + eff_col_w + divider_w, row_rect.min.y),
            egui::vec2(eff_col_w, ROW_HEIGHT),
        );

        let (left_bg, left_fg, left_inline) = row_colors(row.left_type, pal);
        let (right_bg, right_fg, right_inline) = row_colors(row.right_type, pal);

        let painter = ui.painter();
        if left_bg != Color32::TRANSPARENT {
            painter.rect_filled(left_rect, 0.0, left_bg);
        }
        if right_bg != Color32::TRANSPARENT {
            painter.rect_filled(right_rect, 0.0, right_bg);
        }
        painter.vline(div_x, row_rect.y_range(), div_stroke);

        render_virtual_cell(
            ui,
            left_rect,
            &mut num_buf,
            row.left_num,
            &row.left_text,
            row.left_type,
            lang,
            left_fg,
            left_inline,
            row.left_parts.as_deref(),
            search,
            pal,
        );
        render_virtual_cell(
            ui,
            right_rect,
            &mut num_buf,
            row.right_num,
            &row.right_text,
            row.right_type,
            lang,
            right_fg,
            right_inline,
            row.right_parts.as_deref(),
            search,
            pal,
        );
    }

    if last_row < total_rows {
        ui.allocate_space(egui::vec2(
            total_row_w,
            (total_rows - last_row) as f32 * ROW_HEIGHT,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_virtual_cell(
    ui: &mut egui::Ui,
    rect: Rect,
    num_buf: &mut [u8; 16],
    line_num: Option<usize>,
    text: &str,
    row_type: RowType,
    lang: crate::syntax::SyntaxLang,
    fg: Color32,
    inline_bg: Color32,
    parts: Option<&[DiffSegment]>,
    search: SearchHighlight<'_>,
    pal: &ThemePalette,
) {
    let mut cell_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    cell_ui.spacing_mut().item_spacing.x = 6.0;

    let num_str = format_line_num(num_buf, line_num);
    cell_ui.label(
        RichText::new(num_str)
            .monospace()
            .size(11.5)
            .color(pal.line_num_fg),
    );

    let job = build_cell_job(text, row_type, lang, fg, inline_bg, parts, search, pal);
    cell_ui.add(egui::Label::new(job).extend());
}

fn render_virtualized_unified_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    base_w: f32,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.unified_rows.len();
    if total_rows == 0 {
        return;
    }

    let char_w = ui.fonts(|f| f.glyph_width(&FontId::monospace(12.0), '0'));
    let gutter_w = char_w * 11.0 + 30.0;
    let total_row_w = base_w.max(file.max_unified_chars as f32 * char_w + gutter_w);

    let start_y = ui.cursor().top();
    let clip = ui.clip_rect();
    let first_row = if clip.min.y > start_y {
        (((clip.min.y - start_y) / ROW_HEIGHT).floor() as usize).min(total_rows)
    } else {
        0
    };
    let last_row = if clip.max.y > start_y {
        ((((clip.max.y - start_y) / ROW_HEIGHT).ceil() as usize) + 1)
            .min(total_rows)
            .max(first_row)
    } else {
        first_row
    };

    if first_row > 0 {
        ui.allocate_space(egui::vec2(total_row_w, first_row as f32 * ROW_HEIGHT));
    }

    let mut old_buf = [0u8; 16];
    let mut new_buf = [0u8; 16];
    let lang = crate::syntax::detect_language(&file.file_path);

    for row in &file.unified_rows[first_row..last_row] {
        let (row_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_row_w, ROW_HEIGHT), egui::Sense::hover());
        let (bg, fg, inline_bg) = row_colors(row.row_type, pal);
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(row_rect, 0.0, bg);
        }

        let mut cell_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row_rect.shrink2(egui::vec2(6.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cell_ui.spacing_mut().item_spacing.x = 6.0;

        let old_str = format_line_num(&mut old_buf, row.old_num);
        let new_str = format_line_num(&mut new_buf, row.new_num);
        cell_ui.label(
            RichText::new(format!("{old_str} {new_str}"))
                .monospace()
                .size(11.5)
                .color(pal.line_num_fg),
        );
        let prefix_str = match row.prefix {
            '+' => "+",
            '-' => "-",
            _ => " ",
        };
        cell_ui.label(
            RichText::new(prefix_str)
                .monospace()
                .strong()
                .color(fg),
        );

        let job = build_cell_job(
            &row.text,
            row.row_type,
            lang,
            fg,
            inline_bg,
            row.parts.as_deref(),
            search,
            pal,
        );
        cell_ui.add(egui::Label::new(job).extend());
    }

    if last_row < total_rows {
        ui.allocate_space(egui::vec2(
            total_row_w,
            (total_rows - last_row) as f32 * ROW_HEIGHT,
        ));
    }
}

fn render_wrapped_unified_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    row_w: f32,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.unified_rows.len();
    let card_key = (file.is_staged, file.file_path.clone());
    let is_expanded = expanded_large_files.contains(&card_key);
    let limit = if is_expanded || total_rows <= MAX_WRAPPED_FILE_ROWS {
        total_rows
    } else {
        MAX_WRAPPED_FILE_ROWS
    };

    let mut old_buf = [0u8; 16];
    let mut new_buf = [0u8; 16];
    let lang = crate::syntax::detect_language(&file.file_path);

    for row in &file.unified_rows[..limit] {
        render_wrapped_unified_row(
            ui,
            row_w,
            &mut old_buf,
            &mut new_buf,
            row,
            lang,
            pal,
            search,
        );
    }

    if limit < total_rows {
        let remaining = total_rows - limit;
        ui.add_space(4.0);
        let btn_text = if i18n::is_es() {
            format!("Mostrar todas las líneas ({remaining} restantes)")
        } else {
            format!("Show all lines ({remaining} remaining)")
        };
        if ui.button(btn_text).clicked() {
            expanded_large_files.insert(card_key);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_wrapped_unified_row(
    ui: &mut egui::Ui,
    row_w: f32,
    old_buf: &mut [u8; 16],
    new_buf: &mut [u8; 16],
    row: &UnifiedRow,
    lang: crate::syntax::SyntaxLang,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let (bg, fg, inline_bg) = row_colors(row.row_type, pal);
    let bg_idx = if bg != Color32::TRANSPARENT {
        Some(ui.painter().add(egui::Shape::Noop))
    } else {
        None
    };

    let resp = ui.allocate_ui_with_layout(
        egui::vec2(row_w, 0.0),
        egui::Layout::left_to_right(egui::Align::TOP),
        |ui| {
            ui.set_min_width(row_w);
            ui.set_max_width(row_w);
            ui.spacing_mut().item_spacing.x = 6.0;

            let old_str = format_line_num(old_buf, row.old_num);
            let new_str = format_line_num(new_buf, row.new_num);
            ui.label(
                RichText::new(format!("{old_str} {new_str}"))
                    .monospace()
                    .size(11.5)
                    .color(pal.line_num_fg),
            );
            let prefix_str = match row.prefix {
                '+' => "+",
                '-' => "-",
                _ => " ",
            };
            ui.label(RichText::new(prefix_str).monospace().strong().color(fg));

            let job = build_cell_job(
                &row.text,
                row.row_type,
                lang,
                fg,
                inline_bg,
                row.parts.as_deref(),
                search,
                pal,
            );
            ui.add(egui::Label::new(job).wrap());
        },
    );

    if let Some(idx) = bg_idx {
        let mut rect = resp.response.rect;
        rect.set_width(rect.width().max(row_w));
        ui.painter().set(idx, egui::Shape::rect_filled(rect, 0.0, bg));
    }
}

fn render_wrapped_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    col_w: f32,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.rows.len();
    let card_key = (file.is_staged, file.file_path.clone());
    let is_expanded = expanded_large_files.contains(&card_key);
    let limit = if is_expanded || total_rows <= MAX_WRAPPED_FILE_ROWS {
        total_rows
    } else {
        MAX_WRAPPED_FILE_ROWS
    };

    let mut num_buf = [0u8; 16];
    let lang = crate::syntax::detect_language(&file.file_path);

    for row in &file.rows[..limit] {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            render_wrapped_cell(
                ui,
                col_w,
                &mut num_buf,
                row.left_num,
                &row.left_text,
                row.left_type,
                lang,
                row.left_parts.as_deref(),
                search,
                pal,
            );
            ui.separator();
            render_wrapped_cell(
                ui,
                col_w,
                &mut num_buf,
                row.right_num,
                &row.right_text,
                row.right_type,
                lang,
                row.right_parts.as_deref(),
                search,
                pal,
            );
        });
    }

    if limit < total_rows {
        let remaining = total_rows - limit;
        ui.add_space(4.0);
        let btn_text = if i18n::is_es() {
            format!("Mostrar todas las líneas ({remaining} restantes)")
        } else {
            format!("Show all lines ({remaining} remaining)")
        };
        if ui.button(btn_text).clicked() {
            expanded_large_files.insert(card_key);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_wrapped_cell(
    ui: &mut egui::Ui,
    col_w: f32,
    num_buf: &mut [u8; 16],
    line_num: Option<usize>,
    text: &str,
    row_type: RowType,
    lang: crate::syntax::SyntaxLang,
    parts: Option<&[DiffSegment]>,
    search: SearchHighlight<'_>,
    pal: &ThemePalette,
) {
    let (bg, fg, inline_bg) = row_colors(row_type, pal);
    let bg_idx = if bg != Color32::TRANSPARENT {
        Some(ui.painter().add(egui::Shape::Noop))
    } else {
        None
    };

    let resp = ui.allocate_ui_with_layout(
        egui::vec2(col_w, 0.0),
        egui::Layout::left_to_right(egui::Align::TOP),
        |ui| {
            ui.set_min_width(col_w);
            ui.set_max_width(col_w);
            ui.spacing_mut().item_spacing.x = 6.0;

            let num_str = format_line_num(num_buf, line_num);
            ui.label(
                RichText::new(num_str)
                    .monospace()
                    .size(11.5)
                    .color(pal.line_num_fg),
            );

            let job = build_cell_job(text, row_type, lang, fg, inline_bg, parts, search, pal);
            ui.add(egui::Label::new(job).wrap());
        },
    );

    if let Some(idx) = bg_idx {
        let mut rect = resp.response.rect;
        rect.set_width(rect.width().max(col_w));
        ui.painter().set(idx, egui::Shape::rect_filled(rect, 0.0, bg));
    }
}

#[cfg(test)]
mod tests {
    use super::find_case_insensitive_ranges;

    #[test]
    fn finds_case_insensitive_ascii_and_utf8_matches() {
        assert!(find_case_insensitive_ranges("hola mundo", "").is_empty());
        assert!(find_case_insensitive_ranges("", "abc").is_empty());

        let text = "Función Árbol y función árbol";
        let ranges = find_case_insensitive_ranges(text, "función");
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].0..ranges[0].1], "Función");
        assert_eq!(&text[ranges[1].0..ranges[1].1], "función");

        let accent_ranges = find_case_insensitive_ranges(text, "árbol");
        assert_eq!(accent_ranges.len(), 2);
        assert_eq!(&text[accent_ranges[0].0..accent_ranges[0].1], "Árbol");
        assert_eq!(&text[accent_ranges[1].0..accent_ranges[1].1], "árbol");
    }
}
