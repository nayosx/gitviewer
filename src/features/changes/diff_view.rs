use std::collections::{HashMap, HashSet};

use eframe::egui;
use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontId, Rect, RichText, Stroke, TextFormat};

use crate::features::changes::parser::{
    DiffFileMeta, DiffLoadState, DiffSegmentRef, FileDiff, RowType, UnifiedRowView,
    compute_inline_segments_borrowed,
};
use crate::i18n::{self, t};
use crate::icons;
use crate::syntax::{SyntaxLang, detect_language};
use crate::theme::ThemePalette;
use crate::ui::{self, Button, Variant, tokens, typography};

const ROW_HEIGHT: f32 = 18.0;
const LAZY_LOOKAHEAD_PX: f32 = 400.0;
const WRAP_OVERSCAN_PX: f32 = 180.0;
const MAX_WRAPPED_FILE_ROWS: usize = 250;

pub enum DiffCardAction {
    OpenExplorer(String),
    OpenInEditor(String),
    CopyPath(String),
    ToggleStageSelection(String),
    StageFile(String),
    UnstageFile(String),
    DiscardFile { path: String, is_untracked: bool },
    ResolveConflict(String),
    LoadFullDiff { is_staged: bool, path: String },
    RetryLoadDiff { is_staged: bool, path: String },
}

pub struct LazyCardItem<'a> {
    pub meta: &'a DiffFileMeta,
    pub state: &'a DiffLoadState,
    pub diff: Option<&'a FileDiff>,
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
    pub inline_header_actions: bool,
    pub git_action_busy: bool,
    pub show_stage_actions: bool,
    pub selected_stage_files: &'a HashSet<String>,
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

fn paint_change_marker(painter: &egui::Painter, rect: Rect, kind: RowType, pal: &ThemePalette) {
    let color = match kind {
        RowType::Add => pal.diff_add_bar,
        RowType::Del => pal.diff_del_bar,
        _ => return,
    };
    painter.rect_filled(
        Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())),
        0.0,
        color,
    );
}

