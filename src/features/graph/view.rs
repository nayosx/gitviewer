use eframe::egui;
use eframe::egui::{Color32, Pos2, Rect, RichText, ScrollArea, Stroke, epaint::CubicBezierShape};

use crate::features::graph::layout::{BranchBookmark, GraphLayout, GraphRow, ParsedRef};
use crate::features::graph::{HoverMergeCandidate, HoverMergeDisplay, HoverMergeStatus};
use crate::git::{
    AutomaticMergeMode, GraphBranchScope, LogCommit, MergeAnalysis, MergeAnalysisKind,
    MergeBlocker, MergeExpected, MergeStrategy, ResetMode, expected_merge_result,
};
use crate::i18n::{self, t};
use crate::icons;
use crate::theme::ThemePalette;
use crate::ui::{self, tokens};

const ROW_HEIGHT: f32 = 28.0;
const LANE_SPACING: f32 = 16.0;
const LANE_LEFT_PAD: f32 = 12.0;
const HASH_COL_W: f32 = 66.0;
const AUTHOR_COL_W: f32 = 92.0;
const DATE_COL_W: f32 = 105.0;
const COL_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Projection {
    None,
    FastForward,
    MergeCommit,
    Squash,
}

fn projection(
    kind: MergeAnalysisKind,
    strategy: MergeStrategy,
    automatic: AutomaticMergeMode,
) -> Projection {
    match expected_merge_result(kind, strategy, automatic) {
        MergeExpected::FastForward => Projection::FastForward,
        MergeExpected::MergeCommit => Projection::MergeCommit,
        MergeExpected::Squash => Projection::Squash,
        MergeExpected::AlreadyMerged | MergeExpected::NotPossible | MergeExpected::Unknown => {
            Projection::None
        }
    }
}

fn dashed_segment(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32, phase: &mut f32) {
    let delta = to - from;
    let length = delta.length();
    if length <= f32::EPSILON {
        return;
    }
    let mut offset = 0.0;
    while offset < length {
        let position = *phase % 7.0;
        let drawing = position < 4.0;
        let remaining = if drawing {
            4.0 - position
        } else {
            7.0 - position
        };
        let step = remaining.min(length - offset).max(0.001);
        let end = (offset + step).min(length);
        if drawing {
            painter.line_segment(
                [
                    from + delta * (offset / length),
                    from + delta * (end / length),
                ],
                Stroke::new(1.5_f32, color),
            );
        }
        *phase += end - offset;
        offset = end;
    }
}

fn dashed_curve(painter: &egui::Painter, points: [Pos2; 4], color: Color32, phase: &mut f32) {
    let curve = CubicBezierShape::from_points_stroke(
        points,
        false,
        Color32::TRANSPARENT,
        Stroke::new(1.5_f32, color),
    );
    let mut previous = points[0];
    for step in 1..=12 {
        let next = curve.sample(step as f32 / 12.0);
        dashed_segment(painter, previous, next, color, phase);
        previous = next;
    }
}

/// Routes each projected parent through a temporary lane, turning only in
/// the endpoint's row so it does not suggest ancestry to intervening nodes.
fn projected_parent_path(
    painter: &egui::Painter,
    ghost: Pos2,
    node: Pos2,
    lane_x: f32,
    color: Color32,
) {
    let distance = node.y - ghost.y;
    if distance <= 0.0 {
        return;
    }
    let top_bend = (lane_x - ghost.x).abs().min(ROW_HEIGHT).min(distance / 3.0);
    let bottom_bend = (lane_x - node.x).abs().min(ROW_HEIGHT).min(distance / 3.0);
    let entry = Pos2::new(lane_x, ghost.y + top_bend);
    let exit = Pos2::new(lane_x, node.y - bottom_bend);
    let mut phase = 0.0;
    dashed_curve(
        painter,
        [
            ghost,
            Pos2::new(lane_x, ghost.y),
            Pos2::new(lane_x, ghost.y),
            entry,
        ],
        color,
        &mut phase,
    );
    dashed_segment(painter, entry, exit, color, &mut phase);
    dashed_curve(
        painter,
        [
            exit,
            Pos2::new(lane_x, node.y),
            Pos2::new(lane_x, node.y),
            node,
        ],
        color,
        &mut phase,
    );
    painter.circle_filled(ghost, 1.0, color);
    painter.circle_filled(node, 1.0, color);
}

/// The upper parent may use its own lane only if no visible node is in its way.
/// The lower parent always uses the outer temporary lane, independent of which
/// ref is the source or target. Both temporary lanes are reserved by the graph.
fn projected_parent_lanes(
    ghost: Pos2,
    source: Option<Pos2>,
    target: Option<Pos2>,
    source_first: bool,
    nodes: &[Pos2],
) -> (Option<f32>, Option<f32>) {
    let inner = ghost.x;
    let outer = ghost.x + LANE_SPACING;
    let upper_lane = |node: Pos2| {
        let occupied = nodes.iter().any(|other| {
            (other.x - node.x).abs() < 0.5 && other.y < node.y - 0.5 && other.y > ghost.y
        });
        if occupied { inner } else { node.x }
    };
    if source_first {
        (source.map(upper_lane), target.map(|_| outer))
    } else {
        (source.map(|_| outer), target.map(upper_lane))
    }
}

fn dashed_circle(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    const SEGMENTS: usize = 16;
    for segment in (0..SEGMENTS).step_by(2) {
        let a = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
        let b = std::f32::consts::TAU * (segment + 1) as f32 / SEGMENTS as f32;
        painter.line_segment(
            [
                center + egui::vec2(a.cos(), a.sin()) * radius,
                center + egui::vec2(b.cos(), b.sin()) * radius,
            ],
            Stroke::new(2.0_f32, color),
        );
    }
}

fn valid_branch_drop(source: &str, target: &str, target_is_remote: bool) -> bool {
    !target_is_remote && source != target
}

#[derive(Clone)]
struct BranchDragPayload {
    reference: String,
    name: String,
    project_id: i64,
}

pub(crate) fn update_drag_project(ctx: &egui::Context, project_id: Option<i64>) {
    let id = project_id.unwrap_or(-1);
    if egui::DragAndDrop::payload::<BranchDragPayload>(ctx)
        .is_some_and(|payload| payload.project_id != id)
    {
        egui::DragAndDrop::clear_payload(ctx);
    }
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("graph_drag_project"), id));
}

