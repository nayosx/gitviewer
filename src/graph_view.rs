use eframe::egui;
use eframe::egui::{Color32, Pos2, Rect, RichText, ScrollArea, Stroke, epaint::CubicBezierShape};

use crate::git::{GraphBranchScope, LogCommit, ResetMode};
use crate::graph_layout::{BranchBookmark, GraphLayout, GraphRow, ParsedRef};
use crate::i18n::{self, t};
use crate::icons;
use crate::theme::ThemePalette;

const ROW_HEIGHT: f32 = 28.0;
const LANE_SPACING: f32 = 16.0;
const LANE_LEFT_PAD: f32 = 12.0;
const HASH_COL_W: f32 = 66.0;
const AUTHOR_COL_W: f32 = 92.0;
const DATE_COL_W: f32 = 105.0;
const COL_GAP: f32 = 8.0;

pub enum GraphViewAction {
    BackToChanges,
    ChangeScope(GraphBranchScope),
    Refresh,
    LoadMore,
    OpenCommitDetail(LogCommit),
    SwitchBranch(String),
    MergeRef(String),
    CreateBranchAt {
        base_ref: String,
        suggested_name: String,
        track_remote: bool,
    },
    CreateTagAt {
        target_ref: String,
    },
    PushTag(String),
    DeleteTag(String),
    RollbackTo {
        commit: LogCommit,
        mode: ResetMode,
    },
    RevertCommit(LogCommit),
    CherryPickCommit(LogCommit),
    CopyHash(String),
}

pub fn lane_color(color_idx: usize, dark: bool) -> Color32 {
    const DARK_PALETTE: [Color32; 8] = [
        Color32::from_rgb(88, 166, 255),  // Blue
        Color32::from_rgb(63, 185, 80),   // Green
        Color32::from_rgb(210, 153, 34),  // Amber
        Color32::from_rgb(163, 113, 247), // Purple
        Color32::from_rgb(248, 81, 73),   // Coral/Red
        Color32::from_rgb(57, 197, 207),  // Cyan
        Color32::from_rgb(219, 97, 162),  // Magenta
        Color32::from_rgb(240, 136, 62),  // Orange
    ];
    const LIGHT_PALETTE: [Color32; 8] = [
        Color32::from_rgb(24, 102, 204),  // Blue
        Color32::from_rgb(26, 127, 55),   // Green
        Color32::from_rgb(166, 110, 0),   // Amber
        Color32::from_rgb(130, 80, 223),  // Purple
        Color32::from_rgb(207, 34, 46),   // Red
        Color32::from_rgb(18, 136, 152),  // Teal
        Color32::from_rgb(191, 57, 137),  // Magenta
        Color32::from_rgb(188, 76, 0),    // Orange
    ];
    let pal = if dark { &DARK_PALETTE } else { &LIGHT_PALETTE };
    pal[color_idx % pal.len()]
}

fn lane_x(origin_x: f32, col: usize) -> f32 {
    origin_x + LANE_LEFT_PAD + (col as f32) * LANE_SPACING
}