#[cfg(test)]
fn find_case_insensitive_ranges(text: &str, needle_lower: &str) -> Vec<(usize, usize)> {
    crate::features::search::engine::find_match_ranges(text, needle_lower, false, false)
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

    let ranges = crate::features::search::engine::find_match_ranges(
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
    lang: SyntaxLang,
    fg: Color32,
    inline_bg: Color32,
    parts: Option<&[DiffSegmentRef<'_>]>,
    search: SearchHighlight<'_>,
    pal: &ThemePalette,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font_id = FontId::monospace(typography::CODE);
    if let Some(segs) = parts {
        for seg in segs {
            let bg = if seg.changed {
                inline_bg
            } else {
                Color32::TRANSPARENT
            };
            append_with_search_highlights(&mut job, seg.text, &font_id, fg, bg, search, pal);
        }
    } else if row_type == RowType::Ctx && lang != SyntaxLang::Plain {
        crate::syntax::append_syntax_highlighted_line(&mut job, text, lang, &font_id, search, pal);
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

#[derive(Clone, Copy)]
enum HeaderAction {
    Copy,
    Explorer,
    Editor,
    Discard,
    Resolve,
    Stage,
    Unstage,
}

enum HeaderItem {
    Additions,
    Deletions,
    Status,
    Staged,
    Matches,
    Action(HeaderAction),
}

struct FileHeader<'a, 'options> {
    file_path: &'a str,
    status: &'a str,
    is_staged: bool,
    additions: usize,
    deletions: usize,
    opts: &'a DiffRenderOptions<'options>,
    pal: &'a ThemePalette,
    is_conflicted: bool,
    search_matches: usize,
}

impl FileHeader<'_, '_> {
    fn show(
        &self,
        ui: &mut egui::Ui,
        is_collapsed: bool,
        collapsed: &mut HashMap<(bool, String), bool>,
        card_key: &(bool, String),
    ) -> Option<DiffCardAction> {
        let right_to_left = egui::Layout::right_to_left(egui::Align::Center);
        let compact = self.opts.compact_buttons;
        let width = ui.available_width();
        let minimum_width = if compact { 340.0 } else { 480.0 }
            + if self.opts.editor_label.is_some() {
                if compact { 36.0 } else { 96.0 }
            } else {
                0.0
            }
            + if self.search_matches > 0 { 76.0 } else { 0.0 }
            + if self.opts.show_stage_actions && self.is_staged {
                58.0
            } else {
                0.0
            };
        let inline = self.opts.inline_header_actions && width >= minimum_width;
        let mut action = None;
        let mut selection_action = None;
        let mut toggled = false;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = tokens::XS;
            let arrow = if is_collapsed {
                icons::CHEVRON_RIGHT
            } else {
                icons::CHEVRON_DOWN
            };
            toggled |= ui
                .add(
                    Button::icon(
                        arrow,
                        t("Expandir o colapsar diff", "Expand or collapse diff"),
                    )
                    .compact(),
                )
                .clicked();
            if self.opts.show_stage_actions && !self.is_staged {
                let mut selected = self.opts.selected_stage_files.contains(self.file_path);
                let response = ui.add_enabled(
                    !self.opts.git_action_busy,
                    egui::Checkbox::without_text(&mut selected),
                );
                if response.changed() {
                    selection_action = Some(DiffCardAction::ToggleStageSelection(
                        self.file_path.to_string(),
                    ));
                }
                response.on_hover_text(t(
                    "Seleccionar para preparar en el próximo commit",
                    "Select to stage for the next commit",
                ));
            }
            ui.with_layout(right_to_left, |ui| {
                if inline {
                    action = self.controls(ui, true, compact);
                } else if !self.opts.inline_header_actions {
                    self.render_count(ui, false);
                    self.render_count(ui, true);
                }

                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    toggled |= ui
                        .add(
                            egui::Label::new(RichText::new(self.file_path).strong())
                                .truncate()
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text(self.file_path)
                        .clicked();
                });
            });
        });
        if !inline {
            if self.opts.inline_header_actions {
                ui.with_layout(right_to_left.with_main_wrap(true), |ui| {
                    ui.spacing_mut().item_spacing.x = tokens::XS;
                    action = self.controls(ui, true, compact || width < 360.0);
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = tokens::XS;
                    action = self.controls(ui, false, compact);
                });
            }
        }
        if toggled {
            collapsed.insert(card_key.clone(), !is_collapsed);
        }
        selection_action.or(action)
    }

    fn controls(
        &self,
        ui: &mut egui::Ui,
        right_aligned: bool,
        compact: bool,
    ) -> Option<DiffCardAction> {
        use HeaderItem::*;

        let stage_action = if self.is_conflicted {
            Some(HeaderAction::Resolve)
        } else if self.opts.show_stage_actions {
            Some(if self.is_staged {
                HeaderAction::Unstage
            } else {
                HeaderAction::Stage
            })
        } else {
            None
        };
        let mut items = [
            right_aligned.then_some(Additions),
            right_aligned.then_some(Deletions),
            Some(Status),
            (self.opts.show_stage_actions && self.is_staged && !self.is_conflicted)
                .then_some(Staged),
            (self.search_matches > 0).then_some(Matches),
            Some(Action(HeaderAction::Copy)),
            Some(Action(HeaderAction::Explorer)),
            self.opts.editor_label.map(|_| Action(HeaderAction::Editor)),
            (self.opts.allow_discard && !self.is_staged).then_some(Action(HeaderAction::Discard)),
            stage_action.map(Action),
        ];
        if right_aligned {
            items.reverse();
        }

        let mut clicked = None;
        for item in items.into_iter().flatten() {
            match item {
                Additions => self.render_count(ui, true),
                Deletions => self.render_count(ui, false),
                Status => {
                    ui::file_status(ui, self.status, self.pal);
                }
                Staged => {
                    ui::badge(
                        ui,
                        t("Preparado", "Staged"),
                        self.pal.staged_badge_bg,
                        self.pal.staged_badge_fg,
                    );
                }
                Matches => {
                    ui::badge(
                        ui,
                        format!("{} {}", self.search_matches, t("coinc.", "matches")),
                        self.pal.search_match_bg,
                        self.pal.search_match_fg,
                    );
                }
                Action(action) => {
                    if let Some(action) = self.render_action(ui, action, compact) {
                        clicked = Some(action);
                    }
                }
            }
        }
        clicked
    }

    fn render_count(&self, ui: &mut egui::Ui, added: bool) {
        let (count, prefix, color) = if added {
            (self.additions, '+', self.pal.status_added)
        } else {
            (self.deletions, '-', self.pal.status_deleted)
        };
        if count > 0 {
            ui.label(
                RichText::new(format!("{prefix}{count}"))
                    .small()
                    .monospace()
                    .color(color),
            );
        }
    }

    fn render_action(
        &self,
        ui: &mut egui::Ui,
        action: HeaderAction,
        compact: bool,
    ) -> Option<DiffCardAction> {
        use HeaderAction::*;

        let (icon, label, tooltip) = match action {
            Copy if self.opts.copied_path == self.file_path => (
                icons::CHECK,
                t("Copiado", "Copied"),
                t("Ruta copiada", "Path copied"),
            ),
            Copy => (
                icons::COPY,
                t("Copiar", "Copy"),
                t("Copiar ruta del archivo", "Copy file path"),
            ),
            Explorer => (
                icons::FOLDER,
                t("Carpeta", "Folder"),
                if cfg!(target_os = "macos") {
                    t("Mostrar archivo en Finder", "Show file in Finder")
                } else if cfg!(target_os = "windows") {
                    t("Mostrar archivo en el Explorador", "Show file in Explorer")
                } else {
                    t("Mostrar archivo en carpeta", "Show file in folder")
                },
            ),
            Editor => (
                icons::LINK_EXTERNAL,
                self.opts.editor_label?,
                t("Abrir archivo en el editor", "Open file in editor"),
            ),
            Discard => (
                icons::DISCARD,
                t("Descartar", "Discard"),
                t(
                    "Descartar cambios locales de este archivo",
                    "Discard local changes for this file",
                ),
            ),
            Resolve => (
                icons::WARNING,
                t("Resolver conflicto", "Resolve conflict"),
                t(
                    "Abrir este archivo en el resolvedor de conflictos",
                    "Open this file in the conflict resolver",
                ),
            ),
            Stage => (
                icons::ADD,
                t("Agregar", "Stage"),
                t("Agregar al stage (git add)", "Add to stage (git add)"),
            ),
            Unstage => (
                icons::REMOVE,
                t("Quitar", "Unstage"),
                t(
                    "Quitar de preparados (unstage)",
                    "Remove from staged (unstage)",
                ),
            ),
        };
        let text = if compact {
            RichText::new(icon)
        } else if matches!(action, Editor) {
            let end = label
                .char_indices()
                .nth(15)
                .map_or(label.len(), |(pos, _)| pos);
            let suffix = if end == label.len() { "" } else { "…" };
            RichText::new(format!("{icon} {}{suffix}", &label[..end]))
        } else {
            RichText::new(format!("{icon} {label}"))
        };
        let clicked = match action {
            Resolve => ui
                .add(
                    egui::Button::new(text.strong().color(self.pal.warn_box_fg))
                        .fill(self.pal.warn_box_bg)
                        .small(),
                )
                .on_hover_text(tooltip)
                .clicked(),
            _ => {
                let enabled =
                    !matches!(action, Stage | Unstage | Discard) || !self.opts.git_action_busy;
                let variant = if matches!(action, Stage | Unstage) {
                    Variant::Secondary
                } else {
                    Variant::Ghost
                };
                let text = if matches!(action, Discard) {
                    text.color(self.pal.error_fg)
                } else {
                    text
                };
                ui.add_enabled(enabled, Button::new(text, variant).compact())
                    .on_hover_text(tooltip)
                    .clicked()
            }
        };
        clicked.then(|| {
            let path = self.file_path.to_string();
            match action {
                Copy => DiffCardAction::CopyPath(path),
                Explorer => DiffCardAction::OpenExplorer(path),
                Editor => DiffCardAction::OpenInEditor(path),
                Discard => DiffCardAction::DiscardFile {
                    path,
                    is_untracked: self.status == "??",
                },
                Resolve => DiffCardAction::ResolveConflict(path),
                Stage => DiffCardAction::StageFile(path),
                Unstage => DiffCardAction::UnstageFile(path),
            }
        })
    }
}

/// Renders eagerly parsed `FileDiff` cards (used by commit detail preview).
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
                (0..file.unified_len())
                    .map(|i| {
                        crate::features::search::engine::count_matches(
                            file.unified_row(i).text,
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
        let lang = detect_language(&file.file_path);

        let card_stroke = if ui.visuals().dark_mode {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, pal.card_border)
        };
        egui::Frame::NONE
            .fill(pal.diff_card_bg)
            .stroke(card_stroke)
            .corner_radius(tokens::CARD_RADIUS)
            .show(ui, |ui| {
                let header_resp = egui::Frame::NONE
                    .fill(pal.card_header_bg)
                    .corner_radius(tokens::CONTROL_RADIUS)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        let header = FileHeader {
                            file_path: &file.file_path,
                            status: &file.status,
                            is_staged: file.is_staged,
                            additions: file.additions,
                            deletions: file.deletions,
                            opts,
                            pal,
                            is_conflicted,
                            search_matches,
                        };
                        if let Some(header_action) =
                            header.show(ui, is_collapsed, collapsed, &card_key)
                        {
                            action = Some(header_action);
                        }
                    });

                if opts.scroll_to_card == Some(&card_key) {
                    header_resp.response.scroll_to_me(Some(egui::Align::TOP));
                }

                if !is_collapsed {
                    render_loaded_diff_body(
                        ui,
                        file,
                        lang,
                        expanded_large_files,
                        pal,
                        opts,
                        search,
                    );
                }
            });

        ui.add_space(8.0);
    }

    action
}