#[allow(clippy::too_many_arguments)]
fn branch_drag_response(
    ui: &egui::Ui,
    response: egui::Response,
    name: &str,
    is_remote: bool,
    is_head: bool,
    enable_context_menu: bool,
    _branch_color: Color32,
    pal: &ThemePalette,
    action: &mut Option<GraphViewAction>,
) -> egui::Response {
    let response = response.interact(egui::Sense::click_and_drag());
    let reference = if is_remote {
        format!("refs/remotes/{name}")
    } else {
        format!("refs/heads/{name}")
    };
    if let Some((source, target)) = ui
        .ctx()
        .data(|data| data.get_temp::<(String, String)>(egui::Id::new("merge_preview_refs")))
    {
        let color = if reference == source {
            Some(pal.success_fg)
        } else if reference == target {
            Some(pal.accent_blue)
        } else {
            None
        };
        if let Some(color) = color {
            ui.painter().rect_stroke(
                response.rect,
                tokens::CARD_RADIUS,
                Stroke::new(1.5_f32, color),
                egui::StrokeKind::Inside,
            );
        }
    }
    let project_id = ui
        .ctx()
        .data(|data| data.get_temp::<i64>(egui::Id::new("graph_drag_project")))
        .unwrap_or(-1);
    response.dnd_set_drag_payload(BranchDragPayload {
        reference: reference.clone(),
        name: name.to_owned(),
        project_id,
    });
    if response.dragged() {
        let bg = pal.graph_surface_bg;
        ui.painter().rect_filled(
            response.rect,
            4.0,
            Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 125),
        );
        ui.painter().rect_stroke(
            response.rect,
            4.0,
            Stroke::new(2.0_f32, pal.success_fg),
            egui::StrokeKind::Inside,
        );
    }
    let mut tooltip = t(
        "Arrastra esta rama sobre otra para previsualizar el merge",
        "Drag this branch onto another to preview the merge",
    );
    if let Some(payload) = response.dnd_hover_payload::<BranchDragPayload>() {
        let valid = valid_branch_drop(&payload.reference, &reference, is_remote);
        let candidate = HoverMergeCandidate {
            source: payload.reference.clone(),
            target: name.to_owned(),
            is_active: is_head,
        };
        if valid {
            ui.ctx().data_mut(|data| {
                data.insert_temp(egui::Id::new("merge_hover_candidate"), candidate.clone())
            });
        }
        let status = ui
            .ctx()
            .data(|data| data.get_temp::<HoverMergeDisplay>(egui::Id::new("merge_hover_display")))
            .filter(|display| display.candidate == candidate)
            .map(|display| display.status);
        tooltip = if !valid {
            t(
                "Destino inválido: elige otra rama local",
                "Invalid target: choose another local branch",
            )
        } else if is_head {
            t("Soltar para analizar el merge", "Drop to analyze the merge")
        } else {
            t(
                "El destino no está activo; debes cambiar de rama explícitamente",
                "The target is not active; switch branches explicitly",
            )
        };
        let border = if !valid {
            pal.error_fg
        } else {
            match status.as_ref() {
                Some(HoverMergeStatus::Ready(result)) if result.blocker.is_some() => pal.error_fg,
                Some(HoverMergeStatus::Ready(result))
                    if result.kind == MergeAnalysisKind::Conflicts =>
                {
                    pal.warn_box_fg
                }
                Some(HoverMergeStatus::Ready(result))
                    if matches!(
                        result.kind,
                        MergeAnalysisKind::Clean
                            | MergeAnalysisKind::FastForward
                            | MergeAnalysisKind::AlreadyMerged
                    ) =>
                {
                    pal.success_fg
                }
                _ => pal.accent_blue,
            }
        };
        ui.painter().rect_stroke(
            response.rect,
            4.0,
            Stroke::new(2.0_f32, border),
            egui::StrokeKind::Inside,
        );
        ui.ctx().set_cursor_icon(if valid {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::NotAllowed
        });
        if let Some(pointer) = ui.ctx().pointer_hover_pos() {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::new("merge_drag_target"),
            ));
            let status_text = match status {
                Some(HoverMergeStatus::Pending) => t("Pendiente de análisis", "Analysis pending"),
                Some(HoverMergeStatus::Analyzing) => t("Analizando", "Analyzing"),
                Some(HoverMergeStatus::Ready(result))
                    if result.blocker == Some(MergeBlocker::DirtyWorktree) =>
                {
                    t("Cambios locales pendientes", "Pending local changes")
                }
                Some(HoverMergeStatus::Ready(result))
                    if result.blocker == Some(MergeBlocker::OperationInProgress) =>
                {
                    t("Operación Git activa", "Git operation in progress")
                }
                Some(HoverMergeStatus::Ready(result))
                    if result.kind == MergeAnalysisKind::Conflicts && !is_head =>
                {
                    t(
                        "Posibles conflictos; requiere cambio de rama",
                        "Possible conflicts; branch switch required",
                    )
                }
                Some(HoverMergeStatus::Ready(result))
                    if result.kind == MergeAnalysisKind::Conflicts =>
                {
                    t("Posibles conflictos", "Possible conflicts")
                }
                Some(HoverMergeStatus::Ready(result))
                    if !is_head
                        && matches!(
                            result.kind,
                            MergeAnalysisKind::Clean | MergeAnalysisKind::FastForward
                        ) =>
                {
                    t(
                        "Sin conflictos previstos; requiere cambio de rama",
                        "No conflicts predicted; branch switch required",
                    )
                }
                Some(HoverMergeStatus::Ready(result))
                    if matches!(
                        result.kind,
                        MergeAnalysisKind::Clean | MergeAnalysisKind::FastForward
                    ) =>
                {
                    t("Sin conflictos previstos", "No conflicts predicted")
                }
                Some(HoverMergeStatus::Ready(result))
                    if result.kind == MergeAnalysisKind::AlreadyMerged =>
                {
                    t("Ya integrada", "Already merged")
                }
                Some(HoverMergeStatus::Unavailable) if !is_head => {
                    t("Requiere cambio de rama", "Branch switch required")
                }
                Some(HoverMergeStatus::Ready(_) | HoverMergeStatus::Unavailable) => {
                    t("Análisis no disponible", "Analysis unavailable")
                }
                None if !is_head && valid => t("Requiere cambio de rama", "Branch switch required"),
                None => t("Pendiente de análisis", "Analysis pending"),
            };
            let message = if valid {
                format!("{}: {name} ({status_text})", t("Fusionar en", "Merge into"))
            } else {
                t("Destino no permitido", "Invalid target").to_owned()
            };
            let galley = painter.layout_no_wrap(message, egui::FontId::proportional(12.0), border);
            let size = galley.size() + egui::vec2(12.0, 8.0);
            let screen = ui.ctx().screen_rect();
            let origin = egui::pos2(
                (pointer.x + 16.0).min((screen.right() - size.x).max(screen.left())),
                (pointer.y - size.y - 8.0).max(screen.top()),
            );
            let rect = Rect::from_min_size(origin, size);
            painter.rect_filled(rect, 5.0, pal.card_bg);
            painter.rect_stroke(
                rect,
                5.0,
                Stroke::new(1.0_f32, border),
                egui::StrokeKind::Inside,
            );
            painter.galley(origin + egui::vec2(6.0, 4.0), galley, border);
        }
    }
    if let Some(payload) = response.dnd_release_payload::<BranchDragPayload>()
        && valid_branch_drop(&payload.reference, &reference, is_remote)
    {
        ui.ctx().data_mut(|data| {
            data.remove::<HoverMergeCandidate>(egui::Id::new("merge_hover_candidate"))
        });
        *action = Some(GraphViewAction::MergeTo {
            source: payload.reference.clone(),
            target: name.to_owned(),
        });
    }
    if enable_context_menu && !is_head {
        response.context_menu(|ui| {
            if ui.button(t("Fusionar", "Merge")).clicked() {
                *action = Some(GraphViewAction::MergeRef(reference.clone()));
                ui.close_menu();
            }
        });
    }
    response
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::Grab)
}