fn commit_matches_query(c: &LogCommit, row: Option<&GraphRow>, q_lower: &str) -> bool {
    if c.subject.to_lowercase().contains(q_lower)
        || c.short_hash.to_lowercase().contains(q_lower)
        || c.full_hash.to_lowercase().contains(q_lower)
        || c.author_name.to_lowercase().contains(q_lower)
    {
        return true;
    }
    if let Some(r) = row {
        for pr in &r.parsed_refs {
            let name = match pr {
                ParsedRef::HeadBranch(n)
                | ParsedRef::LocalBranch(n)
                | ParsedRef::RemoteBranch(n)
                | ParsedRef::Tag(n) => n.as_str(),
                ParsedRef::DetachedHead => "HEAD",
            };
            if name.to_lowercase().contains(q_lower) {
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub fn render_branch_graph(
    ui: &mut egui::Ui,
    commits: &[LogCommit],
    layout: &GraphLayout,
    scope: &mut GraphBranchScope,
    search_query: &mut String,
    show_remote_bookmarks: &mut bool,
    selected_hash: &mut Option<String>,
    pending_scroll_hash: &mut Option<String>,
    has_more: bool,
    is_loading: bool,
    error: Option<&str>,
    pal: &ThemePalette,
    is_dark: bool,
    git_action_busy: bool,
    compact_buttons: bool,
) -> Option<GraphViewAction> {
    let mut action: Option<GraphViewAction> = None;
    let avail_w = ui.available_width();
    let compact = avail_w < 780.0;

    // 1. Toolbar
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(format!(
                "{} {}",
                icons::CHEVRON_LEFT,
                t("Volver a cambios", "Back to changes")
            ))
            .clicked()
        {
            action = Some(GraphViewAction::BackToChanges);
        }

        ui.separator();

        for s in [
            GraphBranchScope::All,
            GraphBranchScope::LocalOnly,
            GraphBranchScope::CurrentOnly,
        ] {
            if ui.selectable_label(*scope == s, s.label()).clicked() && *scope != s {
                *scope = s;
                action = Some(GraphViewAction::ChangeScope(s));
            }
        }

        ui.separator();

        let filter_w = if compact { 150.0 } else { 230.0 };
        ui.add(
            egui::TextEdit::singleline(search_query)
                .id(egui::Id::new("branch_graph_search_input"))
                .hint_text(t(
                    "Filtrar rama, commit, autor o hash...",
                    "Filter branch, commit, author or hash...",
                ))
                .desired_width(filter_w),
        );
        if !search_query.is_empty()
            && ui
                .small_button(icons::CLOSE)
                .on_hover_text(t("Limpiar filtro", "Clear filter"))
                .clicked()
        {
            search_query.clear();
        }

        if let Some(head_c) = commits.iter().find(|c| c.is_head)
            && ui
                .small_button(format!("{} {}", icons::GIT_BRANCH, t("Ir a HEAD", "Jump to HEAD")))
                .on_hover_text(t(
                    "Centrar la vista en el commit actual (HEAD)",
                    "Scroll to the current commit (HEAD)",
                ))
                .clicked()
        {
            *selected_hash = Some(head_c.full_hash.clone());
            *pending_scroll_hash = Some(head_c.full_hash.clone());
        }

        if ui
            .add_enabled(!is_loading, egui::Button::new(icons::REFRESH).small())
            .on_hover_text(t("Recargar grafo de ramas", "Reload branch graph"))
            .clicked()
        {
            action = Some(GraphViewAction::Refresh);
        }

        if is_loading {
            ui.spinner();
            ui.label(
                RichText::new(t("Cargando grafo...", "Loading graph..."))
                    .small()
                    .color(pal.text_muted),
            );
        }
    });

    if let Some(err) = error {
        ui.colored_label(pal.error_fg, format!("Error: {err}"));
    }

    // 2. Interactive branch bookmark strip
    if !layout.bookmarks.is_empty() {
        ui.add_space(4.0);
        render_bookmark_strip(
            ui,
            &layout.bookmarks,
            show_remote_bookmarks,
            selected_hash,
            pending_scroll_hash,
            pal,
            is_dark,
        );
    }

    ui.separator();

    if commits.is_empty() && !is_loading {
        ui.add_space(16.0);
        ui.label(
            RichText::new(t(
                "No hay commits para mostrar en este repositorio.",
                "There are no commits to display in this repository.",
            ))
            .color(pal.text_muted),
        );
        return action;
    }

    // Reserve bottom space if an inspector bar will be rendered
    let selected_commit_idx = selected_hash
        .as_deref()
        .and_then(|h| commits.iter().position(|c| c.full_hash == h));
    let inspector_reserve = 24.0
        + if selected_commit_idx.is_some() {
            92.0
        } else {
            0.0
        };
    let scroll_max_h = (ui.available_height() - inspector_reserve).max(160.0);

    let q_trimmed = search_query.trim().to_lowercase();
    let is_filtered = !q_trimmed.is_empty();
    let visible_indices: Vec<usize> = if is_filtered {
        commits
            .iter()
            .enumerate()
            .filter_map(|(idx, c)| {
                commit_matches_query(c, layout.rows.get(idx), &q_trimmed).then_some(idx)
            })
            .collect()
    } else {
        (0..commits.len()).collect()
    };

    if visible_indices.is_empty() {
        ui.add_space(12.0);
        ui.label(
            RichText::new(t(
                "Ningún commit o rama coincide con el filtro.",
                "No commits or branches match the filter.",
            ))
            .color(pal.text_muted),
        );
    } else {
        let mut scroll_area = ScrollArea::vertical()
            .id_salt("branch_graph_scroll")
            .max_height(scroll_max_h)
            .auto_shrink([false, false]);

        if let Some(target_hash) = pending_scroll_hash.take()
            && let Some(vis_pos) = visible_indices
                .iter()
                .position(|&idx| commits[idx].full_hash == target_hash)
        {
            let target_y =
                ((vis_pos as f32) * ROW_HEIGHT - scroll_max_h * 0.35).max(0.0);
            scroll_area = scroll_area.vertical_scroll_offset(target_y);
        }

        let visible_lanes = layout.max_lanes.clamp(1, 14);
        let graph_col_w = if is_filtered {
            34.0
        } else {
            (visible_lanes as f32) * LANE_SPACING + 18.0
        };
        let show_author = avail_w >= 680.0;
        let surface_bg = pal.canvas_bg;
        let row_hover_bg = if is_dark {
            Color32::from_rgb(24, 30, 39)
        } else {
            Color32::from_rgb(243, 246, 250)
        };
        let frame_border = if is_dark {
            pal.divider
        } else {
            pal.card_border
        };

        egui::Frame::NONE
            .fill(surface_bg)
            .stroke(Stroke::new(1.0_f32, frame_border))
            .corner_radius(6.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;

                render_graph_column_header(ui, graph_col_w, show_author, pal, frame_border);

                let inner_max_h = (scroll_max_h - 6.0).max(140.0);
                scroll_area
                    .max_height(inner_max_h)
                    .show_rows(ui, ROW_HEIGHT, visible_indices.len(), |ui, row_range| {
                        ui.set_min_width(ui.available_width());
                        for vis_idx in row_range {
                            let commit_idx = visible_indices[vis_idx];
                            let commit = &commits[commit_idx];
                            let row_layout = layout.rows.get(commit_idx);
                            let is_selected =
                                selected_hash.as_deref() == Some(commit.full_hash.as_str());

                            render_graph_row(
                                ui,
                                commit,
                                row_layout,
                                graph_col_w,
                                is_filtered,
                                is_selected,
                                show_author,
                                surface_bg,
                                row_hover_bg,
                                pal,
                                is_dark,
                                git_action_busy,
                                selected_hash,
                                &mut action,
                            );
                        }
                    });
            });

        if has_more && !is_loading {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .button(t("Cargar más commits", "Load more commits"))
                    .clicked()
                {
                    action = Some(GraphViewAction::LoadMore);
                }
            });
        }
    }

    // 4. Bottom Inspector & Quick Actions Bar
    if let Some(sel_idx) = selected_commit_idx {
        let sel_commit = &commits[sel_idx];
        let sel_row = layout.rows.get(sel_idx);
        ui.add_space(4.0);
        render_selected_commit_inspector(
            ui,
            sel_commit,
            sel_row,
            pal,
            git_action_busy,
            compact_buttons,
            &mut action,
        );
    }

    action
}