pub struct LazyCardRenderState<'a> {
    pub collapsed: &'a mut HashMap<(bool, String), bool>,
    pub expanded_large_files: &'a mut HashSet<(bool, String)>,
    pub evicted_keys: &'a HashSet<(bool, String)>,
    pub requested_loads: &'a mut Vec<(bool, String)>,
}

/// Renders lazy-loaded working-tree diff cards. Only expanded cards intersecting the
/// viewport (plus lookahead margin) emit load requests into `state.requested_loads`.
pub fn render_lazy_file_cards(
    ui: &mut egui::Ui,
    items: &[LazyCardItem<'_>],
    state: LazyCardRenderState<'_>,
    pal: &ThemePalette,
    opts: &DiffRenderOptions<'_>,
) -> Option<DiffCardAction> {
    let LazyCardRenderState {
        collapsed,
        expanded_large_files,
        evicted_keys,
        requested_loads,
    } = state;
    if items.is_empty() {
        ui.label(RichText::new(opts.empty_hint).color(pal.text_muted));
        return None;
    }

    let search = SearchHighlight {
        query: opts.search_query.trim(),
        case_sensitive: opts.search_case_sensitive,
        whole_word: opts.search_whole_word,
    };
    let clip_expanded = ui.clip_rect().expand(LAZY_LOOKAHEAD_PX);
    let mut action = None;

    for item in items {
        let meta = item.meta;
        let card_key = (meta.is_staged, meta.file_path.clone());
        let is_conflicted = meta.is_conflicted || is_conflicted_status(&meta.status);
        let is_collapsed = *collapsed.get(&card_key).unwrap_or(&opts.default_collapsed);
        let search_matches = if !search.query.is_empty() {
            opts.search_match_counts
                .and_then(|counts| counts.get(&card_key).copied())
                .unwrap_or(0)
        } else {
            0
        };
        let (additions, deletions) = match item.diff {
            Some(d) => (d.additions, d.deletions),
            None => (meta.additions, meta.deletions),
        };

        let card_stroke = if ui.visuals().dark_mode {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, pal.card_border)
        };
        let frame_resp = egui::Frame::NONE
            .fill(pal.diff_card_bg)
            .stroke(card_stroke)
            .corner_radius(tokens::CARD_RADIUS)
            .show(ui, |ui| {
                let header_resp = egui::Frame::NONE
                    .fill(pal.card_header_bg)
                    .corner_radius(tokens::CONTROL_RADIUS)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        let header = FileHeader {
                            file_path: &meta.file_path,
                            status: &meta.status,
                            is_staged: meta.is_staged,
                            additions,
                            deletions,
                            opts,
                            pal,
                            is_conflicted,
                            search_matches,
                        };
                        if let Some(header_action) =
                            header.show(ui, is_collapsed, collapsed, &card_key)
                        {
                            action = Some(header_action);
                        }
                    });

                let is_scroll_target = opts.scroll_to_card == Some(&card_key);
                if is_scroll_target {
                    header_resp.response.scroll_to_me(Some(egui::Align::TOP));
                }

                if !is_collapsed {
                    if let Some(diff) = item.diff
                        && matches!(item.state, DiffLoadState::Loaded)
                    {
                        render_loaded_diff_body(
                            ui,
                            diff,
                            meta.lang,
                            expanded_large_files,
                            pal,
                            opts,
                            search,
                        );
                    } else {
                        match item.state {
                            DiffLoadState::NotLoaded | DiffLoadState::Queued | DiffLoadState::Loading => {
                                let is_evicted = evicted_keys.contains(&card_key);
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width().max(120.0), 28.0),
                                    egui::Sense::hover(),
                                );
                                let near_viewport =
                                    is_scroll_target || clip_expanded.intersects(rect);
                                if is_evicted && matches!(item.state, DiffLoadState::NotLoaded) {
                                    let mut row_ui = ui.new_child(
                                        egui::UiBuilder::new()
                                            .max_rect(rect.shrink2(egui::vec2(10.0, 2.0)))
                                            .layout(egui::Layout::left_to_right(
                                                egui::Align::Center,
                                            )),
                                    );
                                    row_ui.label(
                                        RichText::new(t(
                                            "Diff liberado de la caché para mantener la memoria acotada.",
                                            "Diff evicted from cache to keep memory bounded.",
                                        ))
                                        .small()
                                        .color(pal.text_muted),
                                    );
                                    if row_ui
                                        .small_button(t("Recargar diff", "Reload diff"))
                                        .clicked()
                                    {
                                        action = Some(DiffCardAction::RetryLoadDiff {
                                            is_staged: meta.is_staged,
                                            path: meta.file_path.clone(),
                                        });
                                    }
                                } else {
                                    if matches!(item.state, DiffLoadState::NotLoaded) && near_viewport {
                                        requested_loads.push(card_key.clone());
                                    }
                                    let mut row_ui = ui.new_child(
                                        egui::UiBuilder::new()
                                            .max_rect(rect.shrink2(egui::vec2(10.0, 2.0)))
                                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                    );
                                    if near_viewport || !matches!(item.state, DiffLoadState::NotLoaded) {
                                        row_ui.spinner();
                                        row_ui.label(
                                            RichText::new(t("Cargando diff...", "Loading diff..."))
                                                .small()
                                                .color(pal.text_muted),
                                        );
                                    } else {
                                        row_ui.label(
                                            RichText::new(t(
                                                "Diff pendiente de carga bajo demanda",
                                                "Diff pending on-demand load",
                                            ))
                                            .small()
                                            .color(pal.text_muted),
                                        );
                                    }
                                }
                            }
                            DiffLoadState::Binary => {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new(t(
                                            "[Archivo binario]",
                                            "[Binary file]",
                                        ))
                                        .small()
                                        .color(pal.text_muted),
                                    );
                                });
                                ui.add_space(4.0);
                            }
                            DiffLoadState::Empty => {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new(t(
                                            "Sin cambios textuales para mostrar.",
                                            "No textual changes to display.",
                                        ))
                                        .small()
                                        .color(pal.text_muted),
                                    );
                                });
                                ui.add_space(4.0);
                            }
                            DiffLoadState::TooLarge => {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.add_space(10.0);
                                    let lines_hint = if meta.estimated_lines > 0 {
                                        if i18n::is_es() {
                                            format!(
                                                "Diff grande (~{} líneas) omitido inicialmente para mantener la fluidez.",
                                                meta.estimated_lines
                                            )
                                        } else {
                                            format!(
                                                "Large diff (~{} lines) deferred to keep UI responsive.",
                                                meta.estimated_lines
                                            )
                                        }
                                    } else {
                                        t(
                                            "Archivo demasiado grande para cargar automáticamente.",
                                            "File too large to load automatically.",
                                        )
                                        .to_string()
                                    };
                                    ui.label(RichText::new(lines_hint).small().color(pal.warn_box_fg));
                                    if ui
                                        .small_button(t("Cargar diff completo", "Load full diff"))
                                        .clicked()
                                    {
                                        action = Some(DiffCardAction::LoadFullDiff {
                                            is_staged: meta.is_staged,
                                            path: meta.file_path.clone(),
                                        });
                                    }
                                });
                                ui.add_space(4.0);
                            }
                            DiffLoadState::Error(err) => {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "{}: {err}",
                                            t("Error al cargar diff", "Error loading diff")
                                        ))
                                        .small()
                                        .color(pal.error_fg),
                                    );
                                    if ui
                                        .small_button(t("Reintentar", "Retry"))
                                        .clicked()
                                    {
                                        action = Some(DiffCardAction::RetryLoadDiff {
                                            is_staged: meta.is_staged,
                                            path: meta.file_path.clone(),
                                        });
                                    }
                                });
                                ui.add_space(4.0);
                            }
                            DiffLoadState::Loaded => {
                                // Evicted from LRU cache while still expanded: require explicit
                                // reload instead of auto-thrashing visible cards.
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width().max(120.0), 28.0),
                                    egui::Sense::hover(),
                                );
                                let mut row_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(rect.shrink2(egui::vec2(10.0, 2.0)))
                                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                );
                                row_ui.label(
                                    RichText::new(t(
                                        "Diff liberado de la caché para mantener la memoria acotada.",
                                        "Diff evicted from cache to keep memory bounded.",
                                    ))
                                    .small()
                                    .color(pal.text_muted),
                                );
                                if row_ui
                                    .small_button(t("Recargar diff", "Reload diff"))
                                    .clicked()
                                {
                                    action = Some(DiffCardAction::RetryLoadDiff {
                                        is_staged: meta.is_staged,
                                        path: meta.file_path.clone(),
                                    });
                                }
                            }
                        }
                    }
                }
            });
        let _ = frame_resp;

        ui.add_space(8.0);
    }

    action
}