fn draw_branch_drag_ghost(ctx: &egui::Context, pal: &ThemePalette) {
    let Some(payload) = egui::DragAndDrop::payload::<BranchDragPayload>(ctx) else {
        return;
    };
    let Some(pointer) = ctx.pointer_hover_pos() else {
        return;
    };
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("merge_drag_ghost"),
    ));
    let galley = painter.layout_no_wrap(
        format!("{} {}", icons::GIT_BRANCH, payload.name),
        egui::FontId::proportional(12.0),
        pal.success_fg,
    );
    let size = galley.size() + egui::vec2(16.0, 10.0);
    let screen = ctx.screen_rect();
    let origin = egui::pos2(
        (pointer.x + 15.0).min((screen.right() - size.x).max(screen.left())),
        (pointer.y + 16.0).min((screen.bottom() - size.y).max(screen.top())),
    );
    let rect = Rect::from_min_size(origin, size);
    let bg = pal.card_bg;
    painter.rect_filled(
        rect,
        5.0,
        Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 238),
    );
    painter.rect_stroke(
        rect,
        5.0,
        Stroke::new(1.0_f32, pal.success_fg),
        egui::StrokeKind::Inside,
    );
    painter.galley(origin + egui::vec2(8.0, 5.0), galley, pal.success_fg);
}

pub enum GraphViewAction {
    BackToChanges,
    ChangeScope(GraphBranchScope),
    Refresh,
    LoadMore,
    OpenCommitDetail(LogCommit),
    SwitchBranch(String),
    MergeRef(String),
    MergeTo {
        source: String,
        target: String,
    },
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

fn lane_x(origin_x: f32, col: usize) -> f32 {
    origin_x + LANE_LEFT_PAD + (col as f32) * LANE_SPACING
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle_lower.as_bytes();
        if nb.len() > hb.len() {
            return false;
        }
        return hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn commit_matches_query(c: &LogCommit, row: Option<&GraphRow>, q_lower: &str) -> bool {
    if contains_ignore_case(&c.subject, q_lower)
        || contains_ignore_case(&c.short_hash, q_lower)
        || contains_ignore_case(&c.full_hash, q_lower)
        || contains_ignore_case(&c.author_name, q_lower)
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
            if contains_ignore_case(name, q_lower) {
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
    hash_to_idx: &std::collections::HashMap<String, usize>,
    generation: u64,
    cached_filter_key: &mut (u64, String),
    cached_filtered_indices: &mut Vec<usize>,
    scope: &mut GraphBranchScope,
    search_query: &mut String,
    show_remote_bookmarks: &mut bool,
    selected_hash: &mut Option<String>,
    pending_scroll_hash: &mut Option<String>,
    has_more: bool,
    is_loading: bool,
    error: Option<&str>,
    preview: Option<(&MergeAnalysis, MergeStrategy)>,
    preview_active: bool,
    preview_refs: Option<(String, String)>,
    pal: &ThemePalette,
    git_action_busy: bool,
    compact_buttons: bool,
    render_account: impl FnOnce(&mut egui::Ui),
) -> Option<GraphViewAction> {
    ui.ctx().data_mut(|data| {
        data.remove::<HoverMergeCandidate>(egui::Id::new("merge_hover_candidate"));
        if let Some(refs) = preview_refs {
            data.insert_temp(egui::Id::new("merge_preview_refs"), refs);
        } else {
            data.remove::<(String, String)>(egui::Id::new("merge_preview_refs"));
        }
    });
    let mut action: Option<GraphViewAction> = None;
    let avail_w = ui.available_width();
    let compact = avail_w < 780.0;

    // 1. Toolbar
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
            action = Some(GraphViewAction::BackToChanges);
        }

        ui.separator();

        if ui::segmented(
            ui,
            scope,
            [
                GraphBranchScope::All,
                GraphBranchScope::LocalOnly,
                GraphBranchScope::CurrentOnly,
            ]
            .map(|scope| (scope, scope.label())),
        ) {
            action = Some(GraphViewAction::ChangeScope(*scope));
        }

        let filter_w = if compact { 110.0 } else { 140.0 };
        ui.add(
            ui::search_input(
                search_query,
                t(
                    "Filtrar rama, commit, autor o hash...",
                    "Filter branch, commit, author or hash...",
                ),
            )
            .id(egui::Id::new("branch_graph_search_input"))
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
                .small_button(format!(
                    "{} {}",
                    icons::GIT_BRANCH,
                    t("Ir a HEAD", "Jump to HEAD")
                ))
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
        render_account(ui);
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
            &mut action,
            preview.map(|(analysis, _)| analysis),
            pal,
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
        .and_then(|h| hash_to_idx.get(h).copied());
    let projected = preview.map_or(Projection::None, |(analysis, strategy)| {
        projection(analysis.kind, strategy, analysis.automatic_mode)
    });
    let show_ghost = matches!(projected, Projection::MergeCommit | Projection::Squash);
    let reserve_header = 26.0 + if show_ghost { ROW_HEIGHT } else { 0.0 };
    let reserve_pager = if has_more && !is_loading {
        tokens::BUTTON_HEIGHT + tokens::SM
    } else {
        0.0
    };
    let reserve_inspector = if selected_commit_idx.is_some() {
        if avail_w < 900.0 { 116.0 } else { 76.0 }
    } else {
        0.0
    };
    let scroll_max_h = (ui.available_height() - reserve_header - reserve_pager - reserve_inspector)
        .max(ROW_HEIGHT * 2.0);

    let q_raw = search_query.trim();
    let is_filtered = !q_raw.is_empty();
    if is_filtered && (cached_filter_key.0 != generation || cached_filter_key.1 != q_raw) {
        let q_lower = q_raw.to_lowercase();
        cached_filtered_indices.clear();
        for (idx, c) in commits.iter().enumerate() {
            if commit_matches_query(c, layout.rows.get(idx), &q_lower) {
                cached_filtered_indices.push(idx);
            }
        }
        *cached_filter_key = (generation, q_raw.to_string());
    }
    let visible_count = if is_filtered {
        cached_filtered_indices.len()
    } else {
        commits.len()
    };

    if visible_count == 0 {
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
            && let Some(vis_pos) = if is_filtered {
                cached_filtered_indices
                    .iter()
                    .position(|&idx| commits[idx].full_hash == target_hash)
            } else {
                hash_to_idx.get(&target_hash).copied()
            }
        {
            let target_y = ((vis_pos as f32) * ROW_HEIGHT - scroll_max_h * 0.35).max(0.0);
            scroll_area = scroll_area.vertical_scroll_offset(target_y);
        }

        let visible_lanes = layout.max_lanes.clamp(1, 14);
        let graph_col_w = if is_filtered {
            34.0
        } else {
            (visible_lanes as f32) * LANE_SPACING + 18.0
        } + if show_ghost { LANE_SPACING * 2.0 } else { 0.0 };
        let show_author = avail_w >= 680.0;
        let surface_bg = pal.graph_surface_bg;
        let row_hover_bg = ui.visuals().widgets.hovered.weak_bg_fill;
        let frame_border = pal.divider;

        egui::Frame::NONE
            .fill(surface_bg)
            .corner_radius(tokens::CARD_RADIUS)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;

                render_graph_column_header(ui, graph_col_w, show_author, pal, frame_border);
                let frame_clip = ui.clip_rect();
                let frame_painter = ui.painter().clone();

                // This is a transient drawing surface, not a commit or cached graph row.
                let ghost = if show_ghost {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), ROW_HEIGHT),
                        egui::Sense::hover(),
                    );
                    let columns = compute_graph_columns(rect, graph_col_w, show_author, 6.0);
                    let center = Pos2::new(
                        columns.graph_rect.right() - LANE_SPACING - 8.0,
                        rect.center().y,
                    );
                    let color = pal.merge_preview_color();
                    dashed_circle(ui.painter(), center, 6.5, color);
                    let mut label_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(columns.subject_rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    label_ui.set_clip_rect(ui.clip_rect().intersect(columns.subject_rect));
                    let title = if projected == Projection::Squash {
                        t("Commit squash proyectado", "Projected squash commit")
                    } else {
                        t("Commit de merge proyectado", "Projected merge commit")
                    };
                    let target = preview
                        .map(|(analysis, _)| analysis.target_ref.as_str())
                        .unwrap_or("");
                    label_ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("{title} · {target}"))
                                    .small()
                                    .strong()
                                    .color(color),
                            )
                            .truncate(),
                        )
                        .on_hover_text(t(
                            "Las conexiones solo se muestran cuando sus padres están visibles.",
                            "Connections are shown only when their parents are visible.",
                        ));
                    Some(center)
                } else {
                    None
                };

                scroll_area.show_rows(ui, ROW_HEIGHT, visible_count, |ui, row_range| {
                    ui.set_min_width(ui.available_width());
                    let mut source_pos = None;
                    let mut target_pos = None;
                    let mut projected_nodes = Vec::new();
                    for vis_idx in row_range {
                        let commit_idx = if is_filtered {
                            cached_filtered_indices[vis_idx]
                        } else {
                            vis_idx
                        };
                        let commit = &commits[commit_idx];
                        let row_layout = layout.rows.get(commit_idx);
                        let is_selected =
                            selected_hash.as_deref() == Some(commit.full_hash.as_str());

                        let row_rect = render_graph_row(
                            ui,
                            vis_idx,
                            commit,
                            row_layout,
                            graph_col_w,
                            is_filtered,
                            is_selected,
                            show_author,
                            surface_bg,
                            row_hover_bg,
                            pal,
                            git_action_busy,
                            selected_hash,
                            &mut action,
                        );
                        if let Some((analysis, _)) = preview {
                            let col = if is_filtered {
                                0
                            } else {
                                row_layout.map_or(0, |row| row.commit_col)
                            };
                            let pos = Pos2::new(lane_x(row_rect.left(), col), row_rect.center().y);
                            if show_ghost && ui.clip_rect().contains(pos) && col < visible_lanes {
                                projected_nodes.push(pos);
                            }
                            if commit.full_hash == analysis.source_oid && col < visible_lanes {
                                source_pos = Some(pos);
                            }
                            if commit.full_hash == analysis.target_oid && col < visible_lanes {
                                target_pos = Some(pos);
                            }
                            if commit.full_hash == analysis.source_oid {
                                ui.painter().circle_stroke(
                                    pos,
                                    7.0,
                                    Stroke::new(1.5_f32, pal.success_fg),
                                );
                            }
                            if commit.full_hash == analysis.target_oid {
                                ui.painter().circle_stroke(
                                    pos,
                                    9.0,
                                    Stroke::new(1.5_f32, pal.accent_blue),
                                );
                            }
                        }
                    }
                    if let Some((analysis, strategy)) = preview {
                        let kind = projection(analysis.kind, strategy, analysis.automatic_mode);
                        let mut clip = ui.clip_rect();
                        if let Some(center) = ghost {
                            clip.min.y = center.y.min(clip.min.y);
                        }
                        let painter = frame_painter.with_clip_rect(clip.intersect(frame_clip));
                        let color = pal.merge_preview_color();
                        if kind == Projection::FastForward {
                            if let Some(source) = source_pos {
                                dashed_circle(&painter, source, 10.0, color);
                            }
                        } else if let Some(ghost) = ghost {
                            let source_first = kind == Projection::MergeCommit
                                && match (
                                    hash_to_idx.get(&analysis.source_oid),
                                    hash_to_idx.get(&analysis.target_oid),
                                ) {
                                    (Some(source), Some(target)) => source < target,
                                    (Some(_), None) => false,
                                    (None, Some(_)) => true,
                                    (None, None) => false,
                                };
                            let (source_lane, target_lane) = projected_parent_lanes(
                                ghost,
                                source_pos.filter(|_| kind == Projection::MergeCommit),
                                target_pos,
                                source_first,
                                &projected_nodes,
                            );
                            if let (Some(target), Some(lane)) = (target_pos, target_lane) {
                                projected_parent_path(&painter, ghost, target, lane, color);
                            }
                            if let (Some(source), Some(lane)) = (source_pos, source_lane) {
                                projected_parent_path(&painter, ghost, source, lane, color);
                            }
                        }
                        if let Some(ghost) = ghost {
                            painter.circle_filled(ghost, 5.0, surface_bg);
                            dashed_circle(&painter, ghost, 6.5, color);
                        }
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
            preview_active,
            compact_buttons,
            &mut action,
        );
    }

    draw_branch_drag_ghost(ui.ctx(), pal);
    action
}