fn render_bookmark_strip(
    ui: &mut egui::Ui,
    bookmarks: &[BranchBookmark],
    show_remote_bookmarks: &mut bool,
    selected_hash: &mut Option<String>,
    pending_scroll_hash: &mut Option<String>,
    pal: &ThemePalette,
    is_dark: bool,
) {
    let local_count = bookmarks.iter().filter(|b| !b.is_remote).count();
    let remote_count = bookmarks.iter().filter(|b| b.is_remote).count();

    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(if i18n::is_es() {
                format!("Ramas ({local_count}):")
            } else {
                format!("Branches ({local_count}):")
            })
            .small()
            .strong()
            .color(pal.text_muted),
        );

        for bm in bookmarks.iter().filter(|b| !b.is_remote || *show_remote_bookmarks) {
            let dot_col = lane_color(bm.color_idx, is_dark);
            let is_active_target = selected_hash.as_deref() == Some(bm.commit_hash.as_str());
            let prefix = if bm.is_head {
                format!("{} ★ ", icons::GIT_BRANCH)
            } else if bm.is_remote {
                format!("{} ", icons::LINK_EXTERNAL)
            } else {
                format!("{} ", icons::GIT_BRANCH)
            };

            let text_col = if bm.is_head {
                Color32::WHITE
            } else if bm.is_remote {
                pal.ref_fg
            } else {
                dot_col
            };
            let bg_col = if bm.is_head {
                Color32::from_rgb(31, 111, 235)
            } else if is_active_target {
                pal.card_selected_bg
            } else if bm.is_remote {
                pal.ref_remote_bg
            } else {
                pal.sub_box_bg
            };

            let btn = egui::Button::new(
                RichText::new(format!("{prefix}{}", bm.name))
                    .small()
                    .strong()
                    .color(text_col),
            )
            .fill(bg_col)
            .small();

            if ui
                .add(btn)
                .on_hover_text(t(
                    "Ir al commit actual de esta rama en el grafo",
                    "Jump to this branch's current commit in the graph",
                ))
                .clicked()
            {
                *selected_hash = Some(bm.commit_hash.clone());
                *pending_scroll_hash = Some(bm.commit_hash.clone());
            }
        }

        if remote_count > 0 {
            let toggle_lbl = if i18n::is_es() {
                format!("Remotas ({remote_count})")
            } else {
                format!("Remote ({remote_count})")
            };
            ui.selectable_label(*show_remote_bookmarks, RichText::new(toggle_lbl).small())
                .on_hover_text(t(
                    "Mostrar u ocultar accesos rápidos de ramas remotas",
                    "Show or hide remote branch bookmarks",
                ))
                .clicked()
                .then(|| {
                    *show_remote_bookmarks = !*show_remote_bookmarks;
                });
        }
    });
}

struct GraphColumns {
    graph_rect: Rect,
    subject_rect: Rect,
    hash_rect: Rect,
    author_rect: Option<Rect>,
    date_rect: Rect,
}

fn compute_graph_columns(
    row_rect: Rect,
    graph_col_w: f32,
    show_author: bool,
    right_pad: f32,
) -> GraphColumns {
    let top = row_rect.min.y;
    let bot = row_rect.max.y;
    let mut cursor_r = (row_rect.max.x - right_pad).max(row_rect.min.x + 120.0);

    let date_left = (cursor_r - DATE_COL_W).max(row_rect.min.x);
    let date_rect = Rect::from_min_max(Pos2::new(date_left, top), Pos2::new(cursor_r, bot));
    cursor_r = (date_left - COL_GAP).max(row_rect.min.x);

    let author_rect = if show_author {
        let auth_left = (cursor_r - AUTHOR_COL_W).max(row_rect.min.x);
        let r = Rect::from_min_max(Pos2::new(auth_left, top), Pos2::new(cursor_r, bot));
        cursor_r = (auth_left - COL_GAP).max(row_rect.min.x);
        Some(r)
    } else {
        None
    };

    let hash_left = (cursor_r - HASH_COL_W).max(row_rect.min.x);
    let hash_rect = Rect::from_min_max(Pos2::new(hash_left, top), Pos2::new(cursor_r, bot));

    let subject_right = (hash_left - COL_GAP).max(row_rect.min.x + 28.0);
    let max_graph_end = (subject_right - 80.0).max(row_rect.min.x + 28.0);
    let graph_end_x = (row_rect.min.x + graph_col_w).min(max_graph_end);

    let graph_rect = Rect::from_min_max(row_rect.min, Pos2::new(graph_end_x, bot));
    let subject_rect = Rect::from_min_max(
        Pos2::new(graph_end_x, top),
        Pos2::new(subject_right.max(graph_end_x), bot),
    );

    GraphColumns {
        graph_rect,
        subject_rect,
        hash_rect,
        author_rect,
        date_rect,
    }
}