pub(crate) fn render_readonly_diff_body(
    ui: &mut egui::Ui,
    file: &FileDiff,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    opts: &DiffRenderOptions<'_>,
) {
    render_loaded_diff_body(
        ui,
        file,
        detect_language(&file.file_path),
        expanded_large_files,
        pal,
        opts,
        SearchHighlight {
            query: "",
            case_sensitive: false,
            whole_word: false,
        },
    );
}

fn render_loaded_diff_body(
    ui: &mut egui::Ui,
    file: &FileDiff,
    lang: SyntaxLang,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    opts: &DiffRenderOptions<'_>,
    search: SearchHighlight<'_>,
) {
    let (eff_left, eff_right) = if file.is_staged {
        ("HEAD", t("Preparado (Staged)", "Staged"))
    } else if file.status == "??" {
        (
            t("Archivo nuevo (no existía)", "New file (untracked)"),
            opts.right_title,
        )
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
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = 0.0;
                render_wrapped_unified_rows(
                    ui,
                    file,
                    lang,
                    total_w,
                    expanded_large_files,
                    pal,
                    search,
                );
            });
        } else {
            egui::ScrollArea::horizontal()
                .id_salt((
                    opts.scroll_salt_prefix,
                    "uni",
                    file.is_staged,
                    &file.file_path,
                ))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().interact_size.y = 0.0;
                    render_virtualized_unified_rows(
                        ui,
                        file,
                        lang,
                        total_w.max(240.0),
                        pal,
                        search,
                    );
                });
        }
    } else {
        let col_w = ((total_w - 8.0) * 0.5).max(160.0);

        let (heading_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_w, 18.0), egui::Sense::hover());
        for (offset, title) in [(8.0, eff_left), (col_w + 12.0, eff_right)] {
            let painter = ui.painter().with_clip_rect(heading_rect);
            painter.text(
                egui::pos2(heading_rect.left() + offset, heading_rect.center().y),
                egui::Align2::LEFT_CENTER,
                title,
                FontId::proportional(typography::META),
                pal.text_muted,
            );
        }

        if opts.word_wrap {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = 0.0;
                render_wrapped_rows(ui, file, lang, col_w, expanded_large_files, pal, search);
            });
        } else {
            egui::ScrollArea::horizontal()
                .id_salt((opts.scroll_salt_prefix, file.is_staged, &file.file_path))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().interact_size.y = 0.0;
                    render_virtualized_rows(ui, file, lang, col_w, pal, search);
                });
        }
    }
}