#[allow(clippy::too_many_arguments)]
fn render_bookmark_strip(
    ui: &mut egui::Ui,
    bookmarks: &[BranchBookmark],
    show_remote_bookmarks: &mut bool,
    selected_hash: &mut Option<String>,
    pending_scroll_hash: &mut Option<String>,
    action: &mut Option<GraphViewAction>,
    preview: Option<&MergeAnalysis>,
    pal: &ThemePalette,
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
        ui.label(
            RichText::new(t(
                "Arrastra una rama para previsualizar",
                "Drag a branch to preview",
            ))
            .small()
            .color(pal.text_muted),
        );

        for bm in bookmarks
            .iter()
            .filter(|b| !b.is_remote || *show_remote_bookmarks)
        {
            let is_active_target = selected_hash.as_deref() == Some(bm.commit_hash.as_str());
            let prefix = if bm.is_head {
                format!("{} ", icons::GIT_BRANCH)
            } else if bm.is_remote {
                format!("{} ", icons::LINK_EXTERNAL)
            } else {
                format!("{} ", icons::GIT_BRANCH)
            };

            let (bg_col, text_col) =
                pal.graph_bookmark_colors(bm.color_idx, bm.is_head, bm.is_remote, is_active_target);

            let btn = egui::Button::new(
                RichText::new(format!("{prefix}{}", bm.name))
                    .small()
                    .strong()
                    .color(text_col),
            )
            .fill(bg_col)
            .small();

            let response = ui.add(btn.sense(egui::Sense::click_and_drag()));
            if let Some(analysis) = preview {
                let reference = if bm.is_remote {
                    format!("refs/remotes/{}", bm.name)
                } else {
                    format!("refs/heads/{}", bm.name)
                };
                let color = if analysis.source_ref == reference || analysis.source_ref == bm.name {
                    Some(pal.success_fg)
                } else if !bm.is_remote && analysis.target_ref == bm.name {
                    Some(pal.accent_blue)
                } else {
                    None
                };
                if let Some(color) = color {
                    ui.painter().rect_stroke(
                        response.rect,
                        tokens::PILL_RADIUS,
                        Stroke::new(1.5_f32, color),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            if branch_drag_response(
                ui,
                response,
                &bm.name,
                bm.is_remote,
                bm.is_head,
                true,
                text_col,
                pal,
                action,
            )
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
    graph_ui.set_clip_rect(ui.clip_rect().intersect(cols.graph_rect));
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
    subj_ui.set_clip_rect(ui.clip_rect().intersect(cols.subject_rect));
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
    hash_ui.set_clip_rect(ui.clip_rect().intersect(cols.hash_rect));
    hash_ui.label(RichText::new("Hash").small().strong().color(pal.text_muted));

    if let Some(auth_rect) = cols.author_rect {
        let mut auth_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(auth_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        auth_ui.set_clip_rect(ui.clip_rect().intersect(auth_rect));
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
    date_ui.set_clip_rect(ui.clip_rect().intersect(cols.date_rect));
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
    row_index: usize,
    commit: &LogCommit,
    row_layout: Option<&GraphRow>,
    graph_col_w: f32,
    is_filtered: bool,
    is_selected: bool,
    show_author: bool,
    surface_bg: Color32,
    row_hover_bg: Color32,
    pal: &ThemePalette,
    git_action_busy: bool,
    selected_hash: &mut Option<String>,
    action: &mut Option<GraphViewAction>,
) -> Rect {
    let row_w = ui.available_width().max(240.0);
    let mut branches = row_layout
        .into_iter()
        .flat_map(|row| &row.parsed_refs)
        .filter_map(|reference| match reference {
            ParsedRef::HeadBranch(name) => Some((name.as_str(), false, true)),
            ParsedRef::LocalBranch(name) => Some((name.as_str(), false, false)),
            ParsedRef::RemoteBranch(name) => Some((name.as_str(), true, false)),
            ParsedRef::DetachedHead | ParsedRef::Tag(_) => None,
        });
    let first_branch = branches.next();
    let row_branch = if branches.next().is_none() {
        first_branch
    } else {
        None
    };
    let (row_rect, _) = ui.allocate_exact_size(egui::vec2(row_w, ROW_HEIGHT), egui::Sense::hover());
    let row_id = ui.make_persistent_id(("graph_commit_row", &commit.full_hash));
    let row_response = ui.interact(
        row_rect,
        row_id,
        if row_branch.is_some() {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::click()
        },
    );
    let mut row_resp = row_response.clone();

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
        let row_color = if row_index % 2 == 1 && pal.graph_row_alt_bg != Color32::TRANSPARENT {
            pal.graph_row_alt_bg
        } else {
            surface_bg
        };
        if row_color != surface_bg {
            painter.rect_filled(row_rect, 0.0, row_color);
        }
        row_color
    };

    // Draw graph lanes & commit node clipped strictly to cols.graph_rect
    let graph_painter = ui.painter_at(cols.graph_rect);
    let graph_origin_x = cols.graph_rect.min.x;
    let y_top = cols.graph_rect.min.y;
    let y_mid = cols.graph_rect.center().y;
    let y_bot = cols.graph_rect.max.y;

    let color_idx = row_layout.map(|r| r.commit_color).unwrap_or(0);
    let node_col = pal.graph_lane(color_idx);

    if is_filtered {
        let cx = graph_origin_x + LANE_LEFT_PAD;
        draw_commit_node(
            &graph_painter,
            Pos2::new(cx, y_mid),
            commit,
            node_col,
            row_bg,
        );
    } else if let Some(gr) = row_layout {
        // 1. Pass-through vertical lines
        for &(col, c_idx) in &gr.pass_through {
            let x = lane_x(graph_origin_x, col);
            graph_painter.line_segment(
                [Pos2::new(x, y_top), Pos2::new(x, y_bot)],
                Stroke::new(2.0_f32, pal.graph_lane(c_idx)),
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
                Stroke::new(2.0_f32, pal.graph_lane(c_idx)),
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
                Stroke::new(2.0_f32, pal.graph_lane(c_idx)),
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
        draw_commit_node(
            &graph_painter,
            Pos2::new(node_x, y_mid),
            commit,
            node_col,
            row_bg,
        );
    }

    // Subject & ref pills clipped inside cols.subject_rect
    let mut subj_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("graph_commit_refs", &commit.full_hash))
            .max_rect(cols.subject_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    subj_ui.set_clip_rect(ui.clip_rect().intersect(cols.subject_rect));
    subj_ui.spacing_mut().item_spacing.x = 5.0;
    if let Some(gr) = row_layout {
        for pr in &gr.parsed_refs {
            let pill = render_inline_ref_pill(&mut subj_ui, pr, node_col, pal, action);
            if !pill.secondary_clicked() {
                row_resp = row_resp.union(pill);
            }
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
    hash_ui.set_clip_rect(ui.clip_rect().intersect(cols.hash_rect));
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
        auth_ui.set_clip_rect(ui.clip_rect().intersect(auth_rect));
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
    date_ui.set_clip_rect(ui.clip_rect().intersect(cols.date_rect));
    date_ui.add(
        egui::Label::new(
            RichText::new(&commit.date_relative)
                .small()
                .color(pal.text_muted),
        )
        .truncate(),
    );

    // A whole row is draggable only when it identifies exactly one branch.
    if let Some((name, is_remote, is_head)) = row_branch {
        let drag_response = branch_drag_response(
            ui,
            row_response,
            name,
            is_remote,
            is_head,
            false,
            node_col,
            pal,
            action,
        );
        row_resp = row_resp.union(drag_response);
    }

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
            .button(format!(
                "{} {}",
                icons::DIFF,
                t("Ver detalle / diff", "View detail / diff")
            ))
            .clicked()
        {
            *action = Some(GraphViewAction::OpenCommitDetail(commit.clone()));
            ui.close_menu();
        }
        if let Some(gr) = row_layout {
            let mergeable_count = gr
                .parsed_refs
                .iter()
                .filter(|reference| {
                    matches!(
                        reference,
                        ParsedRef::LocalBranch(_) | ParsedRef::RemoteBranch(_)
                    )
                })
                .count();
            if mergeable_count == 1 {
                if ui
                    .add_enabled(!git_action_busy, egui::Button::new(t("Fusionar", "Merge")))
                    .clicked()
                {
                    if let Some(reference) =
                        gr.parsed_refs.iter().find_map(|reference| match reference {
                            ParsedRef::LocalBranch(name) => Some(format!("refs/heads/{name}")),
                            ParsedRef::RemoteBranch(name) => Some(format!("refs/remotes/{name}")),
                            _ => None,
                        })
                    {
                        *action = Some(GraphViewAction::MergeRef(reference));
                    }
                    ui.close_menu();
                }
            } else if mergeable_count > 1 {
                ui.add_enabled_ui(!git_action_busy, |ui| {
                    ui.menu_button(t("Fusionar", "Merge"), |ui| {
                        for reference in &gr.parsed_refs {
                            let (name, full_ref, kind) = match reference {
                                ParsedRef::LocalBranch(name) => {
                                    (name, format!("refs/heads/{name}"), t("Local", "Local"))
                                }
                                ParsedRef::RemoteBranch(name) => {
                                    (name, format!("refs/remotes/{name}"), t("Remota", "Remote"))
                                }
                                _ => continue,
                            };
                            if ui.button(format!("{name} · {kind}")).clicked() {
                                *action = Some(GraphViewAction::MergeRef(full_ref));
                                ui.close_menu();
                            }
                        }
                    });
                });
            }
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
                    }
                    ParsedRef::RemoteBranch(_)
                    | ParsedRef::HeadBranch(_)
                    | ParsedRef::DetachedHead => {}
                    ParsedRef::Tag(name) => {
                        if ui
                            .add_enabled(
                                !git_action_busy,
                                egui::Button::new(format!(
                                    "{} Push tag '{name}'",
                                    icons::CLOUD_UPLOAD
                                )),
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
            .button(format!("{} {}", icons::COPY, t("Copiar hash", "Copy hash")))
            .clicked()
        {
            *action = Some(GraphViewAction::CopyHash(commit.full_hash.clone()));
            ui.close_menu();
        }
    });
    row_rect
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
    action: &mut Option<GraphViewAction>,
) -> egui::Response {
    let (label, bg, fg) = match pr {
        ParsedRef::HeadBranch(name) => {
            let (bg, fg) = pal.graph_ref_colors(lane_col, true, false, false);
            (format!("{} {name}", icons::GIT_BRANCH), bg, fg)
        }
        ParsedRef::DetachedHead => ("HEAD".to_owned(), pal.warn_box_bg, pal.warn_box_fg),
        ParsedRef::LocalBranch(name) => {
            let (bg, fg) = pal.graph_ref_colors(lane_col, false, false, false);
            (name.clone(), bg, fg)
        }
        ParsedRef::RemoteBranch(name) => {
            let (bg, fg) = pal.graph_ref_colors(lane_col, false, true, false);
            (name.clone(), bg, fg)
        }
        ParsedRef::Tag(name) => (
            format!("{} {name}", icons::TAG),
            pal.warn_box_bg,
            pal.warn_box_fg,
        ),
    };
    let branch = match pr {
        ParsedRef::HeadBranch(name) => Some((name, false, true)),
        ParsedRef::LocalBranch(name) => Some((name, false, false)),
        ParsedRef::RemoteBranch(name) => Some((name, true, false)),
        ParsedRef::DetachedHead | ParsedRef::Tag(_) => None,
    };
    if let Some((name, is_remote, is_head)) = branch {
        // The frame response covers the entire pill, including its padding. Give
        // the interactive area a stable per-commit ID so virtualized rows can
        // move while a branch is being dragged.
        let pill = egui::Frame::NONE
            .fill(bg)
            .corner_radius(tokens::PILL_RADIUS)
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(label).small().color(fg)).truncate());
            });
        let id = ui.make_persistent_id(("graph_branch_ref", is_remote, is_head, name));
        let response = ui.interact(pill.response.rect, id, egui::Sense::click_and_drag());
        branch_drag_response(
            ui, response, name, is_remote, is_head, true, fg, pal, action,
        )
    } else {
        ui::badge(ui, label, bg, fg)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_selected_commit_inspector(
    ui: &mut egui::Ui,
    commit: &LogCommit,
    row_layout: Option<&GraphRow>,
    pal: &ThemePalette,
    git_action_busy: bool,
    preview_active: bool,
    compact_buttons: bool,
    action: &mut Option<GraphViewAction>,
) {
    egui::Frame::NONE
        .fill(pal.card_bg)
        .corner_radius(tokens::CARD_RADIUS)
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
                ui.label(ui::typography::section(&commit.subject));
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
                                        !git_action_busy && !preview_active,
                                        egui::Button::new(format!("Merge {name}")).small(),
                                    )
                                    .clicked()
                                {
                                        *action = Some(GraphViewAction::MergeRef(format!("refs/heads/{name}")));
                                }
                            }
                            ParsedRef::RemoteBranch(full_name) => {
                                if ui
                                    .add_enabled(
                                        !git_action_busy && !preview_active,
                                        egui::Button::new(format!("Merge {full_name}")).small(),
                                    )
                                    .clicked()
                                {
                                        *action = Some(GraphViewAction::MergeRef(format!("refs/remotes/{full_name}")));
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

#[cfg(test)]
mod projection_tests {
    use super::{
        BranchDragPayload, GraphRow, GraphViewAction, LANE_SPACING, ParsedRef, Projection,
        draw_branch_drag_ghost, projected_parent_lanes, projection, render_graph_row,
        render_inline_ref_pill, update_drag_project, valid_branch_drop,
    };
    use crate::git::{
        AutomaticMergeMode as A, LogCommit, MergeAnalysisKind as K, MergeStrategy as S,
    };
    use crate::persistence::ThemeMode;
    use crate::theme;
    use eframe::egui::{self, Event, PointerButton, Pos2, RawInput, Rect};

    #[test]
    fn projected_lanes_follow_node_order_and_avoid_intervening_commits() {
        let ghost = Pos2::new(100.0, 0.0);
        let upper = Pos2::new(20.0, 30.0);
        let lower = Pos2::new(40.0, 90.0);
        let intermediate = Pos2::new(40.0, 60.0);
        let nodes = [upper, intermediate, lower];

        assert_eq!(
            projected_parent_lanes(ghost, Some(upper), Some(lower), true, &nodes),
            (Some(upper.x), Some(ghost.x + LANE_SPACING))
        );
        assert_eq!(
            projected_parent_lanes(ghost, Some(lower), Some(upper), false, &nodes),
            (Some(ghost.x + LANE_SPACING), Some(upper.x))
        );
        let blocking = Pos2::new(upper.x, 15.0);
        assert_eq!(
            projected_parent_lanes(
                ghost,
                Some(upper),
                Some(lower),
                true,
                &[blocking, upper, lower]
            ),
            (Some(ghost.x), Some(ghost.x + LANE_SPACING))
        );
    }

    fn branch_pills_frame(
        ctx: &egui::Context,
        events: Vec<Event>,
    ) -> (Rect, Rect, Option<GraphViewAction>) {
        let pal = theme::palette(ThemeMode::Light);
        let mut source_rect = Rect::NOTHING;
        let mut target_rect = Rect::NOTHING;
        let mut action = None;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(480.0, 240.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for (hash, branch) in [
                    (
                        "source-commit",
                        ParsedRef::LocalBranch("feature".to_owned()),
                    ),
                    ("target-commit", ParsedRef::HeadBranch("main".to_owned())),
                ] {
                    // Match the graph: a clickable row contains its own ref UI.
                    let (row, _) =
                        ui.allocate_exact_size(egui::vec2(400.0, 28.0), egui::Sense::click());
                    let mut refs = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("graph_commit_refs", hash))
                            .max_rect(row)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    refs.set_clip_rect(ui.clip_rect().intersect(row));
                    let response = render_inline_ref_pill(
                        &mut refs,
                        &branch,
                        pal.graph_lane(0),
                        &pal,
                        &mut action,
                    );
                    if hash == "source-commit" {
                        source_rect = response.rect;
                    } else {
                        target_rect = response.rect;
                    }
                }
                draw_branch_drag_ghost(ctx, &pal);
            });
        });
        (source_rect, target_rect, action)
    }

    fn branch_rows_frame(
        ctx: &egui::Context,
        events: Vec<Event>,
    ) -> (Rect, Rect, Option<GraphViewAction>, Vec<(String, Rect)>) {
        let pal = theme::palette(ThemeMode::Light);
        let mut source_rect = Rect::NOTHING;
        let mut target_rect = Rect::NOTHING;
        let mut action = None;
        let mut selected = None;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(480.0, 240.0))),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for (index, (hash, branch)) in [
                    ("source", ParsedRef::LocalBranch("feature".to_owned())),
                    ("target", ParsedRef::HeadBranch("main".to_owned())),
                ]
                .into_iter()
                .enumerate()
                {
                    let commit = LogCommit {
                        full_hash: hash.to_owned(),
                        short_hash: hash.to_owned(),
                        subject: "Test".to_owned(),
                        body: String::new(),
                        author_name: String::new(),
                        author_email: String::new(),
                        date_relative: String::new(),
                        date_iso: String::new(),
                        refs: Vec::new(),
                        parents: Vec::new(),
                        is_head: index == 1,
                        is_merge: false,
                    };
                    let row = GraphRow {
                        parsed_refs: vec![branch],
                        ..GraphRow::default()
                    };
                    let rect = render_graph_row(
                        ui,
                        index,
                        &commit,
                        Some(&row),
                        48.0,
                        false,
                        false,
                        false,
                        pal.graph_surface_bg,
                        pal.card_bg,
                        &pal,
                        false,
                        &mut selected,
                        &mut action,
                    );
                    if index == 0 {
                        source_rect = rect;
                    } else {
                        target_rect = rect;
                    }
                }
            });
        });
        let texts = output
            .shapes
            .into_iter()
            .filter_map(|clipped| {
                if let egui::Shape::Text(text) = clipped.shape {
                    Some((
                        text.galley.job.text.clone(),
                        Rect::from_min_size(text.pos, text.galley.size()),
                    ))
                } else {
                    None
                }
            })
            .collect();
        (source_rect, target_rect, action, texts)
    }

    #[test]
    fn branch_context_menu_selects_the_source_reference_for_preview() {
        let ctx = egui::Context::default();
        let mut rect = Rect::NOTHING;
        let mut action = None;
        let mut frame = |events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(480.0, 240.0))),
                events,
                ..Default::default()
            };
            let mut texts = Vec::new();
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let pal = theme::palette(ThemeMode::Light);
                    rect = render_inline_ref_pill(
                        ui,
                        &ParsedRef::RemoteBranch("origin/feature".to_owned()),
                        pal.graph_lane(0),
                        &pal,
                        &mut action,
                    )
                    .rect;
                });
            });
            for clipped in output.shapes {
                if let egui::Shape::Text(text) = clipped.shape {
                    texts.push((
                        text.galley.job.text.clone(),
                        Rect::from_min_size(text.pos, text.galley.size()),
                    ));
                }
            }
            (rect, texts, action.take())
        };
        let (source, _, _) = frame(Vec::new());
        let pos = source.center();
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            Event::PointerMoved(pos),
            button(pos, PointerButton::Secondary, true),
        ]);
        frame(vec![button(pos, PointerButton::Secondary, false)]);
        let (_, texts, _) = frame(Vec::new());
        let menu_text = crate::i18n::t("Fusionar", "Merge");
        let menu = texts
            .iter()
            .find(|(text, _)| text == menu_text)
            .unwrap_or_else(|| panic!("merge menu entry: {texts:?}"))
            .1
            .center();
        frame(vec![
            Event::PointerMoved(menu),
            button(menu, PointerButton::Primary, true),
        ]);
        let (_, _, selected) = frame(vec![button(menu, PointerButton::Primary, false)]);
        assert!(
            matches!(selected, Some(GraphViewAction::MergeRef(reference)) if reference == "refs/remotes/origin/feature")
        );
    }

    #[test]
    fn graph_row_context_menu_selects_its_branch_for_preview() {
        let ctx = egui::Context::default();
        let (source, _, _, _) = branch_rows_frame(&ctx, Vec::new());
        let pos = Pos2::new(source.right() - 5.0, source.center().y);
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        branch_rows_frame(
            &ctx,
            vec![
                Event::PointerMoved(pos),
                button(pos, PointerButton::Secondary, true),
            ],
        );
        branch_rows_frame(&ctx, vec![button(pos, PointerButton::Secondary, false)]);
        let (_, _, _, texts) = branch_rows_frame(&ctx, Vec::new());
        let menu = texts
            .iter()
            .find(|(text, _)| text == crate::i18n::t("Fusionar", "Merge"))
            .unwrap_or_else(|| panic!("merge menu entry: {texts:?}"))
            .1
            .center();
        branch_rows_frame(
            &ctx,
            vec![
                Event::PointerMoved(menu),
                button(menu, PointerButton::Primary, true),
            ],
        );
        let (_, _, action, _) =
            branch_rows_frame(&ctx, vec![button(menu, PointerButton::Primary, false)]);
        assert!(
            matches!(action, Some(GraphViewAction::MergeRef(reference)) if reference == "refs/heads/feature")
        );
    }

    #[test]
    fn context_menu_uses_clicked_ref_when_multiple_commits_have_local_and_remote_refs() {
        let ctx = egui::Context::default();
        let mut selected_hash = Some("target".to_owned());
        let mut frame = |events: Vec<Event>| {
            let mut action = None;
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 300.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let pal = theme::palette(ThemeMode::Light);
                        for (index, (hash, refs)) in [
                            (
                                "source",
                                vec![
                                    ParsedRef::RemoteBranch("origin/feature/fix".into()),
                                    ParsedRef::LocalBranch("feature/fix".into()),
                                ],
                            ),
                            (
                                "target",
                                vec![
                                    ParsedRef::HeadBranch("feature/target".into()),
                                    ParsedRef::RemoteBranch("origin/feature/target".into()),
                                ],
                            ),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let commit = LogCommit {
                                full_hash: hash.into(),
                                short_hash: hash.into(),
                                subject: "Test".into(),
                                body: String::new(),
                                author_name: String::new(),
                                author_email: String::new(),
                                date_relative: String::new(),
                                date_iso: String::new(),
                                refs: Vec::new(),
                                parents: Vec::new(),
                                is_head: hash == "target",
                                is_merge: false,
                            };
                            let row = GraphRow {
                                parsed_refs: refs,
                                ..GraphRow::default()
                            };
                            render_graph_row(
                                ui,
                                index,
                                &commit,
                                Some(&row),
                                64.0,
                                false,
                                hash == "target",
                                false,
                                pal.graph_surface_bg,
                                pal.card_bg,
                                &pal,
                                false,
                                &mut selected_hash,
                                &mut action,
                            );
                        }
                    });
                },
            );
            let texts: Vec<_> = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.job.text.clone(),
                        Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => None,
                })
                .collect();
            (texts, action)
        };
        let (texts, _) = frame(Vec::new());
        let source = texts
            .iter()
            .find(|(text, _)| text == "feature/fix")
            .expect("source label")
            .1
            .center();
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            Event::PointerMoved(source),
            button(source, PointerButton::Secondary, true),
        ]);
        frame(vec![button(source, PointerButton::Secondary, false)]);
        let (texts, _) = frame(Vec::new());
        let menu = texts
            .iter()
            .find(|(text, _)| text == crate::i18n::t("Fusionar", "Merge"))
            .unwrap_or_else(|| panic!("merge menu entry: {texts:?}"))
            .1
            .center();
        frame(vec![
            Event::PointerMoved(menu),
            button(menu, PointerButton::Primary, true),
        ]);
        let (_, action) = frame(vec![button(menu, PointerButton::Primary, false)]);
        assert!(
            matches!(action, Some(GraphViewAction::MergeRef(reference)) if reference == "refs/heads/feature/fix")
        );

        for (choice, expected) in [
            (
                format!("feature/fix · {}", crate::i18n::t("Local", "Local")),
                "refs/heads/feature/fix",
            ),
            (
                format!(
                    "origin/feature/fix · {}",
                    crate::i18n::t("Remota", "Remote")
                ),
                "refs/remotes/origin/feature/fix",
            ),
        ] {
            let row_pos = Pos2::new(30.0, source.y);
            frame(vec![
                Event::PointerMoved(row_pos),
                button(row_pos, PointerButton::Secondary, true),
            ]);
            frame(vec![button(row_pos, PointerButton::Secondary, false)]);
            let (texts, _) = frame(Vec::new());
            let merge = texts
                .iter()
                .find(|(text, _)| text == crate::i18n::t("Fusionar", "Merge"))
                .unwrap_or_else(|| panic!("row merge menu entry: {texts:?}"))
                .1
                .center();
            frame(vec![Event::PointerMoved(merge)]);
            let (texts, _) = frame(Vec::new());
            let entry = texts
                .iter()
                .find(|(text, _)| text == &choice)
                .unwrap_or_else(|| panic!("reference submenu entry: {texts:?}"))
                .1
                .center();
            frame(vec![
                Event::PointerMoved(entry),
                button(entry, PointerButton::Primary, true),
            ]);
            let (_, action) = frame(vec![button(entry, PointerButton::Primary, false)]);
            assert!(
                matches!(action, Some(GraphViewAction::MergeRef(reference)) if reference == expected)
            );
        }
    }

    #[test]
    fn projections_respect_git_ancestry() {
        assert_eq!(
            projection(K::FastForward, S::Automatic, A::NoFastForward),
            Projection::MergeCommit
        );
        assert_eq!(
            projection(K::FastForward, S::Automatic, A::Unknown),
            Projection::None
        );
        assert_eq!(
            projection(K::FastForward, S::Automatic, A::FastForward),
            Projection::FastForward
        );
        assert_eq!(
            projection(K::FastForward, S::MergeCommit, A::FastForward),
            Projection::MergeCommit
        );
        assert_eq!(
            projection(K::Clean, S::Squash, A::FastForward),
            Projection::Squash
        );
        assert_eq!(
            projection(K::Clean, S::FastForwardOnly, A::FastForward),
            Projection::None
        );
        assert_eq!(
            projection(K::AlreadyMerged, S::MergeCommit, A::FastForward),
            Projection::None
        );
        assert_eq!(
            projection(K::Unknown, S::Automatic, A::FastForward),
            Projection::None
        );
    }

    #[test]
    fn branch_drop_requires_a_different_local_target() {
        assert!(valid_branch_drop(
            "refs/heads/feature",
            "refs/heads/main",
            false
        ));
        assert!(valid_branch_drop(
            "refs/remotes/origin/feature",
            "refs/heads/main",
            false
        ));
        assert!(!valid_branch_drop(
            "refs/heads/main",
            "refs/heads/main",
            false
        ));
        assert!(!valid_branch_drop(
            "refs/heads/feature",
            "refs/remotes/origin/main",
            true
        ));
    }

    #[test]
    fn dragging_the_padded_inline_pill_opens_preview_for_target_branch() {
        let ctx = egui::Context::default();
        let (source, target, _) = branch_pills_frame(&ctx, Vec::new());
        let start = Pos2::new(source.left() + 2.0, source.center().y);
        let destination = target.center();
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = branch_pills_frame(&ctx, vec![Event::PointerMoved(start), pointer(start, true)]);
        let _ = branch_pills_frame(
            &ctx,
            vec![Event::PointerMoved(start + egui::vec2(10.0, 0.0))],
        );
        let _ = branch_pills_frame(&ctx, vec![Event::PointerMoved(destination)]);
        let (_, _, action) = branch_pills_frame(&ctx, vec![pointer(destination, false)]);
        assert!(
            matches!(action, Some(GraphViewAction::MergeTo { source, target })
            if source == "refs/heads/feature" && target == "main")
        );
    }

    #[test]
    fn dragging_a_single_branch_row_opens_the_same_preview() {
        let ctx = egui::Context::default();
        let (source, target, _, _) = branch_rows_frame(&ctx, Vec::new());
        let start = Pos2::new(source.right() - 5.0, source.center().y);
        let end = Pos2::new(target.right() - 5.0, target.center().y);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = branch_rows_frame(&ctx, vec![Event::PointerMoved(start), button(start, true)]);
        let _ = branch_rows_frame(
            &ctx,
            vec![Event::PointerMoved(start - egui::vec2(10.0, 0.0))],
        );
        let _ = branch_rows_frame(&ctx, vec![Event::PointerMoved(end)]);
        let (_, _, action, _) = branch_rows_frame(&ctx, vec![button(end, false)]);
        assert!(
            matches!(action, Some(GraphViewAction::MergeTo { source, target })
            if source == "refs/heads/feature" && target == "main")
        );
    }

    #[test]
    fn drag_escape_and_project_change_discard_payload() {
        let ctx = egui::Context::default();
        egui::DragAndDrop::set_payload(
            &ctx,
            BranchDragPayload {
                reference: "refs/heads/feature".to_owned(),
                name: "feature".to_owned(),
                project_id: 1,
            },
        );
        update_drag_project(&ctx, Some(2));
        assert!(!egui::DragAndDrop::has_payload_of_type::<BranchDragPayload>(&ctx));

        let (source, _, _) = branch_pills_frame(&ctx, Vec::new());
        let start = source.center();
        let _ = branch_pills_frame(
            &ctx,
            vec![
                Event::PointerMoved(start),
                Event::PointerButton {
                    pos: start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = branch_pills_frame(
            &ctx,
            vec![Event::PointerMoved(start + egui::vec2(10.0, 0.0))],
        );
        assert!(egui::DragAndDrop::has_payload_of_type::<BranchDragPayload>(
            &ctx
        ));
        let (_, _, action) = branch_pills_frame(
            &ctx,
            vec![Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(action.is_none());
        assert!(!egui::DragAndDrop::has_payload_of_type::<BranchDragPayload>(&ctx));
    }
}