fn render_graph_column_header(
    ui: &mut egui::Ui,
    graph_col_w: f32,
    show_author: bool,
    pal: &ThemePalette,
    border_col: Color32,
) {
    let hdr_h = 22.0;
    let total_w = ui.available_width().max(240.0);
    let (hdr_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, hdr_h), egui::Sense::hover());
    ui.painter().rect_filled(
        hdr_rect,
        egui::CornerRadius {
            nw: 6,
            ne: 6,
            sw: 0,
            se: 0,
        },
        pal.card_header_bg,
    );
    ui.painter().line_segment(
        [
            Pos2::new(hdr_rect.min.x, hdr_rect.max.y),
            Pos2::new(hdr_rect.max.x, hdr_rect.max.y),
        ],
        Stroke::new(1.0_f32, border_col),
    );
    let right_pad = 6.0 + ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_inner_margin;
    let cols = compute_graph_columns(hdr_rect, graph_col_w, show_author, right_pad);

    let mut graph_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.graph_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    graph_ui.set_clip_rect(cols.graph_rect);
    graph_ui.add_space(6.0);
    graph_ui.label(
        RichText::new(t("Grafo", "Graph"))
            .small()
            .strong()
            .color(pal.text_muted),
    );

    let mut subj_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.subject_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    subj_ui.set_clip_rect(cols.subject_rect);
    subj_ui.label(
        RichText::new("Commit")
            .small()
            .strong()
            .color(pal.text_muted),
    );

    let mut hash_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.hash_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    hash_ui.set_clip_rect(cols.hash_rect);
    hash_ui.label(
        RichText::new("Hash")
            .small()
            .strong()
            .color(pal.text_muted),
    );

    if let Some(auth_rect) = cols.author_rect {
        let mut auth_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(auth_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        auth_ui.set_clip_rect(auth_rect);
        auth_ui.label(
            RichText::new(t("Autor", "Author"))
                .small()
                .strong()
                .color(pal.text_muted),
        );
    }

    let mut date_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.date_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    date_ui.set_clip_rect(cols.date_rect);
    date_ui.label(
        RichText::new(t("Fecha", "Date"))
            .small()
            .strong()
            .color(pal.text_muted),
    );
}