fn render_virtualized_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    lang: SyntaxLang,
    base_col_w: f32,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.sbs_len();
    if total_rows == 0 {
        return;
    }

    let char_w = ui.fonts(|f| f.glyph_width(&FontId::monospace(typography::CODE), '0'));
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

    for idx in first_row..last_row {
        let row = file.sbs_row(idx);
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
            paint_change_marker(painter, left_rect, row.left_type, pal);
        }
        if right_bg != Color32::TRANSPARENT {
            painter.rect_filled(right_rect, 0.0, right_bg);
            paint_change_marker(painter, right_rect, row.right_type, pal);
        }
        painter.vline(div_x, row_rect.y_range(), div_stroke);

        let inline_pair = (row.left_type == RowType::Del && row.right_type == RowType::Add)
            .then(|| compute_inline_segments_borrowed(row.left_text, row.right_text));

        render_virtual_cell(
            ui,
            left_rect,
            &mut num_buf,
            row.left_num,
            row.left_text,
            row.left_type,
            lang,
            left_fg,
            left_inline,
            inline_pair.as_ref().map(|(l, _)| l.as_slice()),
            search,
            pal,
        );
        render_virtual_cell(
            ui,
            right_rect,
            &mut num_buf,
            row.right_num,
            row.right_text,
            row.right_type,
            lang,
            right_fg,
            right_inline,
            inline_pair.as_ref().map(|(_, r)| r.as_slice()),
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
    lang: SyntaxLang,
    fg: Color32,
    inline_bg: Color32,
    parts: Option<&[DiffSegmentRef<'_>]>,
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
    lang: SyntaxLang,
    base_w: f32,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.unified_len();
    if total_rows == 0 {
        return;
    }

    let char_w = ui.fonts(|f| f.glyph_width(&FontId::monospace(typography::CODE), '0'));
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

    for idx in first_row..last_row {
        let row = file.unified_row(idx);
        let (row_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_row_w, ROW_HEIGHT), egui::Sense::hover());
        let (bg, fg, inline_bg) = row_colors(row.row_type, pal);
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(row_rect, 0.0, bg);
            paint_change_marker(ui.painter(), row_rect, row.row_type, pal);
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
        cell_ui.label(RichText::new(prefix_str).monospace().strong().color(fg));

        let job = build_cell_job(
            row.text,
            row.row_type,
            lang,
            fg,
            inline_bg,
            None,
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

fn estimate_wrapped_height(chars: usize, chars_per_line: usize, line_h: f32) -> f32 {
    let lines = chars.max(1).div_ceil(chars_per_line.max(1));
    (lines as f32 * line_h).max(line_h)
}

fn render_wrapped_unified_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    lang: SyntaxLang,
    row_w: f32,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.unified_len();
    let card_key = (file.is_staged, file.file_path.clone());
    let is_expanded = expanded_large_files.contains(&card_key);
    let limit = if is_expanded || total_rows <= MAX_WRAPPED_FILE_ROWS {
        total_rows
    } else {
        MAX_WRAPPED_FILE_ROWS
    };

    let code_font = FontId::monospace(typography::CODE);
    let num_font = FontId::monospace(11.5);
    let line_h = ui.fonts(|f| f.row_height(&code_font)).max(12.0);
    let char_w = ui.fonts(|f| f.glyph_width(&code_font, '0')).max(4.0);
    let num_char_w = ui.fonts(|f| f.glyph_width(&num_font, '0')).max(4.0);
    let text_w = (row_w - num_char_w * 11.0 - char_w - 16.0).max(40.0);
    let chars_per_line = ((text_w / char_w).floor() as usize).max(16);

    let start_y = ui.cursor().top();
    let clip = ui.clip_rect();
    let vis_min = clip.min.y - WRAP_OVERSCAN_PX;
    let vis_max = clip.max.y + WRAP_OVERSCAN_PX;
    let mut top_spacer = 0.0f32;
    let mut first = 0usize;
    let mut y = start_y;

    while first < limit {
        let text = file.unified_row(first).text;
        let char_count = if text.is_ascii() {
            text.len()
        } else {
            text.chars().count()
        };
        let est_h = estimate_wrapped_height(char_count, chars_per_line, line_h);
        if y + est_h < vis_min {
            top_spacer += est_h;
            y += est_h;
            first += 1;
        } else {
            break;
        }
    }

    if top_spacer > 0.0 {
        ui.allocate_space(egui::vec2(row_w, top_spacer));
    }

    let mut old_buf = [0u8; 16];
    let mut new_buf = [0u8; 16];
    let mut next_idx = first;

    while next_idx < limit && ui.cursor().top() <= vis_max {
        let row = file.unified_row(next_idx);
        render_wrapped_unified_row(
            ui,
            row_w,
            &mut old_buf,
            &mut new_buf,
            &row,
            lang,
            pal,
            search,
        );
        next_idx += 1;
    }

    if next_idx < limit {
        let mut bottom_spacer = 0.0f32;
        for idx in next_idx..limit {
            let text = file.unified_row(idx).text;
            let char_count = if text.is_ascii() {
                text.len()
            } else {
                text.chars().count()
            };
            bottom_spacer += estimate_wrapped_height(char_count, chars_per_line, line_h);
        }
        if bottom_spacer > 0.0 {
            ui.allocate_space(egui::vec2(row_w, bottom_spacer));
        }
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
    row: &UnifiedRowView<'_>,
    lang: SyntaxLang,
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
                row.text,
                row.row_type,
                lang,
                fg,
                inline_bg,
                None,
                search,
                pal,
            );
            ui.add(egui::Label::new(job).wrap());
        },
    );

    if let Some(idx) = bg_idx {
        let mut rect = resp.response.rect;
        rect.set_width(rect.width().max(row_w));
        ui.painter()
            .set(idx, egui::Shape::rect_filled(rect, 0.0, bg));
        paint_change_marker(ui.painter(), rect, row.row_type, pal);
    }
}

fn render_wrapped_rows(
    ui: &mut egui::Ui,
    file: &FileDiff,
    lang: SyntaxLang,
    col_w: f32,
    expanded_large_files: &mut HashSet<(bool, String)>,
    pal: &ThemePalette,
    search: SearchHighlight<'_>,
) {
    let total_rows = file.sbs_len();
    let card_key = (file.is_staged, file.file_path.clone());
    let is_expanded = expanded_large_files.contains(&card_key);
    let limit = if is_expanded || total_rows <= MAX_WRAPPED_FILE_ROWS {
        total_rows
    } else {
        MAX_WRAPPED_FILE_ROWS
    };

    let code_font = FontId::monospace(typography::CODE);
    let num_font = FontId::monospace(11.5);
    let line_h = ui.fonts(|f| f.row_height(&code_font)).max(12.0);
    let char_w = ui.fonts(|f| f.glyph_width(&code_font, '0')).max(4.0);
    let num_char_w = ui.fonts(|f| f.glyph_width(&num_font, '0')).max(4.0);
    let text_w = (col_w - num_char_w * 5.0 - 10.0).max(40.0);
    let chars_per_line = ((text_w / char_w).floor() as usize).max(12);

    let start_y = ui.cursor().top();
    let clip = ui.clip_rect();
    let vis_min = clip.min.y - WRAP_OVERSCAN_PX;
    let vis_max = clip.max.y + WRAP_OVERSCAN_PX;
    let mut top_spacer = 0.0f32;
    let mut first = 0usize;
    let mut y = start_y;

    while first < limit {
        let row = file.sbs_row(first);
        let left_chars = if row.left_text.is_ascii() {
            row.left_text.len()
        } else {
            row.left_text.chars().count()
        };
        let right_chars = if row.right_text.is_ascii() {
            row.right_text.len()
        } else {
            row.right_text.chars().count()
        };
        let est_h = estimate_wrapped_height(left_chars.max(right_chars), chars_per_line, line_h);
        if y + est_h < vis_min {
            top_spacer += est_h;
            y += est_h;
            first += 1;
        } else {
            break;
        }
    }

    if top_spacer > 0.0 {
        ui.allocate_space(egui::vec2(col_w * 2.0 + 4.0, top_spacer));
    }

    let mut num_buf = [0u8; 16];
    let mut next_idx = first;

    while next_idx < limit && ui.cursor().top() <= vis_max {
        let row = file.sbs_row(next_idx);
        let inline_pair = (row.left_type == RowType::Del && row.right_type == RowType::Add)
            .then(|| compute_inline_segments_borrowed(row.left_text, row.right_text));

        let result = ui.allocate_ui_with_layout(
            egui::vec2(col_w * 2.0 + 4.0, 0.0),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                render_wrapped_cell(
                    ui,
                    col_w,
                    &mut num_buf,
                    row.left_num,
                    row.left_text,
                    row.left_type,
                    lang,
                    inline_pair.as_ref().map(|(l, _)| l.as_slice()),
                    search,
                    pal,
                );
                render_wrapped_cell(
                    ui,
                    col_w,
                    &mut num_buf,
                    row.right_num,
                    row.right_text,
                    row.right_type,
                    lang,
                    inline_pair.as_ref().map(|(_, r)| r.as_slice()),
                    search,
                    pal,
                );
            },
        );
        let rect = result.response.rect;
        ui.painter().vline(
            rect.left() + col_w + 2.0,
            rect.y_range(),
            Stroke::new(1.0_f32, pal.divider),
        );
        next_idx += 1;
    }

    if next_idx < limit {
        let mut bottom_spacer = 0.0f32;
        for idx in next_idx..limit {
            let row = file.sbs_row(idx);
            let left_chars = if row.left_text.is_ascii() {
                row.left_text.len()
            } else {
                row.left_text.chars().count()
            };
            let right_chars = if row.right_text.is_ascii() {
                row.right_text.len()
            } else {
                row.right_text.chars().count()
            };
            bottom_spacer +=
                estimate_wrapped_height(left_chars.max(right_chars), chars_per_line, line_h);
        }
        if bottom_spacer > 0.0 {
            ui.allocate_space(egui::vec2(col_w * 2.0 + 4.0, bottom_spacer));
        }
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
    lang: SyntaxLang,
    parts: Option<&[DiffSegmentRef<'_>]>,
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
        ui.painter()
            .set(idx, egui::Shape::rect_filled(rect, 0.0, bg));
        paint_change_marker(ui.painter(), rect, row_type, pal);
    }
}

#[cfg(test)]
mod tests {
    use super::{estimate_wrapped_height, find_case_insensitive_ranges};

    #[test]
    fn estimate_wrapped_height_uses_real_line_height() {
        assert_eq!(estimate_wrapped_height(0, 40, 14.0), 14.0);
        assert_eq!(estimate_wrapped_height(40, 40, 14.0), 14.0);
        assert_eq!(estimate_wrapped_height(41, 40, 14.0), 28.0);
        assert_eq!(estimate_wrapped_height(120, 40, 14.5), 43.5);
    }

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