#[allow(clippy::too_many_arguments)]
fn render_graph_row(
    ui: &mut egui::Ui,
    commit: &LogCommit,
    row_layout: Option<&GraphRow>,
    graph_col_w: f32,
    is_filtered: bool,
    is_selected: bool,
    show_author: bool,
    surface_bg: Color32,
    row_hover_bg: Color32,
    pal: &ThemePalette,
    is_dark: bool,
    git_action_busy: bool,
    selected_hash: &mut Option<String>,
    action: &mut Option<GraphViewAction>,
) {
    let row_w = ui.available_width().max(240.0);
    let (row_rect, row_resp) =
        ui.allocate_exact_size(egui::vec2(row_w, ROW_HEIGHT), egui::Sense::click());

    let cols = compute_graph_columns(row_rect, graph_col_w, show_author, 6.0);
    let painter = ui.painter_at(row_rect);

    let row_bg = if is_selected {
        painter.rect_filled(row_rect, 4.0, pal.card_selected_bg);
        painter.rect_stroke(
            row_rect,
            4.0,
            Stroke::new(1.0_f32, pal.card_selected_border),
            egui::StrokeKind::Inside,
        );
        pal.card_selected_bg
    } else if row_resp.hovered() {
        painter.rect_filled(row_rect, 4.0, row_hover_bg);
        row_hover_bg
    } else {
        surface_bg
    };

    // Draw graph lanes & commit node clipped strictly to cols.graph_rect
    let graph_painter = ui.painter_at(cols.graph_rect);
    let graph_origin_x = cols.graph_rect.min.x;
    let y_top = cols.graph_rect.min.y;
    let y_mid = cols.graph_rect.center().y;
    let y_bot = cols.graph_rect.max.y;

    let color_idx = row_layout.map(|r| r.commit_color).unwrap_or(0);
    let node_col = lane_color(color_idx, is_dark);

    if is_filtered {
        let cx = graph_origin_x + LANE_LEFT_PAD;
        draw_commit_node(&graph_painter, Pos2::new(cx, y_mid), commit, node_col, row_bg);
    } else if let Some(gr) = row_layout {
        // 1. Pass-through vertical lines
        for &(col, c_idx) in &gr.pass_through {
            let x = lane_x(graph_origin_x, col);
            graph_painter.line_segment(
                [Pos2::new(x, y_top), Pos2::new(x, y_bot)],
                Stroke::new(2.0_f32, lane_color(c_idx, is_dark)),
            );
        }

        // 2. Incoming curves converging onto this commit from above
        let node_x = lane_x(graph_origin_x, gr.commit_col);
        for &(from_col, c_idx) in &gr.incoming_curves {
            let fx = lane_x(graph_origin_x, from_col);
            let curve = CubicBezierShape::from_points_stroke(
                [
                    Pos2::new(fx, y_top),
                    Pos2::new(fx, y_mid),
                    Pos2::new(node_x, y_top),
                    Pos2::new(node_x, y_mid),
                ],
                false,
                Color32::TRANSPARENT,
                Stroke::new(2.0_f32, lane_color(c_idx, is_dark)),
            );
            graph_painter.add(curve);
        }

        // 3. Outgoing curves branching down to parents below
        for &(to_col, c_idx) in &gr.outgoing_curves {
            let tx = lane_x(graph_origin_x, to_col);
            let curve = CubicBezierShape::from_points_stroke(
                [
                    Pos2::new(node_x, y_mid),
                    Pos2::new(node_x, y_bot),
                    Pos2::new(tx, y_mid),
                    Pos2::new(tx, y_bot),
                ],
                false,
                Color32::TRANSPARENT,
                Stroke::new(2.0_f32, lane_color(c_idx, is_dark)),
            );
            graph_painter.add(curve);
        }

        // 4. Vertical stems connected directly to this node
        if gr.has_top_stem {
            graph_painter.line_segment(
                [Pos2::new(node_x, y_top), Pos2::new(node_x, y_mid)],
                Stroke::new(2.0_f32, node_col),
            );
        }
        if gr.has_bottom_stem {
            graph_painter.line_segment(
                [Pos2::new(node_x, y_mid), Pos2::new(node_x, y_bot)],
                Stroke::new(2.0_f32, node_col),
            );
        }

        // 5. Commit node marker on top
        draw_commit_node(&graph_painter, Pos2::new(node_x, y_mid), commit, node_col, row_bg);
    }

    // Subject & ref pills clipped inside cols.subject_rect
    let mut subj_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.subject_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    subj_ui.set_clip_rect(cols.subject_rect);
    subj_ui.spacing_mut().item_spacing.x = 5.0;
    if let Some(gr) = row_layout {
        for pr in &gr.parsed_refs {
            render_inline_ref_pill(&mut subj_ui, pr, node_col, pal);
        }
    }
    let subj_rt = if commit.is_head || is_selected {
        RichText::new(&commit.subject).strong()
    } else {
        RichText::new(&commit.subject)
    };
    subj_ui.add(egui::Label::new(subj_rt).truncate());

    // Hash pinned strictly inside cols.hash_rect
    let mut hash_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.hash_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    hash_ui.set_clip_rect(cols.hash_rect);
    hash_ui.add(
        egui::Label::new(
            RichText::new(&commit.short_hash)
                .small()
                .monospace()
                .color(pal.accent_blue),
        )
        .truncate(),
    );

    // Author pinned strictly inside cols.author_rect
    if let Some(auth_rect) = cols.author_rect {
        let mut auth_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(auth_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        auth_ui.set_clip_rect(auth_rect);
        auth_ui.add(
            egui::Label::new(
                RichText::new(&commit.author_name)
                    .small()
                    .color(pal.text_muted),
            )
            .truncate(),
        );
    }

    // Relative date pinned strictly inside cols.date_rect (right-aligned)
    let mut date_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cols.date_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    date_ui.set_clip_rect(cols.date_rect);
    date_ui.add(
        egui::Label::new(
            RichText::new(&commit.date_relative)
                .small()
                .color(pal.text_muted),
        )
        .truncate(),
    );

    // Interactions: click, double-click, hover tooltip, context menu
    if row_resp.clicked() {
        *selected_hash = Some(commit.full_hash.clone());
    }
    if row_resp.double_clicked() {
        *action = Some(GraphViewAction::OpenCommitDetail(commit.clone()));
    }

    let hover_msg = format!(
        "{} ({})\n{}\n{} · {}",
        commit.subject, commit.short_hash, commit.full_hash, commit.author_name, commit.date_iso
    );
    row_resp.clone().on_hover_text(hover_msg);

    row_resp.context_menu(|ui| {
        if ui
            .button(format!("{} {}", icons::DIFF, t("Ver detalle / diff", "View detail / diff")))
            .clicked()
        {
            *action = Some(GraphViewAction::OpenCommitDetail(commit.clone()));
            ui.close_menu();
        }
        if let Some(gr) = row_layout {
            for pr in &gr.parsed_refs {
                match pr {
                    ParsedRef::LocalBranch(name) => {
                        if ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(if i18n::is_es() {
                                    format!("Cambiar a '{name}'")
                                } else {
                                    format!("Switch to '{name}'")
                                }),
                            )
                            .clicked()
                        {
                            *action = Some(GraphViewAction::SwitchBranch(name.clone()));
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(format!("Merge '{name}'")),
                            )
                            .clicked()
                        {
                            *action = Some(GraphViewAction::MergeRef(name.clone()));
                            ui.close_menu();
                        }
                    }
                    ParsedRef::RemoteBranch(full_name) => {
                        if ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(format!("Merge '{full_name}'")),
                            )
                            .clicked()
                        {
                            *action = Some(GraphViewAction::MergeRef(full_name.clone()));
                            ui.close_menu();
                        }
                    }
                    ParsedRef::HeadBranch(_) | ParsedRef::DetachedHead => {}
                    ParsedRef::Tag(name) => {
                        if ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(if i18n::is_es() {
                                    format!("{} Push tag '{name}'", icons::CLOUD_UPLOAD)
                                } else {
                                    format!("{} Push tag '{name}'", icons::CLOUD_UPLOAD)
                                }),
                            )
                            .clicked()
                        {
                            *action = Some(GraphViewAction::PushTag(name.clone()));
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(if i18n::is_es() {
                                    format!("{} Eliminar tag '{name}'", icons::TRASH)
                                } else {
                                    format!("{} Delete tag '{name}'", icons::TRASH)
                                }),
                            )
                            .clicked()
                        {
                            *action = Some(GraphViewAction::DeleteTag(name.clone()));
                            ui.close_menu();
                        }
                    }
                }
            }
        }
        if ui
            .button(format!(
                "{} {}",
                icons::ADD,
                t("Nueva rama aquí", "New branch here")
            ))
            .clicked()
        {
            *action = Some(GraphViewAction::CreateBranchAt {
                base_ref: commit.short_hash.clone(),
                suggested_name: String::new(),
                track_remote: false,
            });
            ui.close_menu();
        }
        if ui
            .button(format!(
                "{} {}",
                icons::TAG,
                t("Nuevo tag aquí", "New tag here")
            ))
            .clicked()
        {
            *action = Some(GraphViewAction::CreateTagAt {
                target_ref: commit.short_hash.clone(),
            });
            ui.close_menu();
        }
        ui.separator();
        let can_rollback = !commit.is_head && !git_action_busy;
        let cp_resp = ui.add_enabled(
            can_rollback,
            egui::Button::new(format!("{} Cherry-pick", icons::GIT_COMMIT)),
        );
        if commit.is_head {
            cp_resp.on_disabled_hover_text(t(
                "Este commit ya es tu HEAD actual.",
                "This commit is already your current HEAD.",
            ));
        } else if cp_resp.clicked() {
            *action = Some(GraphViewAction::CherryPickCommit(commit.clone()));
            ui.close_menu();
        }
        if ui
            .add_enabled(
                !git_action_busy,
                egui::Button::new(format!(
                    "{} {}",
                    icons::HISTORY,
                    t("Revertir este commit", "Revert this commit")
                )),
            )
            .clicked()
        {
            *action = Some(GraphViewAction::RevertCommit(commit.clone()));
            ui.close_menu();
        }
        let rb_resp = ui.add_enabled(
            can_rollback,
            egui::Button::new(format!(
                "{} {}",
                icons::DISCARD,
                t("Rollback a este commit...", "Rollback to this commit...")
            )),
        );
        if commit.is_head {
            rb_resp.on_disabled_hover_text(t(
                "Este commit ya es tu HEAD actual.",
                "This commit is already your current HEAD.",
            ));
        } else if rb_resp.clicked() {
            *action = Some(GraphViewAction::RollbackTo {
                commit: commit.clone(),
                mode: ResetMode::Mixed,
            });
            ui.close_menu();
        }
        let hard_resp = ui.add_enabled(
            can_rollback,
            egui::Button::new(
                RichText::new(format!(
                    "{} {}",
                    icons::WARNING,
                    t("Hard Reset aquí...", "Hard Reset here...")
                ))
                .color(if can_rollback {
                    pal.error_fg
                } else {
                    pal.text_muted
                }),
            ),
        );
        if commit.is_head {
            hard_resp.on_disabled_hover_text(t(
                "Este commit ya es tu HEAD actual.",
                "This commit is already your current HEAD.",
            ));
        } else if hard_resp.clicked() {
            *action = Some(GraphViewAction::RollbackTo {
                commit: commit.clone(),
                mode: ResetMode::Hard,
            });
            ui.close_menu();
        }
        ui.separator();
        if ui
            .button(format!(
                "{} {}",
                icons::COPY,
                t("Copiar hash", "Copy hash")
            ))
            .clicked()
        {
            *action = Some(GraphViewAction::CopyHash(commit.full_hash.clone()));
            ui.close_menu();
        }
    });
}

fn draw_commit_node(
    painter: &egui::Painter,
    center: Pos2,
    commit: &LogCommit,
    node_col: Color32,
    inner_bg: Color32,
) {
    if commit.is_head {
        painter.circle_filled(center, 7.5, inner_bg);
        painter.circle_stroke(center, 7.5, Stroke::new(2.0_f32, node_col));
        painter.circle_filled(center, 3.8, node_col);
    } else if commit.is_merge {
        painter.circle_filled(center, 5.5, inner_bg);
        painter.circle_stroke(center, 5.5, Stroke::new(2.0_f32, node_col));
        painter.circle_filled(center, 2.2, node_col);
    } else {
        painter.circle_filled(center, 4.8, node_col);
        painter.circle_stroke(center, 5.2, Stroke::new(1.5_f32, inner_bg));
    }
}

fn render_inline_ref_pill(
    ui: &mut egui::Ui,
    pr: &ParsedRef,
    lane_col: Color32,
    pal: &ThemePalette,
) {
    match pr {
        ParsedRef::HeadBranch(name) => {
            ui.label(
                RichText::new(format!(" {} {name} ", icons::GIT_BRANCH))
                    .small()
                    .strong()
                    .color(Color32::WHITE)
                    .background_color(Color32::from_rgb(31, 111, 235)),
            );
        }
        ParsedRef::DetachedHead => {
            ui.label(
                RichText::new(" HEAD ")
                    .small()
                    .strong()
                    .color(pal.warn_box_fg)
                    .background_color(pal.warn_box_bg),
            );
        }
        ParsedRef::LocalBranch(name) => {
            ui.label(
                RichText::new(format!(" {name} "))
                    .small()
                    .strong()
                    .color(lane_col)
                    .background_color(pal.sub_box_bg),
            );
        }
        ParsedRef::RemoteBranch(name) => {
            ui.label(
                RichText::new(format!(" {name} "))
                    .small()
                    .color(pal.ref_fg)
                    .background_color(pal.ref_remote_bg),
            );
        }
        ParsedRef::Tag(name) => {
            ui.label(
                RichText::new(format!(" 🏷 {name} "))
                    .small()
                    .color(pal.warn_box_fg)
                    .background_color(pal.sub_box_bg),
            );
        }
    }
}

fn render_selected_commit_inspector(
    ui: &mut egui::Ui,
    commit: &LogCommit,
    row_layout: Option<&GraphRow>,
    pal: &ThemePalette,
    git_action_busy: bool,
    compact_buttons: bool,
    action: &mut Option<GraphViewAction>,
) {
    egui::Frame::NONE
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.0_f32, pal.divider))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(&commit.short_hash)
                        .monospace()
                        .strong()
                        .color(pal.accent_blue),
                );
                ui.strong(&commit.subject);
                ui.label(
                    RichText::new(format!(
                        "· {} · {}",
                        commit.author_name, commit.date_iso
                    ))
                    .small()
                    .color(pal.text_muted),
                );
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button(format!(
                        "{} {}",
                        icons::DIFF,
                        t("Ver detalle / diff", "View detail / diff")
                    ))
                    .clicked()
                {
                    *action = Some(GraphViewAction::OpenCommitDetail(commit.clone()));
                }

                if let Some(gr) = row_layout {
                    for pr in &gr.parsed_refs {
                        match pr {
                            ParsedRef::LocalBranch(name) => {
                                if ui
                                    .add_enabled(
                                        !git_action_busy,
                                        egui::Button::new(if i18n::is_es() {
                                            format!("Cambiar a {name}")
                                        } else {
                                            format!("Switch to {name}")
                                        })
                                        .small(),
                                    )
                                    .clicked()
                                {
                                    *action = Some(GraphViewAction::SwitchBranch(name.clone()));
                                }
                                if ui
                                    .add_enabled(
                                        !git_action_busy,
                                        egui::Button::new(format!("Merge {name}")).small(),
                                    )
                                    .clicked()
                                {
                                    *action = Some(GraphViewAction::MergeRef(name.clone()));
                                }
                            }
                            ParsedRef::RemoteBranch(full_name) => {
                                if ui
                                    .add_enabled(
                                        !git_action_busy,
                                        egui::Button::new(format!("Merge {full_name}")).small(),
                                    )
                                    .clicked()
                                {
                                    *action = Some(GraphViewAction::MergeRef(full_name.clone()));
                                }
                                let local_guess = full_name
                                    .split_once('/')
                                    .map(|(_, b)| b.to_string())
                                    .unwrap_or_else(|| full_name.clone());
                                if ui
                                    .small_button(t("Crear local", "Create local"))
                                    .on_hover_text(t(
                                        "Crear rama local siguiendo a esta rama remota",
                                        "Create a local branch tracking this remote branch",
                                    ))
                                    .clicked()
                                {
                                    *action = Some(GraphViewAction::CreateBranchAt {
                                        base_ref: full_name.clone(),
                                        suggested_name: local_guess,
                                        track_remote: true,
                                    });
                                }
                            }
                            ParsedRef::HeadBranch(_) | ParsedRef::DetachedHead => {}
                            ParsedRef::Tag(name) => {
                                let push_lbl = if compact_buttons {
                                    format!("{} {name}", icons::CLOUD_UPLOAD)
                                } else {
                                    format!("{} Push {name}", icons::CLOUD_UPLOAD)
                                };
                                if ui
                                    .add_enabled(
                                        !git_action_busy,
                                        egui::Button::new(push_lbl).small(),
                                    )
                                    .on_hover_text(if i18n::is_es() {
                                        format!("Subir tag '{name}' al remoto")
                                    } else {
                                        format!("Push tag '{name}' to remote")
                                    })
                                    .clicked()
                                {
                                    *action = Some(GraphViewAction::PushTag(name.clone()));
                                }
                                let del_lbl = if compact_buttons {
                                    format!("{} {name}", icons::TRASH)
                                } else {
                                    format!(
                                        "{} {}",
                                        icons::TRASH,
                                        if i18n::is_es() {
                                            format!("Eliminar {name}")
                                        } else {
                                            format!("Delete {name}")
                                        }
                                    )
                                };
                                if ui
                                    .add_enabled(
                                        !git_action_busy,
                                        egui::Button::new(del_lbl).small(),
                                    )
                                    .on_hover_text(if i18n::is_es() {
                                        format!("Eliminar tag '{name}'")
                                    } else {
                                        format!("Delete tag '{name}'")
                                    })
                                    .clicked()
                                {
                                    *action = Some(GraphViewAction::DeleteTag(name.clone()));
                                }
                            }
                        }
                    }
                }

                if ui
                    .small_button(format!(
                        "{} {}",
                        icons::ADD,
                        t("Nueva rama aquí", "New branch here")
                    ))
                    .clicked()
                {
                    *action = Some(GraphViewAction::CreateBranchAt {
                        base_ref: commit.short_hash.clone(),
                        suggested_name: String::new(),
                        track_remote: false,
                    });
                }

                let new_tag_lbl = if compact_buttons {
                    icons::TAG.to_string()
                } else {
                    format!("{} {}", icons::TAG, t("Nuevo tag aquí", "New tag here"))
                };
                if ui
                    .add_enabled(!git_action_busy, egui::Button::new(new_tag_lbl).small())
                    .on_hover_text(t(
                        "Crear un tag / versión en este commit",
                        "Create a tag / version on this commit",
                    ))
                    .clicked()
                {
                    *action = Some(GraphViewAction::CreateTagAt {
                        target_ref: commit.short_hash.clone(),
                    });
                }

                ui.separator();

                let can_rollback = !commit.is_head && !git_action_busy;
                let cp_btn = ui.add_enabled(
                    can_rollback,
                    egui::Button::new(format!("{} Cherry-pick", icons::GIT_COMMIT)).small(),
                );
                let cp_clicked = cp_btn.clicked();
                if commit.is_head {
                    cp_btn.on_disabled_hover_text(t(
                        "Este commit ya es tu HEAD actual.",
                        "This commit is already your current HEAD.",
                    ));
                } else {
                    cp_btn.on_hover_text(t(
                        "Aplicar los cambios de este commit sobre la rama activa (git cherry-pick)",
                        "Apply this commit's changes onto the active branch (git cherry-pick)",
                    ));
                }
                if cp_clicked {
                    *action = Some(GraphViewAction::CherryPickCommit(commit.clone()));
                }

                if ui
                    .add_enabled(
                        !git_action_busy,
                        egui::Button::new(format!(
                            "{} {}",
                            icons::HISTORY,
                            t("Revertir commit", "Revert commit")
                        ))
                        .small(),
                    )
                    .on_hover_text(t(
                        "Crea un nuevo commit inverso sin borrar historial (git revert)",
                        "Creates a new inverse commit without erasing history (git revert)",
                    ))
                    .clicked()
                {
                    *action = Some(GraphViewAction::RevertCommit(commit.clone()));
                }

                let rb_btn = ui.add_enabled(
                    can_rollback,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::DISCARD,
                        t("Rollback", "Rollback")
                    ))
                    .small(),
                );
                let rb_clicked = rb_btn.clicked();
                if commit.is_head {
                    rb_btn.on_disabled_hover_text(t(
                        "Este commit ya es tu HEAD actual.",
                        "This commit is already your current HEAD.",
                    ));
                } else {
                    rb_btn.on_hover_text(t(
                        "Mover la rama a este commit eligiendo modo (--soft / --mixed / --hard)",
                        "Move branch back to this commit choosing reset mode (--soft / --mixed / --hard)",
                    ));
                }
                if rb_clicked {
                    *action = Some(GraphViewAction::RollbackTo {
                        commit: commit.clone(),
                        mode: ResetMode::Mixed,
                    });
                }

                let hard_btn = ui.add_enabled(
                    can_rollback,
                    egui::Button::new(
                        RichText::new(format!(
                            "{} {}",
                            icons::WARNING,
                            t("Hard Reset", "Hard Reset")
                        ))
                        .color(if can_rollback {
                            pal.error_fg
                        } else {
                            pal.text_muted
                        }),
                    )
                    .small(),
                );
                let hard_clicked = hard_btn.clicked();
                if commit.is_head {
                    hard_btn.on_disabled_hover_text(t(
                        "Este commit ya es tu HEAD actual.",
                        "This commit is already your current HEAD.",
                    ));
                } else {
                    hard_btn.on_hover_text(t(
                        "Hacer git reset --hard a este commit (con confirmación y respaldo Stash opcional)",
                        "Run git reset --hard to this commit (with confirmation and optional Stash backup)",
                    ));
                }
                if hard_clicked {
                    *action = Some(GraphViewAction::RollbackTo {
                        commit: commit.clone(),
                        mode: ResetMode::Hard,
                    });
                }

                if ui
                    .small_button(format!(
                        "{} {}",
                        icons::COPY,
                        t("Copiar hash", "Copy hash")
                    ))
                    .clicked()
                {
                    *action = Some(GraphViewAction::CopyHash(commit.full_hash.clone()));
                }
            });
        });
}
