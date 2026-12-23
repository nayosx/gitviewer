#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod branch_modals;
mod db;
mod diff_parser;
mod diff_view;
mod git;
mod graph_layout;
mod graph_view;
mod history_modals;
mod i18n;
mod icons;
mod merge_parser;
mod merge_view;
mod search;
mod search_view;
mod settings_modal;
mod shortcuts_modal;
mod syntax;
mod theme;
mod ui;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use db::{
    AppLanguage, AppSettings, Database, DiffViewMode, EditorPreset, GitShortcutRecord,
    ProjectRecord, TerminalPreset, ThemeMode, ToastPosition, ToolbarDensity,
};
use diff_parser::{
    FileDiff, RowType, SideBySideRow, UnifiedRow, parse_side_by_side_diff, untracked_to_file_diffs,
};
use diff_view::{DiffCardAction, DiffRenderOptions};
use eframe::egui;
use eframe::egui::{Color32, RichText, ScrollArea, Stroke};
use git::{
    BranchCatalog, BranchSyncStatus, CherryPickOutcome, CommitDetails, DeleteModifyResolution,
    GraphBranchScope, LogCommit, MergeOperationKind, MergeOutcome, PullOutcome, RepoMergeState,
    ResetMode, StashEntry, TerminalCommandLaunchMode, WorkingDiff, WorkingFile,
};
use graph_layout::GraphLayout;
use graph_view::GraphViewAction;
use i18n::t;
use merge_parser::ParsedConflictFile;
use merge_view::MergeViewAction;
use search::{DiffLineFilter, MatchOrigin, SearchOptions, SearchScope, TextSearchResults};

const APP_NAME: &str = "GitViewerRust";
const APP_VERSION: &str = "1.16.19.2026";
#[cfg(target_os = "macos")]
const CMD_KEY: &str = "Cmd";
#[cfg(not(target_os = "macos"))]
const CMD_KEY: &str = "Ctrl";

fn file_manager_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Finder"
    }
    #[cfg(target_os = "windows")]
    {
        t("Explorador", "Explorer")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        t("Archivos", "Files")
    }
}
const PRESET_COLORS: [&str; 6] = [
    "#1f6feb", "#2ea043", "#d29922", "#db61a2", "#a371f7", "#f85149",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum StageFilter {
    All,
    Unstaged,
    Staged,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryModalTab {
    Log,
    Stashes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsModalTab {
    Ui,
    General,
    Tools,
}

struct CommitDetailState {
    commit: LogCommit,
    details: Option<CommitDetails>,
    diffs: Vec<FileDiff>,
    show_diff_preview: bool,
    collapsed: HashMap<(bool, String), bool>,
    expanded: HashSet<(bool, String)>,
    is_loading: bool,
    error: Option<String>,
}

struct RollbackConfirmState {
    commit: LogCommit,
    mode: ResetMode,
    stash_first: bool,
    on_remote: Vec<String>,
}

struct RevertConfirmState {
    commit: LogCommit,
    stash_first: bool,
}

struct CherryPickConfirmState {
    commit: LogCommit,
    stash_first: bool,
}

struct DiscardConfirmState {
    file_path: String,
    is_untracked: bool,
    stash_first: bool,
}

struct SwitchBranchConfirmState {
    target_branch: String,
    stash_first: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MainWorkspaceView {
    Changes,
    MergeConflicts,
    BranchGraph,
    TextSearch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BranchModalTab {
    Local,
    Remote,
    Tags,
    Origins,
}

struct MergeBranchConfirmState {
    source_ref: String,
    no_ff: bool,
}

struct FinishMergeModalState {
    operation: MergeOperationKind,
    commit_message: String,
}

struct PullConfirmState {
    rebase: bool,
}

struct PushConfirmState {
    set_upstream_remote: Option<String>,
    follow_tags: bool,
}

struct CreateTagModalState {
    name: String,
    target_ref: Option<String>,
    annotation: String,
    require_semver: bool,
    push_after_create: bool,
    remote_name: String,
}

struct DeleteTagModalState {
    tag_name: String,
    remote_name: Option<String>,
    also_delete_remote: bool,
}

enum PushTagConfirmState {
    Single {
        tag_name: String,
        remote_name: String,
    },
    All {
        remote_name: String,
        tag_count: usize,
    },
}

struct RemoteFormModalState {
    editing_name: Option<String>,
    name: String,
    fetch_url: String,
    custom_push_url: bool,
    push_url: String,
}

struct DeleteRemoteConfirmState {
    remote_name: String,
    fetch_url: String,
}

struct CreateBranchModalState {
    name: String,
    base_ref: Option<String>,
    track_remote: bool,
    switch_after_create: bool,
    stash_first: bool,
}

enum RenameBranchModalState {
    Local {
        old_name: String,
        new_name: String,
        upstream_remote: Option<(String, String)>,
        also_rename_remote: bool,
    },
    Remote {
        remote: String,
        old_branch: String,
        new_branch: String,
    },
}

enum DeleteBranchModalState {
    Local {
        branch: String,
        upstream_remote: Option<(String, String)>,
        force: bool,
        also_delete_remote: bool,
        unmerged_hint: bool,
    },
    Remote {
        remote: String,
        branch: String,
    },
}

struct BranchListResult {
    request_id: u64,
    project_id: i64,
    catalog: Result<BranchCatalog, String>,
}

struct GraphLoadResult {
    request_id: u64,
    project_id: i64,
    commits: Vec<LogCommit>,
    layout: GraphLayout,
    has_more: bool,
    error: Option<String>,
}

struct BranchActionResult {
    project_id: i64,
    success_toast: Option<String>,
    error: Option<String>,
    fallback_command: Option<String>,
    offer_force_delete: Option<(String, Option<(String, String)>, bool)>,
    refresh_repo: bool,
    refresh_branches: bool,
    open_conflict_resolver: bool,
    target_workspace_notice: bool,
}

#[derive(Clone, Debug)]
struct ProjectItem {
    record: ProjectRecord,
    exists_on_disk: bool,
    branch: Option<String>,
    changed_count: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortcutSortField {
    Title,
    Command,
}

#[derive(Clone, Debug)]
struct ShortcutFormModalState {
    editing_id: Option<i64>,
    title: String,
    description: String,
    command: String,
    error: Option<String>,
}

fn filter_and_sort_shortcuts<'a>(
    shortcuts: &'a [GitShortcutRecord],
    query: &str,
    sort_field: ShortcutSortField,
    ascending: bool,
) -> Vec<&'a GitShortcutRecord> {
    let q = query.trim().to_lowercase();
    let mut items: Vec<&'a GitShortcutRecord> = shortcuts
        .iter()
        .filter(|item| {
            if q.is_empty() {
                return true;
            }
            item.title.to_lowercase().contains(&q)
                || item.description.to_lowercase().contains(&q)
                || item.command.to_lowercase().contains(&q)
        })
        .collect();

    items.sort_by(|a, b| {
        let ord = match sort_field {
            ShortcutSortField::Title => a
                .title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.command.to_lowercase().cmp(&b.command.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id)),
            ShortcutSortField::Command => a
                .command
                .to_lowercase()
                .cmp(&b.command.to_lowercase())
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id)),
        };
        if ascending { ord } else { ord.reverse() }
    });

    items
}

#[derive(Clone, Debug)]
enum ProjectModalMode {
    Add {
        path: String,
        name: String,
        duplicate_name_warning: bool,
    },
    Edit(ProjectRecord),
}

struct RepoLoadResult {
    request_id: u64,
    project_id: i64,
    branch: String,
    branches: Vec<String>,
    files: Vec<WorkingFile>,
    file_diffs: Vec<FileDiff>,
    merge_state: RepoMergeState,
    sync_status: BranchSyncStatus,
    error: Option<String>,
}

struct GitActionResult {
    project_id: i64,
    success_toast: String,
    clear_commit_message: bool,
    refresh_history: bool,
    close_commit_detail: bool,
    error: Option<String>,
}

struct HistoryLoadResult {
    request_id: u64,
    project_id: i64,
    append: bool,
    commits: Vec<LogCommit>,
    has_more: bool,
    error: Option<String>,
}

struct CommitDetailResult {
    request_id: u64,
    project_id: i64,
    full_hash: String,
    details: Result<CommitDetails, String>,
    diffs: Vec<FileDiff>,
}

struct StashListResult {
    request_id: u64,
    project_id: i64,
    stashes: Result<Vec<StashEntry>, String>,
}

struct RepoSearchMessage {
    request_id: u64,
    project_id: i64,
    results: TextSearchResults,
}

struct GitDiffApp {
    db: Database,
    settings: AppSettings,
    projects: Vec<ProjectItem>,
    cached_duplicate_names: HashSet<String>,
    cached_unique_tags: Vec<String>,
    selected_project_id: Option<i64>,
    error: Option<String>,

    // Filters & UI state
    repo_search: String,
    selected_tag_filter: Option<String>,
    file_filter: String,
    status_filter: String,
    stage_filter: StageFilter,
    pending_focus_file_filter: bool,
    pending_scroll_to_file: Option<(bool, String)>,
    default_collapsed: bool,
    collapsed_files: HashMap<(bool, String), bool>,
    expanded_large_files: HashSet<(bool, String)>,
    visible_working_count: usize,

    // Hybrid text search (diff + repo git grep)
    text_search_query: String,
    text_search_options: SearchOptions,
    filter_diff_cards_by_search: bool,
    search_show_preview: bool,
    search_split_ratio: f32,
    search_preview_cache: Option<search::FilePreviewData>,
    pending_scroll_search_preview_line: Option<usize>,
    pending_focus_text_search: bool,
    pending_search_at: Option<Instant>,
    pending_save_search_exclude_at: Option<Instant>,
    is_searching_text: bool,
    search_request_counter: u64,
    active_search_request_id: Option<u64>,
    search_tx: Sender<RepoSearchMessage>,
    search_rx: Receiver<RepoSearchMessage>,
    text_search_results: TextSearchResults,
    diff_search_per_file_counts: HashMap<(bool, String), usize>,
    diff_generation: u64,
    cached_diff_counts_key: Option<(u64, String, bool, bool, DiffLineFilter, bool, String)>,
    collapsed_search_groups: HashSet<(bool, String)>,
    active_search_match_idx: Option<usize>,
    pending_scroll_search_panel: bool,

    // Staged & commit panel
    show_staged_panel: bool,
    commit_message: String,
    commit_amend: bool,

    // Modals & notifications
    show_files_dialog: bool,
    show_settings_dialog: bool,
    settings_tab: SettingsModalTab,

    draft_page_size: usize,
    draft_log_page_size: usize,
    draft_auto_refresh: bool,
    draft_show_staged_feature: bool,
    draft_enable_remote_branch_actions: bool,
    draft_remember_session: bool,
    draft_language: AppLanguage,
    draft_theme: ThemeMode,
    draft_custom_theme_id: String,
    settings_theme_before_preview: Option<(ThemeMode, String)>,
    available_custom_themes: Vec<theme::CustomThemeDef>,
    theme_loader_feedback: Option<(bool, String)>,
    draft_ui_scale_percent: u16,
    draft_diff_view_mode: DiffViewMode,
    draft_toolbar_density: ToolbarDensity,
    draft_search_file_preview: bool,
    draft_toast_position: ToastPosition,
    draft_toast_color: String,
    draft_editor_preset: EditorPreset,
    draft_editor_custom_name: String,
    draft_editor_custom_command: String,
    draft_editor_custom_args: String,
    editor_check_status: Option<(bool, String)>,
    draft_terminal_preset: TerminalPreset,
    draft_terminal_custom_command: String,
    draft_terminal_custom_args: String,
    terminal_check_status: Option<(bool, String)>,

    // History, rollback & stash modals
    show_history_modal: bool,
    history_tab: HistoryModalTab,
    history_search: String,
    log_commits: Vec<LogCommit>,
    log_has_more: bool,
    is_loading_log: bool,
    history_error: Option<String>,
    stashes: Vec<StashEntry>,
    is_loading_stashes: bool,
    stash_error: Option<String>,
    confirm_drop_stash: Option<StashEntry>,
    selected_commit_detail: Option<CommitDetailState>,
    confirm_rollback: Option<RollbackConfirmState>,
    confirm_revert: Option<RevertConfirmState>,
    confirm_cherry_pick: Option<CherryPickConfirmState>,
    show_stash_create_modal: bool,
    draft_stash_message: String,
    draft_stash_include_untracked: bool,
    confirm_discard_file: Option<DiscardConfirmState>,
    confirm_switch_branch: Option<SwitchBranchConfirmState>,

    // Branches modal (local & remote)
    show_branches_modal: bool,
    branch_modal_tab: BranchModalTab,
    branch_search: String,
    branch_catalog: BranchCatalog,
    is_loading_branches: bool,
    branch_error: Option<String>,
    branch_fallback_cmd: Option<String>,
    create_branch_modal: Option<CreateBranchModalState>,
    rename_branch_modal: Option<RenameBranchModalState>,
    delete_branch_modal: Option<DeleteBranchModalState>,
    create_tag_modal: Option<CreateTagModalState>,
    delete_tag_modal: Option<DeleteTagModalState>,
    confirm_push_tag: Option<PushTagConfirmState>,
    remote_form_modal: Option<RemoteFormModalState>,
    confirm_delete_remote: Option<DeleteRemoteConfirmState>,

    // Global Git shortcuts modal
    git_shortcuts: Vec<GitShortcutRecord>,
    show_shortcuts_modal: bool,
    shortcut_search: String,
    shortcut_sort_field: ShortcutSortField,
    shortcut_sort_asc: bool,
    shortcuts_error: Option<String>,
    shortcut_form_modal: Option<ShortcutFormModalState>,
    confirm_delete_shortcut: Option<GitShortcutRecord>,
    confirm_clear_shortcuts: bool,

    project_modal: Option<ProjectModalMode>,
    draft_alias: String,
    draft_tag: String,
    draft_color: String,
    confirm_delete_project: Option<ProjectRecord>,

    copied_path: String,
    copied_until: Option<Instant>,
    toast_message: Option<String>,
    toast_until: Option<Instant>,

    // Focus tracking & window geometry
    was_focused: bool,
    last_focus_refresh: Option<Instant>,
    pending_window_chrome_frames: u8,
    pending_startup_maximize: bool,
    startup_maximize_attempts: u8,
    splash_icon: Option<egui::TextureHandle>,
    splash_started_at: Instant,
    splash_fade_started_at: Option<Instant>,
    splash_done: bool,
    last_window_size: Option<[f32; 2]>,
    last_window_maximized: bool,

    // Working tree data
    local_branches: Vec<String>,
    working_files: Vec<WorkingFile>,
    working_file_diffs: Vec<FileDiff>,
    selected_stage_files: HashSet<String>,
    stage_selection_pending: bool,

    // Interactive merge & conflict resolver state
    active_view: MainWorkspaceView,
    merge_state: RepoMergeState,
    merge_files_cache: HashMap<String, ParsedConflictFile>,
    selected_conflict_file: Option<String>,
    active_conflict_idx: usize,
    pending_scroll_conflict: Option<usize>,
    expanded_conflict_contexts: HashSet<(String, usize)>,
    confirm_merge_branch: Option<MergeBranchConfirmState>,
    confirm_abort_merge: bool,
    confirm_finish_merge: Option<FinishMergeModalState>,

    // Remote push/pull sync state
    branch_sync: BranchSyncStatus,
    remote_sync_error: Option<String>,
    remote_sync_fallback_cmd: Option<String>,
    confirm_pull: Option<PullConfirmState>,
    confirm_push: Option<PushConfirmState>,

    // Background git loader & actions
    load_tx: Sender<RepoLoadResult>,
    load_rx: Receiver<RepoLoadResult>,
    next_load_request_id: u64,
    active_load_request_id: Option<u64>,
    is_loading_repo: bool,

    action_tx: Sender<GitActionResult>,
    action_rx: Receiver<GitActionResult>,
    is_running_git_action: bool,
    running_git_action_label: Option<String>,

    history_tx: Sender<HistoryLoadResult>,
    history_rx: Receiver<HistoryLoadResult>,
    next_history_req_id: u64,
    active_history_req_id: Option<u64>,

    detail_tx: Sender<CommitDetailResult>,
    detail_rx: Receiver<CommitDetailResult>,
    next_detail_req_id: u64,
    active_detail_req_id: Option<u64>,

    stash_tx: Sender<StashListResult>,
    stash_rx: Receiver<StashListResult>,
    next_stash_req_id: u64,
    active_stash_req_id: Option<u64>,

    branch_list_tx: Sender<BranchListResult>,
    branch_list_rx: Receiver<BranchListResult>,
    next_branch_list_req_id: u64,
    active_branch_list_req_id: Option<u64>,

    branch_action_tx: Sender<BranchActionResult>,
    branch_action_rx: Receiver<BranchActionResult>,

    // Visual branch graph view
    graph_tx: Sender<GraphLoadResult>,
    graph_rx: Receiver<GraphLoadResult>,
    next_graph_req_id: u64,
    active_graph_req_id: Option<u64>,
    graph_scope: GraphBranchScope,
    graph_search: String,
    graph_show_remote_bookmarks: bool,
    graph_commits: Vec<LogCommit>,
    graph_layout: GraphLayout,
    graph_limit: usize,
    graph_has_more: bool,
    is_loading_graph: bool,
    graph_error: Option<String>,
    selected_graph_hash: Option<String>,
    pending_scroll_graph_hash: Option<String>,
}

impl GitDiffApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        icons::install_fonts(&cc.egui_ctx);
        ui::install(&cc.egui_ctx);

        let (db, startup_error) = match Database::open() {
            Ok(db) => (db, None),
            Err(err) => (
                Database::open_in_memory().expect("No se pudo abrir SQLite en memoria"),
                Some(err),
            ),
        };
        let settings = db.load_settings();
        i18n::set_current_lang(settings.language.resolve());
        let available_custom_themes = theme::load_all_themes(&db::themes_dir());
        let initial_custom = if !settings.custom_theme_id.trim().is_empty() {
            available_custom_themes
                .iter()
                .find(|c| c.id == settings.custom_theme_id.trim())
                .cloned()
        } else {
            None
        };
        let effective_startup_theme = initial_custom
            .as_ref()
            .map(|c| c.base)
            .unwrap_or(settings.theme);
        theme::set_active_custom_theme(initial_custom);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        cc.egui_ctx.set_zoom_factor(
            db::normalize_ui_scale_percent(settings.ui_scale_percent) as f32 / 100.0,
        );
        theme::apply_theme(&cc.egui_ctx, effective_startup_theme);
        theme::apply_window_chrome(cc, effective_startup_theme);
        let page_size = settings.diff_page_size;
        let log_page_size = settings.log_page_size;
        let auto_refresh = settings.auto_refresh;
        let show_staged_feature = settings.show_staged_feature;
        let enable_remote_branch_actions = settings.enable_remote_branch_actions;
        let remember_session = settings.remember_session;
        let language_mode = settings.language;
        let theme_mode = settings.theme;
        let custom_theme_id = settings.custom_theme_id.clone();
        let ui_scale_percent = db::normalize_ui_scale_percent(settings.ui_scale_percent);
        let diff_view_mode = settings.diff_view_mode;
        let toolbar_density = settings.toolbar_density;
        let search_file_preview = settings.search_file_preview;
        let toast_position = settings.toast_position;
        let toast_color = settings.toast_color.clone();
        let saved_window_size = match (settings.window_width, settings.window_height) {
            (Some(w), Some(h)) => Some([w as f32, h as f32]),
            _ => None,
        };
        let saved_window_maximized = settings.window_maximized;
        let editor_preset = settings.editor_preset;
        let editor_custom_name = settings.editor_custom_name.clone();
        let editor_custom_command = settings.editor_custom_command.clone();
        let editor_custom_args = settings.editor_custom_args.clone();
        let terminal_preset = settings.terminal_preset;
        let terminal_custom_command = settings.terminal_custom_command.clone();
        let terminal_custom_args = settings.terminal_custom_args.clone();
        let initial_search_options = SearchOptions {
            exclude_patterns: settings.search_exclude_patterns.clone(),
            exclude_enabled: settings.search_exclude_enabled,
            ..Default::default()
        };
        let git_shortcuts = db.list_git_shortcuts();
        let splash_icon = load_splash_icon_texture(&cc.egui_ctx);

        let (load_tx, load_rx) = mpsc::channel();
        let (action_tx, action_rx) = mpsc::channel();
        let (history_tx, history_rx) = mpsc::channel();
        let (detail_tx, detail_rx) = mpsc::channel();
        let (stash_tx, stash_rx) = mpsc::channel();
        let (search_tx, search_rx) = mpsc::channel();
        let (branch_list_tx, branch_list_rx) = mpsc::channel();
        let (branch_action_tx, branch_action_rx) = mpsc::channel();
        let (graph_tx, graph_rx) = mpsc::channel();

        let mut app = Self {
            db,
            settings,
            projects: Vec::new(),
            cached_duplicate_names: HashSet::new(),
            cached_unique_tags: Vec::new(),
            selected_project_id: None,
            error: startup_error,
            repo_search: String::new(),
            selected_tag_filter: None,
            file_filter: String::new(),
            status_filter: "ALL".to_string(),
            stage_filter: StageFilter::All,
            pending_focus_file_filter: false,
            pending_scroll_to_file: None,
            default_collapsed: false,
            collapsed_files: HashMap::new(),
            expanded_large_files: HashSet::new(),
            visible_working_count: page_size,
            text_search_query: String::new(),
            text_search_options: initial_search_options,
            filter_diff_cards_by_search: false,
            search_show_preview: search_file_preview,
            search_split_ratio: 0.42,
            search_preview_cache: None,
            pending_scroll_search_preview_line: None,
            pending_focus_text_search: false,
            pending_search_at: None,
            pending_save_search_exclude_at: None,
            is_searching_text: false,
            search_request_counter: 0,
            active_search_request_id: None,
            search_tx,
            search_rx,
            text_search_results: TextSearchResults::default(),
            diff_search_per_file_counts: HashMap::new(),
            diff_generation: 0,
            cached_diff_counts_key: None,
            collapsed_search_groups: HashSet::new(),
            active_search_match_idx: None,
            pending_scroll_search_panel: false,
            show_staged_panel: false,
            commit_message: String::new(),
            commit_amend: false,
            show_files_dialog: false,
            show_settings_dialog: false,
            settings_tab: SettingsModalTab::Ui,
            draft_page_size: page_size,
            draft_log_page_size: log_page_size,
            draft_auto_refresh: auto_refresh,
            draft_show_staged_feature: show_staged_feature,
            draft_enable_remote_branch_actions: enable_remote_branch_actions,
            draft_remember_session: remember_session,
            draft_language: language_mode,
            draft_theme: theme_mode,
            draft_custom_theme_id: custom_theme_id,
            settings_theme_before_preview: None,
            available_custom_themes,
            theme_loader_feedback: None,
            draft_ui_scale_percent: ui_scale_percent,
            draft_diff_view_mode: diff_view_mode,
            draft_toolbar_density: toolbar_density,
            draft_search_file_preview: search_file_preview,
            draft_toast_position: toast_position,
            draft_toast_color: toast_color,
            draft_editor_preset: editor_preset,
            draft_editor_custom_name: editor_custom_name,
            draft_editor_custom_command: editor_custom_command,
            draft_editor_custom_args: editor_custom_args,
            editor_check_status: None,
            draft_terminal_preset: terminal_preset,
            draft_terminal_custom_command: terminal_custom_command,
            draft_terminal_custom_args: terminal_custom_args,
            terminal_check_status: None,
            show_history_modal: false,
            history_tab: HistoryModalTab::Log,
            history_search: String::new(),
            log_commits: Vec::new(),
            log_has_more: false,
            is_loading_log: false,
            history_error: None,
            stashes: Vec::new(),
            is_loading_stashes: false,
            stash_error: None,
            confirm_drop_stash: None,
            selected_commit_detail: None,
            confirm_rollback: None,
            confirm_revert: None,
            confirm_cherry_pick: None,
            show_stash_create_modal: false,
            draft_stash_message: String::new(),
            draft_stash_include_untracked: true,
            confirm_discard_file: None,
            confirm_switch_branch: None,
            show_branches_modal: false,
            branch_modal_tab: BranchModalTab::Local,
            branch_search: String::new(),
            branch_catalog: BranchCatalog::default(),
            is_loading_branches: false,
            branch_error: None,
            branch_fallback_cmd: None,
            create_branch_modal: None,
            rename_branch_modal: None,
            delete_branch_modal: None,
            create_tag_modal: None,
            delete_tag_modal: None,
            confirm_push_tag: None,
            remote_form_modal: None,
            confirm_delete_remote: None,
            git_shortcuts,
            show_shortcuts_modal: false,
            shortcut_search: String::new(),
            shortcut_sort_field: ShortcutSortField::Title,
            shortcut_sort_asc: true,
            shortcuts_error: None,
            shortcut_form_modal: None,
            confirm_delete_shortcut: None,
            confirm_clear_shortcuts: false,
            project_modal: None,
            draft_alias: String::new(),
            draft_tag: String::new(),
            draft_color: String::new(),
            confirm_delete_project: None,
            copied_path: String::new(),
            copied_until: None,
            toast_message: None,
            toast_until: None,
            was_focused: true,
            last_focus_refresh: None,
            pending_window_chrome_frames: 2,
            pending_startup_maximize: true,
            startup_maximize_attempts: 0,
            splash_icon,
            splash_started_at: Instant::now(),
            splash_fade_started_at: None,
            splash_done: false,
            last_window_size: saved_window_size,
            last_window_maximized: saved_window_maximized,
            local_branches: Vec::new(),
            working_files: Vec::new(),
            working_file_diffs: Vec::new(),
            selected_stage_files: HashSet::new(),
            stage_selection_pending: false,
            active_view: MainWorkspaceView::Changes,
            merge_state: RepoMergeState::default(),
            merge_files_cache: HashMap::new(),
            selected_conflict_file: None,
            active_conflict_idx: 0,
            pending_scroll_conflict: None,
            expanded_conflict_contexts: HashSet::new(),
            confirm_merge_branch: None,
            confirm_abort_merge: false,
            confirm_finish_merge: None,
            branch_sync: BranchSyncStatus::default(),
            remote_sync_error: None,
            remote_sync_fallback_cmd: None,
            confirm_pull: None,
            confirm_push: None,
            load_tx,
            load_rx,
            next_load_request_id: 0,
            active_load_request_id: None,
            is_loading_repo: false,
            action_tx,
            action_rx,
            is_running_git_action: false,
            running_git_action_label: None,
            history_tx,
            history_rx,
            next_history_req_id: 0,
            active_history_req_id: None,
            detail_tx,
            detail_rx,
            next_detail_req_id: 0,
            active_detail_req_id: None,
            stash_tx,
            stash_rx,
            next_stash_req_id: 0,
            active_stash_req_id: None,
            branch_list_tx,
            branch_list_rx,
            next_branch_list_req_id: 0,
            active_branch_list_req_id: None,
            branch_action_tx,
            branch_action_rx,
            graph_tx,
            graph_rx,
            next_graph_req_id: 0,
            active_graph_req_id: None,
            graph_scope: GraphBranchScope::All,
            graph_search: String::new(),
            graph_show_remote_bookmarks: false,
            graph_commits: Vec::new(),
            graph_layout: GraphLayout::default(),
            graph_limit: 120,
            graph_has_more: false,
            is_loading_graph: false,
            graph_error: None,
            selected_graph_hash: None,
            pending_scroll_graph_hash: None,
        };

        app.reload_projects();
        app.restore_last_session(Some(&cc.egui_ctx));
        app
    }

    fn selected_project(&self) -> Option<&ProjectItem> {
        let id = self.selected_project_id?;
        self.projects.iter().find(|p| p.record.id == id)
    }

    fn show_toast(&mut self, message: impl Into<String>) {
        let msg = message.into();
        let extra_ms = (msg.chars().count() as u64).saturating_sub(40) * 35;
        let duration_ms = (2400 + extra_ms).clamp(2400, 5000);
        self.toast_message = Some(msg);
        self.toast_until = Some(Instant::now() + Duration::from_millis(duration_ms));
    }

    fn apply_ui_scale(&self, ctx: &egui::Context) {
        let norm = db::normalize_ui_scale_percent(self.settings.ui_scale_percent);
        ctx.set_zoom_factor(norm as f32 / 100.0);
    }

    fn set_ui_scale_percent(&mut self, ctx: &egui::Context, percent: u16, show_toast: bool) {
        let norm = db::normalize_ui_scale_percent(percent);
        self.settings.ui_scale_percent = norm;
        self.draft_ui_scale_percent = norm;
        self.apply_ui_scale(ctx);
        if let Err(e) = self.db.set_setting("ui_scale_percent", &norm.to_string()) {
            self.error = Some(e);
        }
        ctx.request_repaint();
        if show_toast {
            self.show_toast(if i18n::is_es() {
                format!("Escala de interfaz: {norm}%")
            } else {
                format!("UI scale: {norm}%")
            });
        }
    }

    fn toggle_sidebar_collapsed(&mut self) {
        self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
        if let Err(e) = self.db.set_setting(
            "sidebar_collapsed",
            &self.settings.sidebar_collapsed.to_string(),
        ) {
            self.error = Some(e);
        }
    }

    fn toggle_staged_files_collapsed(&mut self) {
        self.settings.staged_files_collapsed = !self.settings.staged_files_collapsed;
        if let Err(e) = self.db.set_setting(
            "staged_files_collapsed",
            &self.settings.staged_files_collapsed.to_string(),
        ) {
            self.error = Some(e);
        }
    }

    fn close_topmost_modal(&mut self, ctx: &egui::Context) -> bool {
        if self.confirm_push.take().is_some() {
            return true;
        }
        if self.confirm_pull.take().is_some() {
            return true;
        }
        if self.confirm_cherry_pick.take().is_some() {
            return true;
        }
        if self.confirm_finish_merge.take().is_some() {
            return true;
        }
        if self.confirm_abort_merge {
            self.confirm_abort_merge = false;
            return true;
        }
        if self.confirm_merge_branch.take().is_some() {
            return true;
        }
        if self.confirm_discard_file.take().is_some() {
            return true;
        }
        if self.confirm_clear_shortcuts {
            self.confirm_clear_shortcuts = false;
            return true;
        }
        if self.confirm_delete_shortcut.take().is_some() {
            return true;
        }
        if self.confirm_switch_branch.take().is_some() {
            return true;
        }
        if self.shortcut_form_modal.take().is_some() {
            return true;
        }
        if self.delete_branch_modal.take().is_some() {
            return true;
        }
        if self.confirm_delete_remote.take().is_some() {
            return true;
        }
        if self.remote_form_modal.take().is_some() {
            return true;
        }
        if self.confirm_push_tag.take().is_some() {
            return true;
        }
        if self.delete_tag_modal.take().is_some() {
            return true;
        }
        if self.create_tag_modal.take().is_some() {
            return true;
        }
        if self.rename_branch_modal.take().is_some() {
            return true;
        }
        if self.create_branch_modal.take().is_some() {
            return true;
        }
        if self.confirm_drop_stash.take().is_some() {
            return true;
        }
        if self.confirm_rollback.take().is_some() {
            return true;
        }
        if self.confirm_revert.take().is_some() {
            return true;
        }
        if self.confirm_delete_project.take().is_some() {
            return true;
        }
        if self.show_stash_create_modal {
            self.show_stash_create_modal = false;
            return true;
        }
        if self.project_modal.take().is_some() {
            return true;
        }
        if self.selected_commit_detail.take().is_some() {
            return true;
        }
        if self.show_history_modal {
            self.show_history_modal = false;
            return true;
        }
        if self.show_branches_modal {
            self.show_branches_modal = false;
            return true;
        }
        if self.show_shortcuts_modal {
            self.show_shortcuts_modal = false;
            return true;
        }
        if self.show_settings_dialog {
            self.show_settings_dialog = false;
            self.restore_settings_theme_preview();
            self.apply_active_theme(ctx);
            return true;
        }
        if self.show_files_dialog {
            self.show_files_dialog = false;
            return true;
        }
        let width = ctx.screen_rect().width();
        if self.show_staged_panel && width < ui::tokens::STAGE_DIALOG_BREAKPOINT {
            self.show_staged_panel = false;
            return true;
        }
        if width < ui::sidebar::NARROW_WIDTH {
            let closed = ctx.data_mut(|data| {
                let key = egui::Id::new(ui::sidebar::POPUP_KEY);
                let open = data.get_temp::<bool>(key).unwrap_or(false);
                data.insert_temp(key, false);
                open
            });
            if closed {
                return true;
            }
        }
        if self.active_view == MainWorkspaceView::TextSearch {
            self.active_view = MainWorkspaceView::Changes;
            return true;
        }
        false
    }

    fn reload_all(&mut self, ctx: &egui::Context) {
        self.reload_projects();
        if self.selected_project_id.is_some() {
            self.refresh_current_project(true, Some(ctx));
        }
    }

    /// Reloads saved projects from SQLite and checks disk existence without invoking git.
    fn reload_projects(&mut self) {
        let prev_git_state: HashMap<i64, (Option<String>, Option<usize>)> = self
            .projects
            .iter()
            .map(|p| (p.record.id, (p.branch.clone(), p.changed_count)))
            .collect();

        let records = self.db.list_projects();
        self.projects = records
            .into_iter()
            .map(|record| {
                let exists_on_disk = Path::new(&record.path).join(".git").exists();
                let (branch, changed_count) = prev_git_state
                    .get(&record.id)
                    .cloned()
                    .unwrap_or((None, None));
                ProjectItem {
                    record,
                    exists_on_disk,
                    branch,
                    changed_count,
                }
            })
            .collect();

        if let Some(tag) = &self.selected_tag_filter {
            let still_exists = self.projects.iter().any(|p| p.record.tag == *tag);
            if !still_exists {
                self.selected_tag_filter = None;
            }
        }

        self.cached_duplicate_names = compute_duplicate_project_names(&self.projects);
        self.cached_unique_tags = compute_unique_tags(&self.projects);
    }

    fn restore_last_session(&mut self, ctx: Option<&egui::Context>) {
        if !self.settings.remember_session {
            return;
        }
        let Some(last_id) = self.settings.last_opened_project_id else {
            return;
        };

        if let Some(item) = self.projects.iter().find(|p| p.record.id == last_id) {
            if item.exists_on_disk {
                self.select_project(last_id, ctx);
            } else {
                self.show_toast(t(
                    "El último proyecto abierto ya no está disponible en disco",
                    "The last opened project is no longer available on disk",
                ));
            }
        } else {
            self.show_toast(t(
                "El último proyecto abierto ya no está disponible en disco",
                "The last opened project is no longer available on disk",
            ));
        }
    }

    fn clear_history_state(&mut self) {
        self.show_history_modal = false;
        self.history_search.clear();
        self.log_commits.clear();
        self.log_has_more = false;
        self.is_loading_log = false;
        self.history_error = None;
        self.stashes.clear();
        self.is_loading_stashes = false;
        self.stash_error = None;
        self.confirm_drop_stash = None;
        self.selected_commit_detail = None;
        self.confirm_rollback = None;
        self.confirm_revert = None;
        self.confirm_cherry_pick = None;
        self.show_stash_create_modal = false;
        self.confirm_discard_file = None;
        self.confirm_switch_branch = None;
        self.active_history_req_id = None;
        self.active_detail_req_id = None;
        self.active_stash_req_id = None;
    }

    fn clear_branches_state(&mut self) {
        self.show_branches_modal = false;
        self.branch_search.clear();
        self.branch_catalog = BranchCatalog::default();
        self.is_loading_branches = false;
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        self.create_branch_modal = None;
        self.rename_branch_modal = None;
        self.delete_branch_modal = None;
        self.create_tag_modal = None;
        self.delete_tag_modal = None;
        self.confirm_push_tag = None;
        self.remote_form_modal = None;
        self.confirm_delete_remote = None;
        self.active_branch_list_req_id = None;
    }

    fn clear_merge_ui_state(&mut self) {
        self.active_view = MainWorkspaceView::Changes;
        self.merge_state = RepoMergeState::default();
        self.merge_files_cache.clear();
        self.selected_conflict_file = None;
        self.active_conflict_idx = 0;
        self.pending_scroll_conflict = None;
        self.expanded_conflict_contexts.clear();
        self.confirm_merge_branch = None;
        self.confirm_abort_merge = false;
        self.confirm_finish_merge = None;
        self.branch_sync = BranchSyncStatus::default();
        self.remote_sync_error = None;
        self.remote_sync_fallback_cmd = None;
        self.confirm_pull = None;
        self.confirm_push = None;
        self.active_graph_req_id = None;
        self.graph_search.clear();
        self.graph_commits.clear();
        self.graph_layout = GraphLayout::default();
        self.graph_limit = 120;
        self.graph_has_more = false;
        self.is_loading_graph = false;
        self.graph_error = None;
        self.selected_graph_hash = None;
        self.pending_scroll_graph_hash = None;
        self.search_preview_cache = None;
        self.pending_scroll_search_preview_line = None;
    }

    fn clear_active_project(&mut self) {
        self.selected_project_id = None;
        self.active_load_request_id = None;
        self.is_loading_repo = false;
        self.is_running_git_action = false;
        self.running_git_action_label = None;
        self.commit_message.clear();
        self.commit_amend = false;
        self.local_branches.clear();
        self.working_files.clear();
        self.working_file_diffs.clear();
        self.selected_stage_files.clear();
        self.stage_selection_pending = false;
        self.collapsed_files.clear();
        self.expanded_large_files.clear();
        self.pending_scroll_to_file = None;
        self.clear_history_state();
        self.clear_branches_state();
        self.clear_merge_ui_state();
    }

    fn start_add_project_flow(&mut self, ctx: &egui::Context) {
        let Some(folder) = git::select_folder_dialog() else {
            return;
        };
        self.error = None;
        match git::validate_single_repo(&folder) {
            Ok((norm_path, name)) => {
                if let Some(existing) = self.db.find_project_by_path(&norm_path) {
                    self.reload_projects();
                    if Path::new(&existing.path).join(".git").exists() {
                        self.select_project(existing.id, Some(ctx));
                    }
                    self.show_toast(t(
                        "Este proyecto ya está en tu lista",
                        "This project is already in your list",
                    ));
                    return;
                }

                let has_name_collision = self
                    .projects
                    .iter()
                    .any(|p| p.record.name.eq_ignore_ascii_case(&name));

                if has_name_collision {
                    let suggested = Path::new(&norm_path)
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|parent| format!("{} - {name}", parent.to_string_lossy()))
                        .unwrap_or_default();
                    self.draft_alias = suggested;
                } else {
                    self.draft_alias.clear();
                }

                self.draft_tag.clear();
                self.draft_color.clear();
                self.project_modal = Some(ProjectModalMode::Add {
                    path: norm_path,
                    name,
                    duplicate_name_warning: has_name_collision,
                });
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }

    fn open_edit_project_modal(&mut self, record: &ProjectRecord) {
        self.draft_alias = record.alias.clone();
        self.draft_tag = record.tag.clone();
        self.draft_color = record.color.clone();
        self.project_modal = Some(ProjectModalMode::Edit(record.clone()));
    }

    fn relocate_project(&mut self, project_id: i64, ctx: &egui::Context) {
        let Some(folder) = git::select_folder_dialog() else {
            return;
        };
        self.error = None;
        match git::validate_single_repo(&folder) {
            Ok((norm_path, new_name)) => {
                if let Err(e) = self
                    .db
                    .update_project_path(project_id, &norm_path, &new_name)
                {
                    self.error = Some(e);
                    return;
                }
                self.reload_projects();
                if self.selected_project_id == Some(project_id) {
                    self.select_project(project_id, Some(ctx));
                }
                self.show_toast(t("Proyecto reubicado", "Project relocated"));
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }

    fn spawn_repo_load(
        &mut self,
        ctx: Option<&egui::Context>,
        project_id: i64,
        path: String,
        ignore_whitespace: bool,
    ) {
        self.next_load_request_id += 1;
        let request_id = self.next_load_request_id;
        self.active_load_request_id = Some(request_id);
        self.is_loading_repo = true;

        let tx = self.load_tx.clone();
        let ctx_clone = ctx.cloned();

        std::thread::spawn(move || {
            let branch = git::get_current_branch(&path);
            let branches = git::list_local_branches(&path);
            let sync_status = git::get_branch_sync_status(&path);
            let result = match git::get_working_diff(&path, ignore_whitespace) {
                Ok(wd) => {
                    let merge_state = git::get_repo_merge_state(&path, &wd.files);
                    let file_diffs = build_working_file_diffs(&wd);
                    RepoLoadResult {
                        request_id,
                        project_id,
                        branch,
                        branches,
                        files: wd.files,
                        file_diffs,
                        merge_state,
                        sync_status,
                        error: None,
                    }
                }
                Err(e) => RepoLoadResult {
                    request_id,
                    project_id,
                    branch,
                    branches,
                    files: Vec::new(),
                    file_diffs: Vec::new(),
                    merge_state: RepoMergeState::default(),
                    sync_status,
                    error: Some(e),
                },
            };
            let _ = tx.send(result);
            if let Some(c) = ctx_clone {
                c.request_repaint();
            }
        });
    }

    /// Selects a project and triggers asynchronous git loading in a background thread.
    fn select_project(&mut self, project_id: i64, ctx: Option<&egui::Context>) {
        let Some(path) = self
            .projects
            .iter()
            .find(|p| p.record.id == project_id)
            .map(|p| p.record.path.clone())
        else {
            return;
        };

        if !Path::new(&path).join(".git").exists() {
            self.reload_projects();
            self.show_toast(t(
                "Carpeta no encontrada. Usa 'Reubicar' o el botón de quitar.",
                "Folder not found. Use 'Relocate' or the remove button.",
            ));
            return;
        }

        if self.selected_project_id == Some(project_id) {
            self.refresh_current_project(true, ctx);
            return;
        }

        self.error = None;
        self.collapsed_files.clear();
        self.expanded_large_files.clear();
        self.visible_working_count = self.settings.diff_page_size;
        self.commit_message.clear();
        self.commit_amend = false;
        self.local_branches.clear();
        self.working_files.clear();
        self.working_file_diffs.clear();
        self.pending_scroll_to_file = None;
        self.diff_generation = self.diff_generation.wrapping_add(1);
        self.text_search_results = TextSearchResults::default();
        self.diff_search_per_file_counts.clear();
        self.cached_diff_counts_key = None;
        self.collapsed_search_groups.clear();
        self.active_search_match_idx = None;
        self.active_search_request_id = None;
        self.pending_search_at = None;
        self.is_searching_text = false;
        self.clear_history_state();
        self.clear_branches_state();
        self.clear_merge_ui_state();
        self.running_git_action_label = None;

        if let Err(e) = self.db.mark_project_opened(project_id) {
            self.error = Some(e);
        } else {
            self.settings.last_opened_project_id = Some(project_id);
        }

        self.selected_project_id = Some(project_id);
        self.selected_stage_files.clear();
        self.stage_selection_pending = false;
        self.reload_projects();
        self.spawn_repo_load(ctx, project_id, path, self.settings.ignore_whitespace);
    }

    fn refresh_current_project(&mut self, clear_error: bool, ctx: Option<&egui::Context>) {
        let Some((project_id, path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };
        if clear_error {
            self.error = None;
        }
        if !Path::new(&path).join(".git").exists() {
            self.reload_projects();
            self.is_loading_repo = false;
            self.error = Some(
                t(
                    "La carpeta del proyecto ya no existe en disco.",
                    "The project folder no longer exists on disk.",
                )
                .to_string(),
            );
            return;
        }

        self.spawn_repo_load(ctx, project_id, path, self.settings.ignore_whitespace);
    }

    fn filtered_diff_indices(&self) -> Vec<usize> {
        let q = self.file_filter.trim().to_lowercase();
        let filter_by_text =
            self.filter_diff_cards_by_search && !self.text_search_query.trim().is_empty();
        let st = self.status_filter.as_str();
        self.working_file_diffs
            .iter()
            .enumerate()
            .filter_map(|(idx, f)| {
                match self.stage_filter {
                    StageFilter::All => {}
                    StageFilter::Unstaged if f.is_staged => return None,
                    StageFilter::Staged if !f.is_staged => return None,
                    _ => {}
                }
                if st != "ALL" && f.status != st {
                    return None;
                }
                if !q.is_empty() && !f.file_path.to_lowercase().contains(&q) {
                    return None;
                }
                if filter_by_text
                    && self
                        .diff_search_per_file_counts
                        .get(&(f.is_staged, f.file_path.clone()))
                        .copied()
                        .unwrap_or(0)
                        == 0
                {
                    return None;
                }
                Some(idx)
            })
            .collect()
    }

    fn is_file_diff_collapsed(&self, file: &FileDiff) -> bool {
        self.collapsed_files
            .get(&(file.is_staged, file.file_path.clone()))
            .copied()
            .unwrap_or(self.default_collapsed)
    }

    fn are_filtered_diffs_all_collapsed(&self, filtered_indices: &[usize]) -> bool {
        if filtered_indices.is_empty() {
            return self.default_collapsed;
        }
        filtered_indices
            .iter()
            .all(|&idx| self.is_file_diff_collapsed(&self.working_file_diffs[idx]))
    }

    fn set_filtered_diffs_collapsed(&mut self, filtered_indices: &[usize], collapse: bool) {
        if filtered_indices.len() == self.working_file_diffs.len() {
            self.default_collapsed = collapse;
            self.collapsed_files.clear();
            return;
        }

        let filtered_set: HashSet<usize> = filtered_indices.iter().copied().collect();
        let prev_default = self.default_collapsed;
        for (idx, f) in self.working_file_diffs.iter().enumerate() {
            let key = (f.is_staged, f.file_path.clone());
            if filtered_set.contains(&idx) {
                self.collapsed_files.remove(&key);
            } else {
                self.collapsed_files.entry(key).or_insert(prev_default);
            }
        }
        self.default_collapsed = collapse;
    }

    fn ensure_diff_match_counts(&mut self) {
        let trimmed = self.text_search_query.trim().to_string();
        if trimmed.is_empty() {
            self.diff_search_per_file_counts.clear();
            self.cached_diff_counts_key = None;
            return;
        }
        let exclude_trimmed = self.text_search_options.exclude_patterns.trim().to_string();
        let key = (
            self.diff_generation,
            trimmed.clone(),
            self.text_search_options.case_sensitive,
            self.text_search_options.whole_word,
            self.text_search_options.diff_line_filter,
            self.text_search_options.exclude_enabled,
            exclude_trimmed,
        );
        if self.cached_diff_counts_key.as_ref() == Some(&key) {
            return;
        }
        let opts = SearchOptions {
            scope: SearchScope::DiffOnly,
            case_sensitive: self.text_search_options.case_sensitive,
            whole_word: self.text_search_options.whole_word,
            diff_line_filter: self.text_search_options.diff_line_filter,
            exclude_patterns: self.text_search_options.exclude_patterns.clone(),
            exclude_enabled: self.text_search_options.exclude_enabled,
        };
        let (_, counts) = search::search_in_diffs(&self.working_file_diffs, &trimmed, &opts);
        self.diff_search_per_file_counts = counts;
        self.cached_diff_counts_key = Some(key);
    }

    fn clear_text_search(&mut self) {
        self.text_search_query.clear();
        self.pending_search_at = None;
        self.active_search_request_id = None;
        self.is_searching_text = false;
        self.text_search_results = TextSearchResults::default();
        self.diff_search_per_file_counts.clear();
        self.cached_diff_counts_key = None;
        self.collapsed_search_groups.clear();
        self.active_search_match_idx = None;
        self.search_preview_cache = None;
        self.pending_scroll_search_preview_line = None;
    }

    fn schedule_text_search(&mut self, ctx: &egui::Context, immediate: bool) {
        if self.text_search_query.trim().is_empty() {
            self.pending_search_at = None;
            self.active_search_request_id = None;
            self.is_searching_text = false;
            self.text_search_results = TextSearchResults::default();
            self.diff_search_per_file_counts.clear();
            self.cached_diff_counts_key = None;
            self.collapsed_search_groups.clear();
            self.active_search_match_idx = None;
            return;
        }

        if immediate {
            self.pending_search_at = None;
            self.execute_text_search(ctx);
            return;
        }

        let delay_ms = match self.text_search_options.scope {
            SearchScope::DiffOnly => 90,
            SearchScope::WholeRepo => 180,
        };
        let delay = Duration::from_millis(delay_ms);
        self.pending_search_at = Some(Instant::now() + delay);
        self.is_searching_text = true;
        ctx.request_repaint_after(delay);
    }

    fn execute_text_search(&mut self, ctx: &egui::Context) {
        let query = self.text_search_query.trim().to_string();
        if query.is_empty() {
            self.is_searching_text = false;
            return;
        }

        match self.text_search_options.scope {
            SearchScope::DiffOnly => {
                self.active_search_request_id = None;
                let opts = self.text_search_options.clone();
                let (results, counts) =
                    search::search_in_diffs(&self.working_file_diffs, &query, &opts);
                self.cached_diff_counts_key = Some((
                    self.diff_generation,
                    query,
                    opts.case_sensitive,
                    opts.whole_word,
                    opts.diff_line_filter,
                    opts.exclude_enabled,
                    opts.exclude_patterns.trim().to_string(),
                ));
                self.diff_search_per_file_counts = counts;
                self.text_search_results = results;
                self.active_search_match_idx = if self.text_search_results.total_matches > 0 {
                    Some(0)
                } else {
                    None
                };
                self.is_searching_text = false;
                self.ensure_search_preview_loaded(true);
            }
            SearchScope::WholeRepo => {
                self.ensure_diff_match_counts();
                let Some((project_id, repo_path)) = self
                    .selected_project()
                    .map(|p| (p.record.id, p.record.path.clone()))
                else {
                    self.is_searching_text = false;
                    return;
                };

                self.search_request_counter = self.search_request_counter.wrapping_add(1);
                let request_id = self.search_request_counter;
                self.active_search_request_id = Some(request_id);
                self.is_searching_text = true;

                let mut diff_files: HashMap<String, bool> = HashMap::new();
                for f in &self.working_file_diffs {
                    diff_files
                        .entry(f.file_path.clone())
                        .and_modify(|staged| {
                            if !f.is_staged {
                                *staged = false;
                            }
                        })
                        .or_insert(f.is_staged);
                }

                let opts = self.text_search_options.clone();
                let tx = self.search_tx.clone();
                let ctx_clone = ctx.clone();
                std::thread::spawn(move || {
                    let results = search::search_in_repo(&repo_path, &query, &opts, &diff_files);
                    let _ = tx.send(RepoSearchMessage {
                        request_id,
                        project_id,
                        results,
                    });
                    ctx_clone.request_repaint();
                });
            }
        }
    }

    fn tick_pending_text_search(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(at) = self.pending_search_at {
            if now >= at {
                self.pending_search_at = None;
                self.execute_text_search(ctx);
            }
        }
        if let Some(at) = self.pending_save_search_exclude_at {
            if now >= at {
                self.pending_save_search_exclude_at = None;
                let _ = self.db.save_search_exclude(
                    &self.settings.search_exclude_patterns,
                    self.settings.search_exclude_enabled,
                );
            }
        }
    }

    fn drain_text_searches(&mut self) {
        while let Ok(msg) = self.search_rx.try_recv() {
            if Some(msg.request_id) != self.active_search_request_id {
                continue;
            }
            if self.selected_project_id != Some(msg.project_id) {
                continue;
            }
            self.is_searching_text = false;
            self.text_search_results = msg.results;
            self.active_search_match_idx = if self.text_search_results.total_matches > 0 {
                Some(0)
            } else {
                None
            };
            self.ensure_search_preview_loaded(true);
        }
    }

    fn active_search_match_info(&self) -> Option<(String, Option<usize>, bool, bool)> {
        let target = self.active_search_match_idx?;
        let mut offset = 0usize;
        for group in &self.text_search_results.groups {
            if target < offset + group.matches.len() {
                let m = &group.matches[target - offset];
                return Some((m.file_path.clone(), m.line_number, m.in_diff, m.is_staged));
            }
            offset += group.matches.len();
        }
        None
    }

    fn ensure_search_preview_loaded(&mut self, scroll_to_match: bool) {
        let Some((file_path, line_number, _, _)) = self.active_search_match_info() else {
            self.search_preview_cache = None;
            self.pending_scroll_search_preview_line = None;
            return;
        };
        let Some(repo_path) = self.selected_project().map(|p| p.record.path.clone()) else {
            self.search_preview_cache = None;
            self.pending_scroll_search_preview_line = None;
            return;
        };

        let needs_reload = self
            .search_preview_cache
            .as_ref()
            .is_none_or(|c| c.repo_path != repo_path || c.rel_path != file_path);
        if needs_reload {
            self.search_preview_cache = Some(search::load_file_preview(&repo_path, &file_path));
        }
        if scroll_to_match {
            self.pending_scroll_search_preview_line = Some(line_number.unwrap_or(1));
        }
    }

    fn jump_to_diff_card(&mut self, is_staged: bool, file_path: &str) {
        let q = self.file_filter.trim().to_lowercase();
        if !q.is_empty() && !file_path.to_lowercase().contains(&q) {
            self.file_filter.clear();
        }
        if let Some(target) = self
            .working_file_diffs
            .iter()
            .find(|d| d.is_staged == is_staged && d.file_path == file_path)
        {
            if self.status_filter != "ALL" && target.status != self.status_filter {
                self.status_filter = "ALL".to_string();
            }
            if self.settings.show_staged_feature {
                match self.stage_filter {
                    StageFilter::Unstaged if target.is_staged => {
                        self.stage_filter = StageFilter::All;
                    }
                    StageFilter::Staged if !target.is_staged => {
                        self.stage_filter = StageFilter::All;
                    }
                    _ => {}
                }
            }
        }
        if !self.filtered_diff_indices().iter().any(|&idx| {
            let d = &self.working_file_diffs[idx];
            d.is_staged == is_staged && d.file_path == file_path
        }) {
            self.filter_diff_cards_by_search = false;
        }

        let key = (is_staged, file_path.to_string());
        self.collapsed_files.insert(key.clone(), false);
        let filtered = self.filtered_diff_indices();
        if let Some(pos) = filtered.iter().position(|&idx| {
            let d = &self.working_file_diffs[idx];
            d.is_staged == is_staged && d.file_path == file_path
        }) {
            if pos >= self.visible_working_count {
                self.visible_working_count = pos + 1;
            }
        }
        self.pending_scroll_to_file = Some(key);
    }

    fn navigate_search_match(&mut self, delta: isize) {
        let total = self.text_search_results.total_matches;
        if total == 0 {
            self.active_search_match_idx = None;
            return;
        }
        let next = match self.active_search_match_idx {
            Some(cur) => (cur as isize + delta).rem_euclid(total as isize) as usize,
            None if delta >= 0 => 0,
            None => total - 1,
        };
        self.active_search_match_idx = Some(next);
        self.pending_scroll_search_panel = true;

        let mut offset = 0usize;
        for group in &self.text_search_results.groups {
            if next < offset + group.matches.len() {
                self.collapsed_search_groups
                    .remove(&(group.is_staged, group.file_path.clone()));
                break;
            }
            offset += group.matches.len();
        }
        self.ensure_search_preview_loaded(true);
    }

    fn handle_card_action(&mut self, ctx: &egui::Context, action: DiffCardAction) {
        let Some(proj) = self.selected_project() else {
            return;
        };
        match action {
            DiffCardAction::OpenExplorer(rel) => {
                let full = Path::new(&proj.record.path).join(&rel);
                git::open_in_explorer(&full.to_string_lossy());
            }
            DiffCardAction::OpenInEditor(rel) => {
                if let Some((_, cmd, args)) = self.settings.resolved_editor() {
                    let full = Path::new(&proj.record.path).join(&rel);
                    let target = if full.exists() {
                        full.to_string_lossy().into_owned()
                    } else {
                        proj.record.path.clone()
                    };
                    if let Err(e) = git::open_in_editor(&cmd, &args, &target) {
                        self.error = Some(e);
                    }
                }
            }
            DiffCardAction::CopyPath(rel) => {
                ctx.copy_text(rel.clone());
                self.copied_path = rel;
                self.copied_until = Some(Instant::now() + Duration::from_millis(1500));
                self.show_toast(t("Copiado al portapapeles", "Copied to clipboard"));
            }
            DiffCardAction::ToggleStageSelection(rel) => {
                if !self.selected_stage_files.remove(&rel) {
                    self.selected_stage_files.insert(rel);
                }
            }
            DiffCardAction::StageFile(rel) => {
                self.spawn_stage_file(ctx, rel);
            }
            DiffCardAction::UnstageFile(rel) => {
                self.spawn_unstage_file(ctx, rel);
            }
            DiffCardAction::DiscardFile { path, is_untracked } => {
                self.confirm_discard_file = Some(DiscardConfirmState {
                    file_path: path,
                    is_untracked,
                    stash_first: false,
                });
            }
            DiffCardAction::ResolveConflict(rel) => {
                self.open_conflict_resolver_for(Some(rel));
            }
        }
    }

    fn spawn_stage_file(&mut self, ctx: &egui::Context, file_path: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.show_staged_panel = true;
        self.is_running_git_action = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::stage_file(&repo_path, &file_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("Agregado al stage: {file_path}")
                    } else {
                        format!("Staged: {file_path}")
                    },
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_unstage_file(&mut self, ctx: &egui::Context, file_path: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let old_path = self
            .working_files
            .iter()
            .find(|f| f.path == file_path)
            .and_then(|f| f.old_path.clone());

        self.is_running_git_action = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::unstage_file(&repo_path, &file_path, old_path.as_deref()) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("Quitado del stage: {file_path}")
                    } else {
                        format!("Unstaged: {file_path}")
                    },
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_unstage_all(&mut self, ctx: &egui::Context) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::unstage_all(&repo_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: i18n::tr(
                        if is_es {
                            i18n::Lang::Es
                        } else {
                            i18n::Lang::En
                        },
                        "Se quitaron todos los archivos del stage",
                        "Unstaged all files",
                    )
                    .to_string(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_stage_all(&mut self, ctx: &egui::Context) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.show_staged_panel = true;
        self.is_running_git_action = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::stage_all(&repo_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: i18n::tr(
                        if is_es {
                            i18n::Lang::Es
                        } else {
                            i18n::Lang::En
                        },
                        "Todos los cambios agregados al stage",
                        "Staged all changes",
                    )
                    .to_string(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_stage_selected(&mut self, ctx: &egui::Context) {
        if self.is_running_git_action || self.selected_stage_files.is_empty() {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let file_paths: Vec<String> = self
            .working_files
            .iter()
            .filter(|file| {
                self.selected_stage_files.contains(&file.path)
                    && (file.is_unstaged() || file.index_status == '?')
            })
            .map(|file| file.path.clone())
            .collect();
        if file_paths.is_empty() {
            self.selected_stage_files.clear();
            return;
        }

        self.show_staged_panel = true;
        self.is_running_git_action = true;
        self.stage_selection_pending = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();
        let count = file_paths.len();
        std::thread::spawn(move || {
            let res = match git::stage_files(&repo_path, &file_paths) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("{count} archivo(s) preparado(s) para el commit")
                    } else {
                        format!("Staged {count} file(s) for commit")
                    },
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_discard_file(
        &mut self,
        ctx: &egui::Context,
        file_path: String,
        is_untracked: bool,
        stash_first: bool,
    ) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::discard_file_changes(
                &repo_path,
                &file_path,
                is_untracked,
                stash_first,
            ) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_create_stash(
        &mut self,
        ctx: &egui::Context,
        message: String,
        include_untracked: bool,
    ) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::create_manual_stash(&repo_path, &message, include_untracked) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_switch_branch(&mut self, ctx: &egui::Context, branch: String, stash_first: bool) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::switch_branch(&repo_path, &branch, stash_first) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_commit(&mut self, ctx: &egui::Context) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let message = self.commit_message.clone();
        if message.trim().is_empty() {
            self.error = Some(
                t(
                    "Escribe un mensaje de commit antes de confirmar.",
                    "Write a commit message before committing.",
                )
                .to_string(),
            );
            return;
        }

        let amend = self.commit_amend;
        self.is_running_git_action = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();

        std::thread::spawn(move || {
            let res = match git::commit_staged_with_options(&repo_path, &message, amend) {
                Ok(summary) => GitActionResult {
                    project_id,
                    success_toast: if amend {
                        if is_es {
                            format!("Commit enmendado: {summary}")
                        } else {
                            format!("Commit amended: {summary}")
                        }
                    } else if is_es {
                        format!("Commit realizado: {summary}")
                    } else {
                        format!("Commit created: {summary}")
                    },
                    clear_commit_message: true,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn open_history_modal(&mut self, ctx: &egui::Context) {
        self.show_history_modal = true;
        self.history_error = None;
        self.stash_error = None;
        self.spawn_history_load(ctx, false);
        self.spawn_stash_list(ctx);
    }

    fn spawn_history_load(&mut self, ctx: &egui::Context, append: bool) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.next_history_req_id += 1;
        let request_id = self.next_history_req_id;
        self.active_history_req_id = Some(request_id);
        self.is_loading_log = true;
        self.history_error = None;

        let skip = if append { self.log_commits.len() } else { 0 };
        let limit = self.settings.log_page_size.clamp(1, 100);
        let tx = self.history_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let result = match git::get_commit_log(&repo_path, skip, limit) {
                Ok((commits, has_more)) => HistoryLoadResult {
                    request_id,
                    project_id,
                    append,
                    commits,
                    has_more,
                    error: None,
                },
                Err(e) => HistoryLoadResult {
                    request_id,
                    project_id,
                    append,
                    commits: Vec::new(),
                    has_more: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(result);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_stash_list(&mut self, ctx: &egui::Context) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.next_stash_req_id += 1;
        let request_id = self.next_stash_req_id;
        self.active_stash_req_id = Some(request_id);
        self.is_loading_stashes = true;
        self.stash_error = None;

        let tx = self.stash_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let stashes = git::list_stashes(&repo_path);
            let _ = tx.send(StashListResult {
                request_id,
                project_id,
                stashes,
            });
            ctx_clone.request_repaint();
        });
    }

    fn open_commit_detail(&mut self, ctx: &egui::Context, commit: LogCommit) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.next_detail_req_id += 1;
        let request_id = self.next_detail_req_id;
        self.active_detail_req_id = Some(request_id);

        let full_hash = commit.full_hash.clone();
        self.selected_commit_detail = Some(CommitDetailState {
            commit: commit.clone(),
            details: None,
            diffs: Vec::new(),
            show_diff_preview: false,
            collapsed: HashMap::new(),
            expanded: HashSet::new(),
            is_loading: true,
            error: None,
        });

        let tx = self.detail_tx.clone();
        let ctx_clone = ctx.clone();
        let hash_for_thread = full_hash.clone();

        std::thread::spawn(move || {
            let res = git::get_commit_details(&repo_path, &hash_for_thread);
            let (details, diffs) = match res {
                Ok(d) => {
                    let mut status_map = HashMap::with_capacity(d.files.len());
                    for f in &d.files {
                        status_map.insert(f.path.clone(), f.status.clone());
                    }
                    let parsed = parse_side_by_side_diff(&d.diff_raw, &status_map, false);
                    (Ok(d), parsed)
                }
                Err(e) => (Err(e), Vec::new()),
            };
            let _ = tx.send(CommitDetailResult {
                request_id,
                project_id,
                full_hash,
                details,
                diffs,
            });
            ctx_clone.request_repaint();
        });
    }

    fn spawn_rollback(
        &mut self,
        ctx: &egui::Context,
        commit: LogCommit,
        mode: ResetMode,
        stash_first: bool,
    ) {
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
            format!(
                "Ejecutando rollback a {} ({})...",
                commit.short_hash,
                mode.flag()
            )
        } else {
            format!("Rolling back to {} ({})...", commit.short_hash, mode.flag())
        });
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::rollback_to_commit(
                &repo_path,
                &commit.full_hash,
                &commit.short_hash,
                mode,
                stash_first,
            ) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: true,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_revert(&mut self, ctx: &egui::Context, commit: LogCommit, stash_first: bool) {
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
            format!("Revirtiendo commit {}...", commit.short_hash)
        } else {
            format!("Reverting commit {}...", commit.short_hash)
        });
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::revert_commit(
                &repo_path,
                &commit.full_hash,
                &commit.short_hash,
                commit.is_merge,
                stash_first,
            ) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: true,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_apply_stash(&mut self, ctx: &egui::Context, stash_ref: String, drop_after: bool) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::apply_stash(&repo_path, &stash_ref, drop_after) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_drop_stash(&mut self, ctx: &egui::Context, stash_ref: String) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match git::drop_stash(&repo_path, &stash_ref) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: if is_es {
                        format!("Respaldo {stash_ref} eliminado.")
                    } else {
                        format!("Backup {stash_ref} deleted.")
                    },
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn drain_git_actions(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.action_rx.try_recv() {
            self.is_running_git_action = false;
            self.running_git_action_label = None;
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            if let Some(err) = res.error {
                self.stage_selection_pending = false;
                self.error = Some(err);
                if res.refresh_history && self.show_history_modal {
                    self.spawn_stash_list(ctx);
                }
            } else {
                if self.stage_selection_pending {
                    self.selected_stage_files.clear();
                    self.stage_selection_pending = false;
                }
                self.error = None;
                if res.clear_commit_message {
                    self.commit_message.clear();
                    self.commit_amend = false;
                }
                if res.close_commit_detail {
                    self.selected_commit_detail = None;
                }
                self.show_toast(res.success_toast);
                self.refresh_current_project(false, Some(ctx));
                if res.refresh_history && self.show_history_modal {
                    self.spawn_history_load(ctx, false);
                    self.spawn_stash_list(ctx);
                }
                if self.show_branches_modal {
                    self.spawn_branch_list(ctx);
                }
                if self.active_view == MainWorkspaceView::BranchGraph {
                    self.spawn_graph_load(ctx);
                }
            }
        }
    }

    fn drain_history_loads(&mut self) {
        while let Ok(res) = self.history_rx.try_recv() {
            if Some(res.request_id) != self.active_history_req_id {
                continue;
            }
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            self.is_loading_log = false;
            self.history_error = res.error;
            self.log_has_more = res.has_more;
            if res.append {
                self.log_commits.extend(res.commits);
            } else {
                self.log_commits = res.commits;
            }
        }
    }

    fn drain_commit_details(&mut self) {
        while let Ok(res) = self.detail_rx.try_recv() {
            if Some(res.request_id) != self.active_detail_req_id {
                continue;
            }
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            if let Some(state) = self.selected_commit_detail.as_mut() {
                if state.commit.full_hash != res.full_hash {
                    continue;
                }
                state.is_loading = false;
                match res.details {
                    Ok(d) => {
                        state.details = Some(d);
                        state.diffs = res.diffs;
                        state.error = None;
                    }
                    Err(e) => {
                        state.error = Some(e);
                    }
                }
            }
        }
    }

    fn drain_stash_lists(&mut self) {
        while let Ok(res) = self.stash_rx.try_recv() {
            if Some(res.request_id) != self.active_stash_req_id {
                continue;
            }
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            self.is_loading_stashes = false;
            match res.stashes {
                Ok(list) => {
                    self.stashes = list;
                    self.stash_error = None;
                }
                Err(e) => {
                    self.stash_error = Some(e);
                }
            }
        }
    }

    fn open_branches_modal(&mut self, ctx: &egui::Context) {
        if self.selected_project().is_none() {
            return;
        }
        self.show_branches_modal = true;
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        self.spawn_branch_list(ctx);
    }

    fn spawn_branch_list(&mut self, ctx: &egui::Context) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.next_branch_list_req_id += 1;
        let request_id = self.next_branch_list_req_id;
        self.active_branch_list_req_id = Some(request_id);
        self.is_loading_branches = true;

        let tx = self.branch_list_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let catalog = git::list_branch_catalog(&repo_path);
            let _ = tx.send(BranchListResult {
                request_id,
                project_id,
                catalog,
            });
            ctx_clone.request_repaint();
        });
    }

    fn drain_branch_lists(&mut self) {
        while let Ok(res) = self.branch_list_rx.try_recv() {
            if Some(res.request_id) != self.active_branch_list_req_id {
                continue;
            }
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            self.is_loading_branches = false;
            match res.catalog {
                Ok(catalog) => {
                    self.local_branches = catalog.local.iter().map(|b| b.name.clone()).collect();
                    self.branch_catalog = catalog;
                }
                Err(e) => {
                    self.branch_error = Some(e);
                }
            }
        }
    }

    fn copy_and_open_terminal_with_command(&mut self, ctx: &egui::Context, command: &str) {
        ctx.copy_text(command.to_string());
        if let Some(proj) = self.selected_project() {
            if let Err(e) = git::open_in_terminal(
                self.settings.terminal_preset,
                &self.settings.terminal_custom_command,
                &self.settings.terminal_custom_args,
                &proj.record.path,
            ) {
                self.branch_error = Some(e);
                return;
            }
        }
        self.show_toast(t(
            "Comando copiado — pégalo en la terminal",
            "Command copied — paste it in the terminal",
        ));
    }

    fn launch_shortcut_in_terminal(&mut self, ctx: &egui::Context, command: &str) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        ctx.copy_text(trimmed.to_string());
        self.shortcuts_error = None;

        let Some(proj) = self.selected_project() else {
            self.shortcuts_error = Some(
                t(
                    "No hay ningún proyecto activo seleccionado. El comando se copió al portapapeles.",
                    "No active project is selected. The command was copied to the clipboard.",
                )
                .to_string(),
            );
            self.show_toast(t(
                "Comando copiado al portapapeles",
                "Command copied to clipboard",
            ));
            return;
        };

        match git::open_in_terminal_with_command(
            self.settings.terminal_preset,
            &self.settings.terminal_custom_command,
            &self.settings.terminal_custom_args,
            &proj.record.path,
            trimmed,
        ) {
            Ok(TerminalCommandLaunchMode::ReadyToConfirm) => {
                self.show_toast(t(
                    "Terminal abierta con el comando listo para confirmar (y copiado)",
                    "Terminal opened with the command ready to confirm (and copied)",
                ));
            }
            Ok(TerminalCommandLaunchMode::ClipboardFallback) => {
                self.show_toast(t(
                    "Terminal abierta y comando copiado — pégalo para probar",
                    "Terminal opened and command copied — paste to test",
                ));
            }
            Err(e) => {
                self.shortcuts_error = Some(if i18n::is_es() {
                    format!("{e} (El comando se copió al portapapeles.)")
                } else {
                    format!("{e} (Command was copied to the clipboard.)")
                });
                self.show_toast(t(
                    "Comando copiado al portapapeles",
                    "Command copied to clipboard",
                ));
            }
        }
    }

    fn export_git_shortcuts(&mut self) {
        let shortcuts = self.db.list_git_shortcuts();
        if shortcuts.is_empty() {
            self.shortcuts_error = Some(
                t(
                    "No hay atajos guardados para exportar.",
                    "There are no saved shortcuts to export.",
                )
                .to_string(),
            );
            return;
        }
        let Some(path) = git::select_export_shortcuts_path() else {
            return;
        };
        let json = db::export_git_shortcuts_json(&shortcuts);
        match std::fs::write(&path, json) {
            Ok(()) => {
                self.shortcuts_error = None;
                self.show_toast(if i18n::is_es() {
                    format!("Se exportaron {} atajo(s)", shortcuts.len())
                } else {
                    format!("Exported {} shortcut(s)", shortcuts.len())
                });
            }
            Err(e) => {
                self.shortcuts_error = Some(if i18n::is_es() {
                    format!(
                        "No se pudo guardar el archivo de atajos '{}': {e}",
                        path.display()
                    )
                } else {
                    format!("Could not save shortcuts file '{}': {e}", path.display())
                });
            }
        }
    }

    fn import_git_shortcuts(&mut self) {
        const MAX_IMPORT_BYTES: u64 = 5 * 1024 * 1024;
        let Some(path) = git::select_import_shortcuts_path() else {
            return;
        };
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_IMPORT_BYTES => {
                self.shortcuts_error = Some(
                    t(
                        "El archivo seleccionado excede el tamaño máximo permitido (5 MB).",
                        "The selected file exceeds the maximum allowed size (5 MB).",
                    )
                    .to_string(),
                );
                return;
            }
            Err(e) => {
                self.shortcuts_error = Some(if i18n::is_es() {
                    format!("No se pudo acceder al archivo '{}': {e}", path.display())
                } else {
                    format!("Could not access file '{}': {e}", path.display())
                });
                return;
            }
            Ok(_) => {}
        }

        let raw = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.shortcuts_error = Some(if i18n::is_es() {
                    format!("No se pudo leer el archivo '{}': {e}", path.display())
                } else {
                    format!("Could not read file '{}': {e}", path.display())
                });
                return;
            }
        };

        let items = match db::parse_git_shortcuts_json(&raw) {
            Ok(parsed) => parsed,
            Err(e) => {
                self.shortcuts_error = Some(e);
                return;
            }
        };

        match self.db.import_git_shortcuts(&items) {
            Ok(summary) => {
                self.git_shortcuts = self.db.list_git_shortcuts();
                if summary.imported > 0 {
                    self.shortcuts_error = None;
                    let mut details = Vec::new();
                    if summary.skipped_duplicates > 0 {
                        details.push(if i18n::is_es() {
                            format!("{} duplicado(s) omitido(s)", summary.skipped_duplicates)
                        } else {
                            format!("{} duplicate(s) skipped", summary.skipped_duplicates)
                        });
                    }
                    if summary.skipped_invalid > 0 {
                        details.push(if i18n::is_es() {
                            format!("{} inválido(s) omitido(s)", summary.skipped_invalid)
                        } else {
                            format!("{} invalid skipped", summary.skipped_invalid)
                        });
                    }
                    let msg = if details.is_empty() {
                        if i18n::is_es() {
                            format!("Importados: {} atajo(s)", summary.imported)
                        } else {
                            format!("Imported: {} shortcut(s)", summary.imported)
                        }
                    } else if i18n::is_es() {
                        format!(
                            "Importados: {} atajo(s) ({})",
                            summary.imported,
                            details.join(", ")
                        )
                    } else {
                        format!(
                            "Imported: {} shortcut(s) ({})",
                            summary.imported,
                            details.join(", ")
                        )
                    };
                    self.show_toast(msg);
                } else if summary.skipped_duplicates > 0 {
                    self.shortcuts_error = None;
                    self.show_toast(if i18n::is_es() {
                        format!(
                            "Todos los atajos del archivo ya existían ({} duplicado(s))",
                            summary.skipped_duplicates
                        )
                    } else {
                        format!(
                            "All shortcuts in the file already existed ({} duplicate(s))",
                            summary.skipped_duplicates
                        )
                    });
                } else {
                    self.shortcuts_error = Some(if i18n::is_es() {
                        format!(
                            "No se importó ningún atajo ({} registro(s) inválido(s) o vacío(s)).",
                            summary.skipped_invalid
                        )
                    } else {
                        format!(
                            "No shortcuts were imported ({} invalid or empty entry/entries).",
                            summary.skipped_invalid
                        )
                    });
                }
            }
            Err(e) => {
                self.shortcuts_error = Some(e);
            }
        }
    }

    fn spawn_create_branch(
        &mut self,
        ctx: &egui::Context,
        name: String,
        base_ref: Option<String>,
        track_remote: bool,
        switch_after_create: bool,
        stash_first: bool,
    ) {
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
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::create_local_branch(
                &repo_path,
                &name,
                base_ref.as_deref(),
                switch_after_create,
                track_remote,
                stash_first,
            ) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: switch_after_create,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_rename_local_branch(
        &mut self,
        ctx: &egui::Context,
        old_name: String,
        new_name: String,
        remote_target: Option<(String, String)>,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let remote_enabled = self.settings.enable_remote_branch_actions;
        self.is_running_git_action = true;
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match remote_target {
                Some((remote, remote_old_branch)) if remote_enabled => {
                    match git::rename_branch_with_remote(
                        &repo_path,
                        &old_name,
                        &new_name,
                        &remote,
                        &remote_old_branch,
                    ) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: None,
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                        Err(err) => BranchActionResult {
                            project_id,
                            success_toast: None,
                            error: Some(format_remote_action_error(&err)),
                            fallback_command: (!err.fallback_command.is_empty())
                                .then_some(err.fallback_command),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                    }
                }
                Some((remote, remote_old_branch)) => {
                    match git::rename_local_branch(&repo_path, &old_name, &new_name) {
                        Ok(msg) => {
                            let valid_new = new_name.trim();
                            let cmd = git::build_remote_rename_command(
                                &remote,
                                &remote_old_branch,
                                valid_new,
                                true,
                            );
                            BranchActionResult {
                                project_id,
                                success_toast: Some(msg),
                                error: Some(i18n::tr(
                                    if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                    "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas renombrar también en el remoto:",
                                    "Remote actions are disabled in Settings. Run this command if you also want to rename on the remote:",
                                ).to_string()),
                                fallback_command: Some(cmd),
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                    target_workspace_notice: false,
                            }
                        }
                        Err(e) => BranchActionResult {
                            project_id,
                            success_toast: None,
                            error: Some(e),
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: false,
                            refresh_branches: false,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                    }
                }
                None => match git::rename_local_branch(&repo_path, &old_name, &new_name) {
                    Ok(msg) => BranchActionResult {
                        project_id,
                        success_toast: Some(msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                    Err(e) => BranchActionResult {
                        project_id,
                        success_toast: None,
                        error: Some(e),
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: false,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_rename_remote_branch(
        &mut self,
        ctx: &egui::Context,
        remote: String,
        old_branch: String,
        new_branch: String,
    ) {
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
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res =
                match git::rename_remote_branch_only(&repo_path, &remote, &old_branch, &new_branch)
                {
                    Ok(msg) => BranchActionResult {
                        project_id,
                        success_toast: Some(msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                    Err(err) => BranchActionResult {
                        project_id,
                        success_toast: None,
                        error: Some(format_remote_action_error(&err)),
                        fallback_command: (!err.fallback_command.is_empty())
                            .then_some(err.fallback_command),
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_delete_local_branch(
        &mut self,
        ctx: &egui::Context,
        branch: String,
        force: bool,
        remote_target: Option<(String, String)>,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let remote_enabled = self.settings.enable_remote_branch_actions;
        self.is_running_git_action = true;
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        let is_es = i18n::is_es();
        std::thread::spawn(move || {
            let res = match remote_target {
                Some((remote, remote_branch)) if remote_enabled => {
                    match git::delete_local_and_remote_branch(
                        &repo_path,
                        &branch,
                        force,
                        &remote,
                        &remote_branch,
                    ) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: None,
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        },
                        Err(err) => {
                            let offer_force = if !force
                                && err.fallback_command.is_empty()
                                && git::is_unmerged_delete_error(&err.message)
                            {
                                Some((branch.clone(), Some((remote, remote_branch)), true))
                            } else {
                                None
                            };
                            BranchActionResult {
                                project_id,
                                success_toast: None,
                                error: Some(format_remote_action_error(&err)),
                                fallback_command: (!err.fallback_command.is_empty())
                                    .then_some(err.fallback_command),
                                offer_force_delete: offer_force,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                                target_workspace_notice: false,
                            }
                        }
                    }
                }
                Some((remote, remote_branch)) => {
                    match git::delete_local_branch(&repo_path, &branch, force) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: Some(i18n::tr(
                                if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas eliminarla también en el remoto:",
                                "Remote actions are disabled in Settings. Run this command if you also want to delete it on the remote:",
                            ).to_string()),
                            fallback_command: Some(git::build_remote_delete_command(
                                &remote,
                                &remote_branch,
                            )),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                    target_workspace_notice: false,
                        },
                        Err(e) => {
                            let offer_force = if !force && git::is_unmerged_delete_error(&e) {
                                Some((branch.clone(), Some((remote, remote_branch)), true))
                            } else {
                                None
                            };
                            BranchActionResult {
                                project_id,
                                success_toast: None,
                                error: Some(e),
                                fallback_command: None,
                                offer_force_delete: offer_force,
                                refresh_repo: false,
                                refresh_branches: false,
                                open_conflict_resolver: false,
                    target_workspace_notice: false,
                            }
                        }
                    }
                }
                None => match git::delete_local_branch(&repo_path, &branch, force) {
                    Ok(msg) => BranchActionResult {
                        project_id,
                        success_toast: Some(msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice: false,
                    },
                    Err(e) => {
                        let offer_force = if !force && git::is_unmerged_delete_error(&e) {
                            Some((branch.clone(), None, false))
                        } else {
                            None
                        };
                        BranchActionResult {
                            project_id,
                            success_toast: None,
                            error: Some(e),
                            fallback_command: None,
                            offer_force_delete: offer_force,
                            refresh_repo: false,
                            refresh_branches: false,
                            open_conflict_resolver: false,
                            target_workspace_notice: false,
                        }
                    }
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_delete_remote_branch(&mut self, ctx: &egui::Context, remote: String, branch: String) {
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
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::delete_remote_branch(&repo_path, &remote, &branch) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn default_remote_name(&self) -> Option<String> {
        self.branch_sync
            .default_remote
            .clone()
            .or_else(|| self.branch_catalog.remotes.first().cloned())
    }

    fn open_create_tag_modal(&mut self, ctx: &egui::Context, target_ref: Option<String>) {
        if self.selected_project().is_none() {
            return;
        }
        if self.branch_catalog.tags.is_empty() && !self.is_loading_branches {
            self.spawn_branch_list(ctx);
        }
        self.create_tag_modal = Some(CreateTagModalState {
            name: String::new(),
            target_ref,
            annotation: String::new(),
            require_semver: true,
            push_after_create: false,
            remote_name: self
                .default_remote_name()
                .unwrap_or_else(|| "origin".to_string()),
        });
    }

    fn spawn_create_tag(
        &mut self,
        ctx: &egui::Context,
        name: String,
        target_ref: Option<String>,
        annotation: String,
        require_semver: bool,
        push_after_create: bool,
        remote_name: String,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let remote_enabled = self.settings.enable_remote_branch_actions;
        let target_workspace_notice = !self.show_branches_modal;
        self.is_running_git_action = true;
        self.running_git_action_label = Some(if push_after_create && remote_enabled {
            t("Creando y subiendo tag...", "Creating and pushing tag...").to_string()
        } else {
            t("Creando tag...", "Creating tag...").to_string()
        });
        if target_workspace_notice {
            self.remote_sync_error = None;
            self.remote_sync_fallback_cmd = None;
        } else {
            self.branch_error = None;
            self.branch_fallback_cmd = None;
        }
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();

        std::thread::spawn(move || {
            let clean_name = name.trim().to_string();
            let res = match git::create_tag(
                &repo_path,
                &clean_name,
                target_ref.as_deref(),
                Some(&annotation),
                require_semver,
            ) {
                Ok(created_msg) if push_after_create && remote_enabled => {
                    match git::push_tag(&repo_path, &remote_name, &clean_name) {
                        Ok(push_msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(format!("{created_msg} {push_msg}")),
                            error: None,
                            fallback_command: None,
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice,
                        },
                        Err(err) => BranchActionResult {
                            project_id,
                            success_toast: Some(created_msg),
                            error: Some(format_remote_action_error(&err)),
                            fallback_command: (!err.fallback_command.is_empty())
                                .then_some(err.fallback_command),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice,
                        },
                    }
                }
                Ok(created_msg) if push_after_create => {
                    let cmd = git::build_push_tag_command(&remote_name, &clean_name);
                    BranchActionResult {
                        project_id,
                        success_toast: Some(created_msg),
                        error: Some(
                            i18n::tr(
                                if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                "El tag se creó en local. Las acciones remotas están desactivadas en Configuración; ejecuta este comando en tu terminal:",
                                "Tag created locally. Remote actions are disabled in Settings; run this command in your terminal:",
                            )
                            .to_string(),
                        ),
                        fallback_command: Some(cmd),
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice,
                    }
                }
                Ok(created_msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(created_msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_delete_tag(
        &mut self,
        ctx: &egui::Context,
        tag_name: String,
        remote_target: Option<String>,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let remote_enabled = self.settings.enable_remote_branch_actions;
        let target_workspace_notice = !self.show_branches_modal;
        self.is_running_git_action = true;
        self.running_git_action_label = Some(t("Eliminando tag...", "Deleting tag...").to_string());
        if target_workspace_notice {
            self.remote_sync_error = None;
            self.remote_sync_fallback_cmd = None;
        } else {
            self.branch_error = None;
            self.branch_fallback_cmd = None;
        }
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();

        std::thread::spawn(move || {
            let res = match git::delete_local_tag(&repo_path, &tag_name) {
                Ok(local_msg) => match remote_target {
                    Some(remote) if remote_enabled => {
                        match git::delete_remote_tag(&repo_path, &remote, &tag_name) {
                            Ok(remote_msg) => BranchActionResult {
                                project_id,
                                success_toast: Some(format!("{local_msg} {remote_msg}")),
                                error: None,
                                fallback_command: None,
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                                target_workspace_notice,
                            },
                            Err(err) => BranchActionResult {
                                project_id,
                                success_toast: Some(local_msg),
                                error: Some(format_remote_action_error(&err)),
                                fallback_command: (!err.fallback_command.is_empty())
                                    .then_some(err.fallback_command),
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
                                open_conflict_resolver: false,
                                target_workspace_notice,
                            },
                        }
                    }
                    Some(remote) => {
                        let cmd = git::build_remote_delete_tag_command(&remote, &tag_name);
                        BranchActionResult {
                            project_id,
                            success_toast: Some(local_msg),
                            error: Some(
                                i18n::tr(
                                    if is_es { i18n::Lang::Es } else { i18n::Lang::En },
                                    "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas eliminar el tag en el remoto:",
                                    "Remote actions are disabled in Settings. Run this command if you also want to delete the tag on the remote:",
                                )
                                .to_string(),
                            ),
                            fallback_command: Some(cmd),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
                            open_conflict_resolver: false,
                            target_workspace_notice,
                        }
                    }
                    None => BranchActionResult {
                        project_id,
                        success_toast: Some(local_msg),
                        error: None,
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: true,
                        refresh_branches: true,
                        open_conflict_resolver: false,
                        target_workspace_notice,
                    },
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_push_tag(&mut self, ctx: &egui::Context, remote: String, tag_name: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let target_workspace_notice = !self.show_branches_modal;
        if target_workspace_notice {
            self.remote_sync_error = None;
            self.remote_sync_fallback_cmd = None;
        } else {
            self.branch_error = None;
            self.branch_fallback_cmd = None;
        }

        if !self.settings.enable_remote_branch_actions {
            let msg = t(
                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                "Remote actions are disabled in Settings. Run this command in your terminal:",
            )
            .to_string();
            let cmd = git::build_push_tag_command(&remote, &tag_name);
            if target_workspace_notice {
                self.remote_sync_error = Some(msg);
                self.remote_sync_fallback_cmd = Some(cmd);
            } else {
                self.branch_error = Some(msg);
                self.branch_fallback_cmd = Some(cmd);
            }
            return;
        }

        self.is_running_git_action = true;
        self.running_git_action_label = Some(if i18n::is_es() {
            format!("Subiendo tag '{tag_name}' a '{remote}'...")
        } else {
            format!("Pushing tag '{tag_name}' to '{remote}'...")
        });
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::push_tag(&repo_path, &remote, &tag_name) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_push_all_tags(&mut self, ctx: &egui::Context, remote: String) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        let target_workspace_notice = !self.show_branches_modal;
        if target_workspace_notice {
            self.remote_sync_error = None;
            self.remote_sync_fallback_cmd = None;
        } else {
            self.branch_error = None;
            self.branch_fallback_cmd = None;
        }

        if !self.settings.enable_remote_branch_actions {
            let msg = t(
                "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                "Remote actions are disabled in Settings. Run this command in your terminal:",
            )
            .to_string();
            let cmd = git::build_push_all_tags_command(&remote);
            if target_workspace_notice {
                self.remote_sync_error = Some(msg);
                self.remote_sync_fallback_cmd = Some(cmd);
            } else {
                self.branch_error = Some(msg);
                self.branch_fallback_cmd = Some(cmd);
            }
            return;
        }

        self.is_running_git_action = true;
        self.running_git_action_label = Some(if i18n::is_es() {
            format!("Subiendo todos los tags a '{remote}'...")
        } else {
            format!("Pushing all tags to '{remote}'...")
        });
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::push_all_tags(&repo_path, &remote) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn remote_url_for_name(&self, remote_name: &str) -> Option<String> {
        let trimmed = remote_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(entry) = self
            .branch_catalog
            .remote_entries
            .iter()
            .find(|e| e.name == trimmed)
        {
            if !entry.push_url.trim().is_empty() {
                return Some(entry.push_url.clone());
            }
            if !entry.fetch_url.trim().is_empty() {
                return Some(entry.fetch_url.clone());
            }
        }
        if self.branch_sync.default_remote.as_deref() == Some(trimmed) {
            return self.branch_sync.default_remote_url.clone();
        }
        None
    }

    fn spawn_save_remote(
        &mut self,
        ctx: &egui::Context,
        editing_name: Option<String>,
        name: String,
        fetch_url: String,
        push_url: Option<String>,
    ) {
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
        self.running_git_action_label =
            Some(t("Guardando remoto...", "Saving remote...").to_string());
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let outcome = match editing_name {
                Some(old_name) => git::update_remote(
                    &repo_path,
                    &old_name,
                    &name,
                    &fetch_url,
                    push_url.as_deref(),
                ),
                None => git::add_remote(&repo_path, &name, &fetch_url, push_url.as_deref()),
            };
            let res = match outcome {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_remove_remote(&mut self, ctx: &egui::Context, remote_name: String) {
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
        self.running_git_action_label =
            Some(t("Eliminando remoto...", "Removing remote...").to_string());
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::remove_remote(&repo_path, &remote_name) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_fetch_remote_prune(&mut self, ctx: &egui::Context, target_workspace_notice: bool) {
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
        self.running_git_action_label = Some(
            t(
                "Actualizando remotos (git fetch --all --prune)...",
                "Fetching all remotes (git fetch --all --prune)...",
            )
            .to_string(),
        );
        if target_workspace_notice {
            self.remote_sync_error = None;
            self.remote_sync_fallback_cmd = None;
        } else {
            self.branch_error = None;
            self.branch_fallback_cmd = None;
        }
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::fetch_remote_prune(&repo_path, None) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_merge_branch(&mut self, ctx: &egui::Context, source_ref: String, no_ff: bool) {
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
            format!("Ejecutando merge de '{source_ref}'...")
        } else {
            format!("Merging '{source_ref}'...")
        });
        self.branch_error = None;
        self.branch_fallback_cmd = None;
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::merge_branch(&repo_path, &source_ref, no_ff) {
                Ok(MergeOutcome::Merged { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
                Ok(MergeOutcome::Conflicts { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: true,
                    target_workspace_notice: false,
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: false,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn reload_conflict_file_from_disk(&mut self, rel_path: &str) {
        let Some(repo_path) = self.selected_project().map(|p| p.record.path.clone()) else {
            return;
        };
        let (ix, wt) = self
            .merge_state
            .conflicted_files
            .iter()
            .find(|f| f.path == rel_path)
            .map(|f| (f.index_status, f.worktree_status))
            .unwrap_or(('U', 'U'));
        let parsed = ParsedConflictFile::load_from_disk(&repo_path, rel_path, ix, wt);
        self.merge_files_cache.insert(rel_path.to_string(), parsed);
        self.active_conflict_idx = 0;
        self.pending_scroll_conflict = None;
    }

    fn ensure_selected_conflict_loaded(&mut self) {
        let Some(rel_path) = self.selected_conflict_file.clone() else {
            return;
        };
        if !self.merge_files_cache.contains_key(&rel_path) {
            self.reload_conflict_file_from_disk(&rel_path);
        }
    }

    fn open_conflict_resolver_for(&mut self, rel_path: Option<String>) {
        self.active_view = MainWorkspaceView::MergeConflicts;
        if let Some(p) = rel_path {
            self.selected_conflict_file = Some(p);
            self.active_conflict_idx = 0;
            self.pending_scroll_conflict = None;
        } else if self.selected_conflict_file.is_none() {
            self.selected_conflict_file = self
                .merge_state
                .conflicted_files
                .first()
                .map(|f| f.path.clone());
            self.active_conflict_idx = 0;
            self.pending_scroll_conflict = None;
        }
        self.ensure_selected_conflict_loaded();
    }

    fn spawn_save_conflict_resolution(
        &mut self,
        ctx: &egui::Context,
        rel_path: String,
        content: String,
        stage_after_write: bool,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        if let Some(cached) = self.merge_files_cache.get_mut(&rel_path) {
            cached.dirty = false;
        }

        self.is_running_git_action = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();
        let lang = if is_es {
            i18n::Lang::Es
        } else {
            i18n::Lang::En
        };

        std::thread::spawn(move || {
            let res = match git::resolve_file_write_and_stage(
                &repo_path,
                &rel_path,
                &content,
                stage_after_write,
            ) {
                Ok(()) => {
                    let toast = if stage_after_write {
                        i18n::tr(
                            lang,
                            "Archivo guardado y marcado como resuelto",
                            "File saved and marked resolved",
                        )
                    } else {
                        i18n::tr(lang, "Borrador guardado en disco", "Draft saved to disk")
                    };
                    GitActionResult {
                        project_id,
                        success_toast: toast.to_string(),
                        clear_commit_message: false,
                        refresh_history: false,
                        close_commit_detail: false,
                        error: None,
                    }
                }
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_resolve_delete_modify(
        &mut self,
        ctx: &egui::Context,
        rel_path: String,
        resolution: DeleteModifyResolution,
    ) {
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
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();
        let is_es = i18n::is_es();
        let lang = if is_es {
            i18n::Lang::Es
        } else {
            i18n::Lang::En
        };

        std::thread::spawn(move || {
            let res = match git::resolve_delete_modify_conflict(&repo_path, &rel_path, resolution) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: i18n::tr(
                        lang,
                        "Conflicto resuelto y agregado al stage",
                        "Conflict resolved and staged",
                    )
                    .to_string(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_continue_merge(
        &mut self,
        ctx: &egui::Context,
        op: MergeOperationKind,
        commit_message: Option<String>,
    ) {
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
            format!("Finalizando operación ({})...", op.label())
        } else {
            format!("Finalizing operation ({})...", op.label())
        });
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::continue_merge_operation(&repo_path, op, commit_message.as_deref())
            {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: true,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_abort_merge(&mut self, ctx: &egui::Context, op: MergeOperationKind) {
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
            format!("Abortando operación ({})...", op.label())
        } else {
            format!("Aborting operation ({})...", op.label())
        });
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::abort_merge_operation(&repo_path, op) {
                Ok(msg) => GitActionResult {
                    project_id,
                    success_toast: msg,
                    clear_commit_message: false,
                    refresh_history: true,
                    close_commit_detail: false,
                    error: None,
                },
                Err(e) => GitActionResult {
                    project_id,
                    success_toast: String::new(),
                    clear_commit_message: false,
                    refresh_history: false,
                    close_commit_detail: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn request_continue_merge(&mut self, ctx: &egui::Context) {
        let Some(op) = self.merge_state.operation else {
            return;
        };
        if op == MergeOperationKind::Merge {
            self.confirm_finish_merge = Some(FinishMergeModalState {
                operation: op,
                commit_message: self
                    .merge_state
                    .default_merge_msg
                    .clone()
                    .unwrap_or_default(),
            });
        } else {
            self.spawn_continue_merge(ctx, op, None);
        }
    }

    fn spawn_pull_current_branch(&mut self, ctx: &egui::Context, rebase: bool) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.remote_sync_error = None;
        self.remote_sync_fallback_cmd = None;

        let (remote_opt, branch_opt) = if self.branch_sync.upstream.is_none() {
            (
                self.branch_sync.default_remote.clone(),
                (!self.branch_sync.branch.is_empty()).then(|| self.branch_sync.branch.clone()),
            )
        } else {
            (None, None)
        };

        if !self.settings.enable_remote_branch_actions {
            self.remote_sync_error = Some(
                t(
                    "Las acciones de red están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                    "Network actions are disabled in Settings. Run this command in your terminal:",
                )
                .to_string(),
            );
            self.remote_sync_fallback_cmd = Some(git::build_pull_command(
                rebase,
                remote_opt.as_deref(),
                branch_opt.as_deref(),
            ));
            return;
        }

        self.is_running_git_action = true;
        self.running_git_action_label = Some(if rebase {
            t(
                "Descargando cambios (git pull --rebase)...",
                "Pulling changes (git pull --rebase)...",
            )
            .to_string()
        } else {
            t(
                "Descargando cambios (git pull)...",
                "Pulling changes (git pull)...",
            )
            .to_string()
        });
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::pull_current_branch(
                &repo_path,
                rebase,
                remote_opt.as_deref(),
                branch_opt.as_deref(),
            ) {
                Ok(PullOutcome::Pulled { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
                Ok(PullOutcome::Conflicts { message }) => BranchActionResult {
                    project_id,
                    success_toast: Some(message),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: true,
                    target_workspace_notice: true,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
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

    fn spawn_push_current_branch(
        &mut self,
        ctx: &egui::Context,
        set_upstream_remote: Option<String>,
        follow_tags: bool,
    ) {
        if self.is_running_git_action {
            return;
        }
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.remote_sync_error = None;
        self.remote_sync_fallback_cmd = None;

        let branch_opt = if set_upstream_remote.is_some() && !self.branch_sync.branch.is_empty() {
            Some(self.branch_sync.branch.clone())
        } else {
            None
        };

        if !self.settings.enable_remote_branch_actions {
            self.remote_sync_error = Some(
                t(
                    "Las acciones de red están desactivadas en Configuración. Ejecuta este comando en tu terminal:",
                    "Network actions are disabled in Settings. Run this command in your terminal:",
                )
                .to_string(),
            );
            self.remote_sync_fallback_cmd = Some(git::build_push_command_with_options(
                set_upstream_remote.as_deref(),
                branch_opt.as_deref(),
                follow_tags,
            ));
            return;
        }

        self.is_running_git_action = true;
        self.running_git_action_label = Some(if set_upstream_remote.is_some() {
            t(
                "Publicando rama y subiendo cambios (git push -u)...",
                "Publishing branch and pushing (git push -u)...",
            )
            .to_string()
        } else if follow_tags {
            t(
                "Subiendo cambios y tags al remoto (git push --follow-tags)...",
                "Pushing changes and tags to remote (git push --follow-tags)...",
            )
            .to_string()
        } else {
            t(
                "Subiendo cambios al remoto (git push)...",
                "Pushing changes to remote (git push)...",
            )
            .to_string()
        });
        let tx = self.branch_action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::push_current_branch_with_options(
                &repo_path,
                set_upstream_remote.as_deref(),
                branch_opt.as_deref(),
                follow_tags,
            ) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
                Err(err) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(format_remote_action_error(&err)),
                    fallback_command: (!err.fallback_command.is_empty())
                        .then_some(err.fallback_command),
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
                    open_conflict_resolver: false,
                    target_workspace_notice: true,
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn drain_branch_actions(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.branch_action_rx.try_recv() {
            self.is_running_git_action = false;
            self.running_git_action_label = None;
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            if res.target_workspace_notice {
                self.remote_sync_error = res.error;
                self.remote_sync_fallback_cmd = res.fallback_command;
            } else if let Some((branch, upstream_remote, also_delete_remote)) =
                res.offer_force_delete
            {
                self.branch_error = res.error;
                self.delete_branch_modal = Some(DeleteBranchModalState::Local {
                    branch,
                    upstream_remote,
                    force: true,
                    also_delete_remote,
                    unmerged_hint: true,
                });
            } else {
                self.branch_error = res.error;
                self.branch_fallback_cmd = res.fallback_command;
            }

            if res.open_conflict_resolver {
                self.show_branches_modal = false;
                self.active_view = MainWorkspaceView::MergeConflicts;
                self.merge_files_cache.clear();
                self.selected_conflict_file = None;
                self.active_conflict_idx = 0;
                self.pending_scroll_conflict = None;
            }
            let succeeded = res.success_toast.is_some();
            if let Some(toast) = res.success_toast {
                self.show_toast(toast);
            }
            if res.refresh_repo {
                self.refresh_current_project(false, Some(ctx));
            }
            if res.target_workspace_notice && succeeded && self.show_history_modal {
                self.spawn_history_load(ctx, false);
            }
            if res.refresh_branches && self.show_branches_modal {
                self.spawn_branch_list(ctx);
            }
            if res.refresh_repo && self.active_view == MainWorkspaceView::BranchGraph {
                self.spawn_graph_load(ctx);
            }
        }
    }

    fn spawn_graph_load(&mut self, ctx: &egui::Context) {
        let Some((project_id, repo_path)) = self
            .selected_project()
            .map(|p| (p.record.id, p.record.path.clone()))
        else {
            return;
        };

        self.next_graph_req_id += 1;
        let request_id = self.next_graph_req_id;
        self.active_graph_req_id = Some(request_id);
        self.is_loading_graph = true;
        self.graph_error = None;

        let scope = self.graph_scope;
        let limit = self.graph_limit.clamp(40, 1000);
        let tx = self.graph_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::get_commit_graph_log(&repo_path, scope, limit) {
                Ok((commits, has_more)) => {
                    let layout = graph_layout::compute_graph_layout(&commits);
                    GraphLoadResult {
                        request_id,
                        project_id,
                        commits,
                        layout,
                        has_more,
                        error: None,
                    }
                }
                Err(e) => GraphLoadResult {
                    request_id,
                    project_id,
                    commits: Vec::new(),
                    layout: GraphLayout::default(),
                    has_more: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn drain_graph_loads(&mut self) {
        while let Ok(res) = self.graph_rx.try_recv() {
            if Some(res.request_id) != self.active_graph_req_id {
                continue;
            }
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            self.is_loading_graph = false;
            self.graph_error = res.error;
            if self.graph_error.is_none() {
                self.graph_commits = res.commits;
                self.graph_layout = res.layout;
                self.graph_has_more = res.has_more;
                if self
                    .selected_graph_hash
                    .as_deref()
                    .is_none_or(|h| !self.graph_commits.iter().any(|c| c.full_hash == h))
                {
                    self.selected_graph_hash = self
                        .graph_commits
                        .iter()
                        .find(|c| c.is_head)
                        .or_else(|| self.graph_commits.first())
                        .map(|c| c.full_hash.clone());
                }
            }
        }
    }

    fn handle_graph_view_action(&mut self, ctx: &egui::Context, action: GraphViewAction) {
        match action {
            GraphViewAction::BackToChanges => {
                self.active_view = MainWorkspaceView::Changes;
            }
            GraphViewAction::ChangeScope(scope) => {
                self.graph_scope = scope;
                self.graph_limit = 120;
                self.spawn_graph_load(ctx);
            }
            GraphViewAction::Refresh => {
                self.spawn_graph_load(ctx);
            }
            GraphViewAction::LoadMore => {
                self.graph_limit = (self.graph_limit + 120).min(1000);
                self.spawn_graph_load(ctx);
            }
            GraphViewAction::OpenCommitDetail(commit) => {
                self.open_commit_detail(ctx, commit);
            }
            GraphViewAction::SwitchBranch(target_branch) => {
                if self.working_files.is_empty() {
                    self.spawn_switch_branch(ctx, target_branch, false);
                } else {
                    self.confirm_switch_branch = Some(SwitchBranchConfirmState {
                        target_branch,
                        stash_first: true,
                    });
                }
            }
            GraphViewAction::MergeRef(source_ref) => {
                self.confirm_merge_branch = Some(MergeBranchConfirmState {
                    source_ref,
                    no_ff: false,
                });
            }
            GraphViewAction::CreateBranchAt {
                base_ref,
                suggested_name,
                track_remote,
            } => {
                self.create_branch_modal = Some(CreateBranchModalState {
                    name: suggested_name,
                    base_ref: Some(base_ref),
                    track_remote,
                    switch_after_create: true,
                    stash_first: !self.working_files.is_empty(),
                });
            }
            GraphViewAction::CreateTagAt { target_ref } => {
                self.open_create_tag_modal(ctx, Some(target_ref));
            }
            GraphViewAction::PushTag(tag_name) => {
                let remote_name = self
                    .default_remote_name()
                    .unwrap_or_else(|| "origin".to_string());
                self.confirm_push_tag = Some(PushTagConfirmState::Single {
                    tag_name,
                    remote_name,
                });
            }
            GraphViewAction::DeleteTag(tag_name) => {
                self.delete_tag_modal = Some(DeleteTagModalState {
                    tag_name,
                    remote_name: self.default_remote_name(),
                    also_delete_remote: false,
                });
            }
            GraphViewAction::RollbackTo { commit, mode } => {
                let on_remote = self
                    .selected_project()
                    .map(|p| {
                        git::remote_branches_containing_commit(&p.record.path, &commit.full_hash)
                    })
                    .unwrap_or_default();
                self.confirm_rollback = Some(RollbackConfirmState {
                    commit,
                    mode,
                    stash_first: !self.working_files.is_empty(),
                    on_remote,
                });
            }
            GraphViewAction::RevertCommit(commit) => {
                self.confirm_revert = Some(RevertConfirmState {
                    commit,
                    stash_first: !self.working_files.is_empty(),
                });
            }
            GraphViewAction::CherryPickCommit(commit) => {
                self.confirm_cherry_pick = Some(CherryPickConfirmState {
                    commit,
                    stash_first: !self.working_files.is_empty(),
                });
            }
            GraphViewAction::CopyHash(hash) => {
                ctx.copy_text(hash);
                self.show_toast(t(
                    "Hash copiado al portapapeles",
                    "Hash copied to clipboard",
                ));
            }
        }
    }

    fn apply_theme_selection(
        &mut self,
        ctx: &egui::Context,
        base_mode: ThemeMode,
        custom_id: &str,
    ) {
        let trimmed = custom_id.trim();
        let found = if trimmed.is_empty() {
            None
        } else {
            self.available_custom_themes
                .iter()
                .find(|c| c.id == trimmed)
                .cloned()
        };
        let effective_mode = found.as_ref().map(|c| c.base).unwrap_or(base_mode);
        theme::set_active_custom_theme(found);
        theme::apply_theme(ctx, effective_mode);
        self.pending_window_chrome_frames = 2;
        ctx.request_repaint();
    }

    fn apply_active_theme(&mut self, ctx: &egui::Context) {
        let trimmed = self.settings.custom_theme_id.trim().to_string();
        if !trimmed.is_empty()
            && let Some(found) = self
                .available_custom_themes
                .iter()
                .find(|c| c.id == trimmed)
        {
            self.settings.theme = found.base;
        }
        self.apply_theme_selection(ctx, self.settings.theme, &trimmed);
    }

    fn restore_settings_theme_preview(&mut self) {
        if let Some((mode, custom_theme_id)) = self.settings_theme_before_preview.take() {
            self.settings.theme = mode;
            self.settings.custom_theme_id = custom_theme_id;
        }
    }

    fn drain_repo_loads(&mut self) {
        while let Ok(res) = self.load_rx.try_recv() {
            if Some(res.request_id) != self.active_load_request_id {
                continue;
            }
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }

            self.is_loading_repo = false;
            self.error = res.error;
            let changed_count = res.files.len();
            self.local_branches = res.branches;
            self.working_files = res.files;
            self.selected_stage_files.retain(|path| {
                self.working_files.iter().any(|file| {
                    file.path == *path && (file.is_unstaged() || file.index_status == '?')
                })
            });
            if self.error.is_none() {
                migrate_collapse_state_for_refresh(
                    &mut self.collapsed_files,
                    &mut self.expanded_large_files,
                    &res.file_diffs,
                );
            }
            self.working_file_diffs = res.file_diffs;
            self.merge_state = res.merge_state;
            self.branch_sync = res.sync_status;

            let conflicted_set: HashSet<&str> = self
                .merge_state
                .conflicted_files
                .iter()
                .map(|f| f.path.as_str())
                .collect();
            self.merge_files_cache
                .retain(|path, _| conflicted_set.contains(path.as_str()));

            if self
                .selected_conflict_file
                .as_deref()
                .is_none_or(|p| !conflicted_set.contains(p))
            {
                self.selected_conflict_file = self
                    .merge_state
                    .conflicted_files
                    .first()
                    .map(|f| f.path.clone());
                self.active_conflict_idx = 0;
                self.pending_scroll_conflict = None;
            }

            if !self.merge_state.is_active()
                && self.active_view == MainWorkspaceView::MergeConflicts
            {
                self.active_view = MainWorkspaceView::Changes;
            }
            if self.active_view == MainWorkspaceView::MergeConflicts {
                self.ensure_selected_conflict_loaded();
            }

            self.diff_generation = self.diff_generation.wrapping_add(1);
            self.cached_diff_counts_key = None;
            self.search_preview_cache = None;

            if !self.text_search_query.trim().is_empty() {
                self.ensure_diff_match_counts();
                if self.active_view == MainWorkspaceView::TextSearch
                    && self.text_search_options.scope == SearchScope::DiffOnly
                {
                    let opts = self.text_search_options.clone();
                    let (results, counts) = search::search_in_diffs(
                        &self.working_file_diffs,
                        &self.text_search_query,
                        &opts,
                    );
                    self.diff_search_per_file_counts = counts;
                    self.text_search_results = results;
                    self.active_search_match_idx = if self.text_search_results.total_matches > 0 {
                        Some(0)
                    } else {
                        None
                    };
                    self.ensure_search_preview_loaded(false);
                }
            }

            if let Some(slot) = self
                .projects
                .iter_mut()
                .find(|p| p.record.id == res.project_id)
            {
                slot.branch = Some(res.branch);
                slot.changed_count = Some(changed_count);
                slot.exists_on_disk = true;
            }
        }
    }
}

fn format_remote_action_error(err: &git::RemoteActionError) -> String {
    if err.is_auth_or_timeout {
        if i18n::is_es() {
            format!(
                "No se pudo autenticar automáticamente con el remoto ({}). Usa el comando de abajo en tu Terminal.",
                err.message
            )
        } else {
            format!(
                "Could not authenticate automatically with remote ({}). Run the command below in your Terminal.",
                err.message
            )
        }
    } else {
        err.message.clone()
    }
}

fn migrate_collapse_state_for_refresh(
    collapsed_files: &mut HashMap<(bool, String), bool>,
    expanded_large_files: &mut HashSet<(bool, String)>,
    new_diffs: &[FileDiff],
) {
    if collapsed_files.is_empty() && expanded_large_files.is_empty() {
        return;
    }
    let new_keys: HashSet<(bool, String)> = new_diffs
        .iter()
        .map(|f| (f.is_staged, f.file_path.clone()))
        .collect();

    let mut collapsed_migrations: Vec<((bool, String), (bool, String), bool)> = Vec::new();
    for (is_staged, path) in &new_keys {
        let key = (*is_staged, path.clone());
        if collapsed_files.contains_key(&key) {
            continue;
        }
        let opposite = (!*is_staged, path.clone());
        if !new_keys.contains(&opposite) {
            if let Some(&prev_state) = collapsed_files.get(&opposite) {
                collapsed_migrations.push((opposite, key, prev_state));
            }
        }
    }
    for (old_key, new_key, state) in collapsed_migrations {
        collapsed_files.remove(&old_key);
        collapsed_files.insert(new_key, state);
    }

    let mut expanded_migrations: Vec<((bool, String), (bool, String))> = Vec::new();
    for (is_staged, path) in &new_keys {
        let key = (*is_staged, path.clone());
        if expanded_large_files.contains(&key) {
            continue;
        }
        let opposite = (!*is_staged, path.clone());
        if !new_keys.contains(&opposite) && expanded_large_files.contains(&opposite) {
            expanded_migrations.push((opposite, key));
        }
    }
    for (old_key, new_key) in expanded_migrations {
        expanded_large_files.remove(&old_key);
        expanded_large_files.insert(new_key);
    }
}

fn compute_duplicate_project_names(projects: &[ProjectItem]) -> HashSet<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in projects {
        *counts
            .entry(p.record.name.to_ascii_lowercase())
            .or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter_map(|(name, c)| if c > 1 { Some(name) } else { None })
        .collect()
}

fn compute_unique_tags(projects: &[ProjectItem]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for p in projects {
        let t = p.record.tag.trim();
        if !t.is_empty() {
            set.insert(t.to_string());
        }
    }
    set.into_iter().collect()
}

fn project_display_title(record: &ProjectRecord, dups: &HashSet<String>) -> String {
    if !record.alias.trim().is_empty() {
        return record.alias.trim().to_string();
    }
    if dups.contains(&record.name.to_ascii_lowercase()) {
        if let Some(parent) = Path::new(&record.path).parent().and_then(|p| p.file_name()) {
            return format!("{} / {}", parent.to_string_lossy(), record.name);
        }
    }
    record.name.clone()
}

fn project_subtitle(record: &ProjectRecord, dups: &HashSet<String>) -> Option<String> {
    if record.alias.trim().is_empty() {
        return None;
    }
    if dups.contains(&record.name.to_ascii_lowercase()) {
        if let Some(parent) = Path::new(&record.path).parent().and_then(|p| p.file_name()) {
            return Some(format!("{}/{}", parent.to_string_lossy(), record.name));
        }
    }
    Some(record.name.clone())
}

fn build_working_file_diffs(wd: &WorkingDiff) -> Vec<FileDiff> {
    let mut unstaged_status_map = HashMap::with_capacity(wd.files.len());
    let mut staged_status_map = HashMap::with_capacity(wd.files.len());
    for f in &wd.files {
        if f.is_unstaged() {
            unstaged_status_map.insert(f.path.clone(), f.unstaged_status_label());
        }
        if f.is_staged() {
            staged_status_map.insert(f.path.clone(), f.staged_status_label());
        }
    }

    let mut diffs = Vec::new();
    if !wd.unstaged_diff.trim().is_empty() {
        diffs.extend(parse_side_by_side_diff(
            &wd.unstaged_diff,
            &unstaged_status_map,
            false,
        ));
    }
    if !wd.staged_diff.trim().is_empty() {
        diffs.extend(parse_side_by_side_diff(
            &wd.staged_diff,
            &staged_status_map,
            true,
        ));
    }
    if !wd.untracked_files.is_empty() {
        diffs.extend(untracked_to_file_diffs(&wd.untracked_files));
    }

    let present_paths: HashSet<String> = diffs.iter().map(|d| d.file_path.clone()).collect();
    let mut conflict_cards = Vec::new();
    for f in &wd.files {
        if f.is_conflicted() && !present_paths.contains(&f.path) {
            let msg = t(
                "Archivo en conflicto — haz clic en 'Resolver conflicto' para fusionarlo",
                "Conflicted file — click 'Resolve conflict' to merge",
            )
            .to_string();
            conflict_cards.push(FileDiff {
                file_path: f.path.clone(),
                status: f.status.clone(),
                is_staged: false,
                rows: vec![SideBySideRow {
                    left_num: None,
                    left_text: msg.clone(),
                    left_type: RowType::Hunk,
                    left_parts: None,
                    right_num: None,
                    right_text: msg.clone(),
                    right_type: RowType::Hunk,
                    right_parts: None,
                }],
                unified_rows: vec![UnifiedRow {
                    old_num: None,
                    new_num: None,
                    prefix: ' ',
                    text: msg.clone(),
                    row_type: RowType::Hunk,
                    parts: None,
                }],
                max_col_chars: msg.chars().count(),
                max_unified_chars: msg.chars().count(),
                additions: 0,
                deletions: 0,
            });
        }
    }
    if !conflict_cards.is_empty() {
        conflict_cards.extend(diffs);
        return conflict_cards;
    }

    diffs
}

fn parse_hex_color(hex: &str) -> Option<Color32> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

impl eframe::App for GitDiffApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.pending_window_chrome_frames > 0 {
            theme::apply_window_chrome(frame, self.settings.theme);
            self.pending_window_chrome_frames -= 1;
            if self.pending_window_chrome_frames > 0 {
                ctx.request_repaint();
            }
        }
        if self.pending_startup_maximize {
            self.startup_maximize_attempts = self.startup_maximize_attempts.saturating_add(1);
            if theme::try_maximize_visible_window(frame) || self.startup_maximize_attempts >= 20 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                self.pending_startup_maximize = false;
            }
            ctx.request_repaint();
        }
        self.drain_repo_loads();
        self.drain_git_actions(ctx);
        self.drain_history_loads();
        self.drain_commit_details();
        self.drain_stash_lists();
        self.drain_branch_lists();
        self.drain_branch_actions(ctx);
        self.drain_graph_loads();
        self.drain_text_searches();

        let now = Instant::now();
        self.tick_pending_text_search(ctx, now);
        if self.copied_until.is_some_and(|t| now >= t) {
            self.copied_path.clear();
            self.copied_until = None;
        }
        if self.toast_until.is_some_and(|t| now >= t) {
            self.toast_message = None;
            self.toast_until = None;
        }

        let mut next_wake: Option<Duration> = None;
        if let Some(until) = self.pending_search_at {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(until) = self.copied_until {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(until) = self.toast_until {
            let rem = until.saturating_duration_since(now);
            next_wake = Some(next_wake.map_or(rem, |cur| cur.min(rem)));
        }
        if let Some(delay) = next_wake {
            ctx.request_repaint_after(delay);
        }

        // Track window size & maximized state for session persistence
        let (vp_minimized, vp_maximized, vp_inner) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.minimized.unwrap_or(false),
                vp.maximized.unwrap_or(false),
                vp.inner_rect,
            )
        });
        if !self.pending_startup_maximize && !vp_minimized {
            self.last_window_maximized = vp_maximized;
            if !vp_maximized {
                if let Some(rect) = vp_inner {
                    let zoom = ctx.zoom_factor().max(0.5);
                    let w = (rect.width() * zoom).max(800.0);
                    let h = (rect.height() * zoom).max(560.0);
                    self.last_window_size = Some([w, h]);
                }
            }
        }

        // Global keyboard shortcuts (UI zoom, sidebar collapse, refresh, filters, Esc)
        let (
            zoom_delta,
            zoom_reset,
            toggle_sidebar,
            esc_pressed,
            refresh_pressed,
            focus_file_filter,
            focus_diff_search,
        ) = ctx.input(|i| {
            let cmd = i.modifiers.command && !i.modifiers.alt;
            let esc = i.key_pressed(egui::Key::Escape);
            let f5 = i.key_pressed(egui::Key::F5);
            if !cmd {
                return (0i32, false, false, esc, f5, false, false);
            }
            let z_in = i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals);
            let z_out = i.key_pressed(egui::Key::Minus);
            let z_reset = i.key_pressed(egui::Key::Num0);
            let b_toggle = i.key_pressed(egui::Key::B);
            let r_refresh = i.key_pressed(egui::Key::R);
            let f_pressed = i.key_pressed(egui::Key::F);
            let delta = if z_in && !z_out {
                1
            } else if z_out && !z_in {
                -1
            } else {
                0
            };
            (
                delta,
                z_reset,
                b_toggle,
                esc,
                f5 || r_refresh,
                f_pressed && !i.modifiers.shift,
                f_pressed && i.modifiers.shift,
            )
        });
        if esc_pressed {
            self.close_topmost_modal(ctx);
        }
        if zoom_reset {
            self.set_ui_scale_percent(ctx, 100, true);
        } else if zoom_delta != 0 {
            let next = db::step_ui_scale_percent(self.settings.ui_scale_percent, zoom_delta);
            if next != self.settings.ui_scale_percent {
                self.set_ui_scale_percent(ctx, next, true);
            }
        }
        if toggle_sidebar {
            if ctx.screen_rect().width() < ui::sidebar::NARROW_WIDTH {
                ctx.data_mut(|data| {
                    let key = egui::Id::new(ui::sidebar::POPUP_KEY);
                    let open = data.get_temp::<bool>(key).unwrap_or(false);
                    data.insert_temp(key, !open);
                });
            } else {
                self.toggle_sidebar_collapsed();
            }
        }
        if refresh_pressed {
            self.reload_all(ctx);
        }
        if focus_file_filter && self.selected_project_id.is_some() {
            self.pending_focus_file_filter = true;
        }
        if focus_diff_search && self.selected_project_id.is_some() {
            self.active_view = MainWorkspaceView::TextSearch;
            self.pending_focus_text_search = true;
        }

        // Auto-refresh on window focus
        let focused = ctx.input(|i| i.focused);
        if focused
            && !self.was_focused
            && self.settings.auto_refresh
            && self.selected_project_id.is_some()
        {
            let can_refresh = self
                .last_focus_refresh
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(2500));
            if can_refresh {
                self.last_focus_refresh = Some(now);
                self.refresh_current_project(false, Some(ctx));
            }
        }
        self.was_focused = focused;

        if !self.splash_done {
            let elapsed = self.splash_started_at.elapsed();
            let ready_to_fade = !self.pending_startup_maximize
                && elapsed >= Duration::from_millis(420)
                && (!self.is_loading_repo || elapsed >= Duration::from_millis(900));
            if self.splash_fade_started_at.is_none() && ready_to_fade {
                self.splash_fade_started_at = Some(Instant::now());
            }

            if let Some(fade_start) = self.splash_fade_started_at {
                let t = (fade_start.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0);
                self.render_sidebar(ctx);
                if self.selected_project_id.is_some()
                    && self.settings.show_staged_feature
                    && self.show_staged_panel
                    && self.active_view == MainWorkspaceView::Changes
                {
                    self.render_staged_panel(ctx);
                }
                self.render_main(ctx);
                self.render_modals(ctx);
                self.render_toast(ctx);
                self.pending_scroll_to_file = None;

                self.render_splash_fade_overlay(ctx, 1.0 - t);
                if t >= 1.0 {
                    self.splash_done = true;
                } else {
                    ctx.request_repaint();
                }
            } else {
                self.render_splash_screen(ctx);
                ctx.request_repaint();
            }
            return;
        }

        self.render_sidebar(ctx);
        if self.selected_project_id.is_some()
            && self.settings.show_staged_feature
            && self.show_staged_panel
            && self.active_view == MainWorkspaceView::Changes
        {
            self.render_staged_panel(ctx);
        }
        self.render_main(ctx);
        self.render_modals(ctx);
        self.render_toast(ctx);
        self.pending_scroll_to_file = None;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(id) = self.selected_project_id {
            let _ = self
                .db
                .set_setting("last_opened_project_id", &id.to_string());
        }
        let _ = self.db.save_search_exclude(
            &self.settings.search_exclude_patterns,
            self.settings.search_exclude_enabled,
        );
        let _ = self
            .db
            .save_window_geometry(self.last_window_size, self.last_window_maximized);
    }
}

impl GitDiffApp {
    fn render_sidebar(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);

        let screen = ctx.screen_rect();
        let narrow = screen.width() < ui::sidebar::NARROW_WIDTH;
        let popup_id = egui::Id::new(ui::sidebar::POPUP_KEY);
        let mut popup_open = ctx.data(|data| data.get_temp::<bool>(popup_id).unwrap_or(false));
        if self.settings.sidebar_collapsed || narrow {
            egui::SidePanel::left("repos_panel_collapsed")
                .resizable(false)
                .exact_width(42.0)
                .show(ctx, |ui| {
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::CHEVRON_RIGHT, true))
                            .on_hover_text(if i18n::is_es() {
                                format!("Expandir lista de proyectos ({CMD_KEY}+B)")
                            } else {
                                format!("Expand project list ({CMD_KEY}+B)")
                            })
                            .clicked()
                        {
                            if narrow {
                                popup_open = !popup_open;
                            } else {
                                self.toggle_sidebar_collapsed();
                            }
                        }
                        ui.separator();
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::ADD, true))
                            .on_hover_text(t("Agregar proyecto", "Add project"))
                            .clicked()
                        {
                            self.start_add_project_flow(ctx);
                        }
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::REFRESH, true))
                            .on_hover_text(t("Recargar", "Reload"))
                            .clicked()
                        {
                            self.reload_projects();
                            if self.selected_project_id.is_some() {
                                self.refresh_current_project(true, Some(ctx));
                            }
                        }
                        let next_theme = theme::effective_base_mode(self.settings.theme).toggle();
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::COLOR_MODE, true))
                            .on_hover_text(if i18n::is_es() {
                                format!("Cambiar a tema {}", next_theme.label())
                            } else {
                                format!("Switch to {} theme", next_theme.label())
                            })
                            .clicked()
                        {
                            self.settings.theme = next_theme;
                            self.settings.custom_theme_id.clear();
                            self.apply_active_theme(ctx);
                            let _ = self.db.set_setting("theme", next_theme.as_str());
                            let _ = self.db.set_setting("custom_theme_id", "");
                        }
                        if ui
                            .add(ui::toolbar::toolbar_button(icons::GEAR, true))
                            .on_hover_text(t("Configuración", "Settings"))
                            .clicked()
                        {
                            self.open_settings_modal();
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("{}", self.projects.len()))
                                .small()
                                .color(pal.text_muted),
                        )
                        .on_hover_text(if i18n::is_es() {
                            format!("{} proyecto(s) agregado(s)", self.projects.len())
                        } else {
                            format!("{} project(s) added", self.projects.len())
                        });
                    });
                });
            if !narrow || !popup_open {
                ctx.data_mut(|data| data.insert_temp(popup_id, false));
                return;
            }
        }

        let max_sidebar_w = (screen.width() * 0.36).max(178.0);
        let mut render_projects = |ui: &mut egui::Ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(ui::typography::section(t("Proyectos", "Projects")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(ui::toolbar::toolbar_button(icons::CHEVRON_LEFT, true).compact())
                        .on_hover_text(if i18n::is_es() {
                            format!("Colapsar lista de proyectos ({CMD_KEY}+B)")
                        } else {
                            format!("Collapse project list ({CMD_KEY}+B)")
                        })
                        .clicked()
                    {
                        if narrow {
                            popup_open = false;
                        } else {
                            self.toggle_sidebar_collapsed();
                        }
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = ui::tokens::XS;
                if ui
                    .add(ui::Button::primary(
                        format!("{} {}", icons::ADD, t("Agregar proyecto", "Add project")),
                        &pal,
                    ))
                    .clicked()
                {
                    self.start_add_project_flow(ctx);
                }
                if ui
                    .add(ui::toolbar::toolbar_button(icons::REFRESH, true))
                    .on_hover_text(t("Recargar", "Reload"))
                    .clicked()
                {
                    self.reload_projects();
                    if self.selected_project_id.is_some() {
                        self.refresh_current_project(true, Some(ctx));
                    }
                }
                let next_theme = theme::effective_base_mode(self.settings.theme).toggle();
                if ui
                    .add(ui::toolbar::toolbar_button(icons::COLOR_MODE, true))
                    .on_hover_text(if i18n::is_es() {
                        format!("Cambiar a tema {}", next_theme.label())
                    } else {
                        format!("Switch to {} theme", next_theme.label())
                    })
                    .clicked()
                {
                    self.settings.theme = next_theme;
                    self.settings.custom_theme_id.clear();
                    self.apply_active_theme(ctx);
                    let _ = self.db.set_setting("theme", next_theme.as_str());
                    let _ = self.db.set_setting("custom_theme_id", "");
                }
                if ui
                    .add(ui::toolbar::toolbar_button(icons::GEAR, true))
                    .on_hover_text(t("Configuración", "Settings"))
                    .clicked()
                {
                    self.open_settings_modal();
                }
            });

            ui.add_space(4.0);
            ui.add(ui::search_input(
                &mut self.repo_search,
                t("Buscar proyectos", "Search projects"),
            ))
            .on_hover_text(t(
                "Buscar por alias, etiqueta, ruta o rama",
                "Search by alias, tag, path, or branch",
            ));

            if !self.cached_unique_tags.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let all_selected = self.selected_tag_filter.is_none();
                    if ui
                        .selectable_label(all_selected, t("Todas", "All"))
                        .clicked()
                    {
                        self.selected_tag_filter = None;
                    }
                    for tag in &self.cached_unique_tags {
                        let is_active = self.selected_tag_filter.as_deref() == Some(tag);
                        if ui.selectable_label(is_active, tag).clicked() {
                            self.selected_tag_filter =
                                if is_active { None } else { Some(tag.clone()) };
                        }
                    }
                });
            }

            ui.add_space(ui::tokens::SM);

            let q = self.repo_search.trim().to_lowercase();
            let filtered_indices: Vec<usize> = self
                .projects
                .iter()
                .enumerate()
                .filter_map(|(idx, p)| {
                    if let Some(tag_filter) = &self.selected_tag_filter {
                        if p.record.tag.trim() != tag_filter {
                            return None;
                        }
                    }
                    if q.is_empty() {
                        return Some(idx);
                    }
                    let matched = p.record.name.to_lowercase().contains(&q)
                        || p.record.path.to_lowercase().contains(&q)
                        || p.record.alias.to_lowercase().contains(&q)
                        || p.record.tag.to_lowercase().contains(&q)
                        || p.branch
                            .as_deref()
                            .is_some_and(|b| b.to_lowercase().contains(&q));
                    if matched { Some(idx) } else { None }
                })
                .collect();

            let mut to_select: Option<i64> = None;
            let mut to_toggle_fav: Option<i64> = None;
            let mut to_edit_meta: Option<ProjectRecord> = None;
            let mut to_confirm_delete: Option<ProjectRecord> = None;
            let mut to_relocate: Option<i64> = None;

            ScrollArea::vertical().show(ui, |ui| {
                if self.projects.is_empty() {
                    ui.label(
                        RichText::new(t(
                            "Aún no tienes proyectos. Pulsa \"+ Agregar proyecto\" para empezar.",
                            "No projects yet. Click \"+ Add project\" to get started.",
                        ))
                        .color(pal.text_muted),
                    );
                } else if filtered_indices.is_empty() {
                    ui.label(
                        RichText::new(t(
                            "Ningún proyecto coincide con el filtro.",
                            "No project matches the filter.",
                        ))
                        .color(pal.text_muted),
                    );
                }

                for &idx in &filtered_indices {
                    let item = &self.projects[idx];
                    let rec = &item.record;
                    let is_selected = self.selected_project_id == Some(rec.id);
                    let accent = parse_hex_color(&rec.color);

                    let title = project_display_title(rec, &self.cached_duplicate_names);
                    let row = ui::sidebar::project_row(
                        ui,
                        rec.id,
                        &title,
                        is_selected,
                        &pal,
                        |ui, show_actions| {
                            ui.horizontal(|ui| {
                                let color = if item.exists_on_disk {
                                    accent.unwrap_or(pal.text_muted)
                                } else {
                                    pal.warn_box_border
                                };
                                let (indicator, _) = ui.allocate_exact_size(
                                    egui::vec2(8.0, 8.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(indicator.center(), 3.0, color);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        if ui
                                            .add(
                                                ui::Button::icon(
                                                    icons::CLOSE,
                                                    t("Quitar de la lista", "Remove from list"),
                                                )
                                                .compact()
                                                .reveal(show_actions),
                                            )
                                            .clicked()
                                        {
                                            to_confirm_delete = Some(rec.clone());
                                        }
                                        if ui
                                            .add(
                                                ui::Button::icon(
                                                    icons::EDIT,
                                                    t(
                                                        "Editar alias y etiqueta",
                                                        "Edit alias and tag",
                                                    ),
                                                )
                                                .compact()
                                                .reveal(show_actions),
                                            )
                                            .clicked()
                                        {
                                            to_edit_meta = Some(rec.clone());
                                        }
                                        let star = if rec.is_favorite {
                                            icons::STAR_FULL
                                        } else {
                                            icons::STAR_EMPTY
                                        };
                                        if ui
                                            .add(
                                                ui::Button::icon(
                                                    star,
                                                    t("Cambiar favorito", "Toggle favorite"),
                                                )
                                                .compact()
                                                .reveal(show_actions || rec.is_favorite),
                                            )
                                            .clicked()
                                        {
                                            to_toggle_fav = Some(rec.id);
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&title).strong(),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                            if let Some(sub) = project_subtitle(rec, &self.cached_duplicate_names) {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sub).small().color(pal.text_muted),
                                    )
                                    .truncate(),
                                );
                            }
                            if !item.exists_on_disk {
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        pal.warn_box_fg,
                                        t("No encontrado", "Not found"),
                                    );
                                    if ui
                                        .add(
                                            ui::Button::new(
                                                t("Reubicar", "Relocate"),
                                                ui::Variant::Secondary,
                                            )
                                            .compact(),
                                        )
                                        .clicked()
                                    {
                                        to_relocate = Some(rec.id);
                                    }
                                });
                            }
                            ui.horizontal_wrapped(|ui| {
                                if !rec.tag.is_empty() {
                                    ui::badge(
                                        ui,
                                        RichText::new(&rec.tag),
                                        pal.ref_local_bg,
                                        pal.ref_fg,
                                    );
                                }
                                if let Some(branch) = &item.branch {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{} {branch}",
                                                icons::GIT_BRANCH
                                            ))
                                            .small()
                                            .color(pal.text_muted),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(branch);
                                }
                                if let Some(cnt) = item.changed_count.filter(|&cnt| cnt > 0) {
                                    ui::badge(
                                        ui,
                                        RichText::new(cnt.to_string()),
                                        pal.card_header_bg,
                                        pal.status_modified,
                                    )
                                    .on_hover_text(t("Archivos con cambios", "Changed files"));
                                }
                            });
                        },
                    )
                    .on_hover_text(&rec.path);
                    if row.clicked() {
                        to_select = Some(rec.id);
                    }
                }
            });

            if let Some(id) = to_toggle_fav {
                if let Err(e) = self.db.toggle_favorite(id) {
                    self.error = Some(e);
                } else {
                    self.reload_projects();
                }
            }
            if let Some(rec) = to_edit_meta {
                self.open_edit_project_modal(&rec);
            }
            if let Some(rec) = to_confirm_delete {
                self.confirm_delete_project = Some(rec);
            }
            if let Some(id) = to_relocate {
                self.relocate_project(id, ctx);
            }
            if let Some(id) = to_select {
                self.select_project(id, Some(ctx));
                if narrow {
                    popup_open = false;
                }
            }
        };

        if narrow {
            ui::dialog(t("Lista de proyectos", "Project list"))
                .id(egui::Id::new("narrow_project_list"))
                .anchor(egui::Align2::LEFT_TOP, egui::vec2(50.0, 8.0))
                .default_width(ui::tokens::SIDEBAR_WIDTH.min(screen.width() - 90.0))
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_height((screen.height() - 68.0).max(120.0));
                    render_projects(ui);
                });
            ctx.data_mut(|data| data.insert_temp(popup_id, popup_open));
        } else {
            egui::SidePanel::left("repos_panel")
                .default_width(ui::tokens::SIDEBAR_WIDTH)
                .min_width(178.0)
                .max_width(max_sidebar_w)
                .show(ctx, render_projects);
        }
    }

    fn render_main(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(pal.canvas_bg)
                    .inner_margin(ui::tokens::MD as i8),
            )
            .show(ctx, |ui| {
                let Some(item) = self.selected_project().cloned() else {
                    if let Some(err) = &self.error {
                        ui::notice::error(ui, err, &pal);
                    }
                    let (title, detail) = if self.projects.is_empty() {
                        (
                            t("Sin proyectos", "No projects"),
                            t(
                                "Agrega un repositorio desde la barra lateral.",
                                "Add a repository from the sidebar.",
                            ),
                        )
                    } else {
                        (
                            t("Selecciona un proyecto", "Select a project"),
                            t(
                                "Abre un repositorio para ver sus cambios.",
                                "Open a repository to view its changes.",
                            ),
                        )
                    };
                    ui::empty_state(ui, icons::FOLDER_OPENED, title, detail, &pal);
                    return;
                };

                let avail_w = ui.available_width();
                let compact_topbar = self
                    .settings
                    .toolbar_density
                    .resolve_compact_topbar(avail_w);
                egui::Frame::NONE
                    .fill(pal.toolbar_bg)
                    .inner_margin(egui::Margin::ZERO)
                    .show(ui, |ui| {
                        self.render_topbar_project_info(ctx, ui, &item, &pal, compact_topbar)
                    });

                if let Some(err) = &self.error {
                    ui::notice::error(ui, err, &pal);
                }

                ui.separator();

                self.render_git_activity_banner(ui, &pal);
                self.render_remote_sync_notice(ctx, ui, &pal);
                self.render_merge_banner(ctx, ui, &pal);

                if self.active_view == MainWorkspaceView::MergeConflicts {
                    self.ensure_selected_conflict_loaded();
                    let word_wrap = self.settings.word_wrap;
                    let busy = self.is_running_git_action;
                    let editor_name = self.settings.resolved_editor().map(|(n, _, _)| n);
                    let action = merge_view::render_merge_resolver(
                        ui,
                        &self.merge_state,
                        &mut self.merge_files_cache,
                        &mut self.selected_conflict_file,
                        &mut self.active_conflict_idx,
                        &mut self.pending_scroll_conflict,
                        &mut self.expanded_conflict_contexts,
                        &pal,
                        word_wrap,
                        busy,
                        editor_name.as_deref(),
                    );
                    if let Some(act) = action {
                        self.handle_merge_view_action(ctx, act);
                    }
                    return;
                }

                if self.active_view == MainWorkspaceView::BranchGraph {
                    let compact_buttons =
                        self.settings.toolbar_density.resolve_compact_cards(avail_w);
                    let action = graph_view::render_branch_graph(
                        ui,
                        &self.graph_commits,
                        &self.graph_layout,
                        &mut self.graph_scope,
                        &mut self.graph_search,
                        &mut self.graph_show_remote_bookmarks,
                        &mut self.selected_graph_hash,
                        &mut self.pending_scroll_graph_hash,
                        self.graph_has_more,
                        self.is_loading_graph,
                        self.graph_error.as_deref(),
                        &pal,
                        self.is_running_git_action,
                        compact_buttons,
                    );
                    if let Some(act) = action {
                        self.handle_graph_view_action(ctx, act);
                    }
                    return;
                }

                if self.active_view == MainWorkspaceView::TextSearch {
                    self.render_text_search_view(ctx, ui);
                    return;
                }

                if ui.available_height() < 200.0 {
                    egui::CollapsingHeader::new(t("Filtros y vista", "Filters and view"))
                        .id_salt("diff_controls_compact_height")
                        .open(self.pending_focus_file_filter.then_some(true))
                        .show(ui, |ui| {
                            self.render_diff_toolbar_surface(ctx, ui, &pal, avail_w)
                        });
                } else {
                    self.render_diff_toolbar_surface(ctx, ui, &pal, avail_w);
                }

                ui.separator();

                self.render_working_tab(ctx, ui);
            });
    }

    fn render_diff_toolbar_surface(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
        avail_w: f32,
    ) {
        egui::Frame::NONE
            .fill(pal.toolbar_bg)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| self.render_diff_toolbar(ctx, ui, avail_w));
    }

    fn render_diff_toolbar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, avail_w: f32) {
        let compact_toolbar = self
            .settings
            .toolbar_density
            .resolve_compact_toolbar(avail_w)
            || avail_w < 360.0;
        ui.horizontal_wrapped(|ui| {
            let (filter_hint, filter_w) = if compact_toolbar {
                (
                    if i18n::is_es() {
                        format!("Filtrar [{CMD_KEY}+F]")
                    } else {
                        format!("Filter [{CMD_KEY}+F]")
                    },
                    140.0,
                )
            } else {
                (
                    if i18n::is_es() {
                        format!("Filtrar archivo (.rs, .ts...) [{CMD_KEY}+F]")
                    } else {
                        format!("Filter file (.rs, .ts...) [{CMD_KEY}+F]")
                    },
                    210.0,
                )
            };
            let filter_w = f32::min(filter_w, ui.available_width() * 0.43);
            let file_filter_resp = ui.add(
                ui::search_input(&mut self.file_filter, &filter_hint)
                    .id(egui::Id::new("file_filter_input"))
                    .desired_width(filter_w),
            );
            if self.pending_focus_file_filter {
                file_filter_resp.request_focus();
                self.pending_focus_file_filter = false;
            }

            ui.horizontal(|ui| {
                let has_active_query = !self.text_search_query.trim().is_empty();
                let search_btn_text = if has_active_query {
                    if self.is_searching_text {
                        if compact_toolbar {
                            format!("{} ...", icons::SEARCH)
                        } else {
                            format!("{} {}", icons::SEARCH, t("Buscando...", "Searching..."))
                        }
                    } else {
                        let count = match self.text_search_options.scope {
                            SearchScope::DiffOnly => self.diff_search_per_file_counts.values().sum(),
                            SearchScope::WholeRepo => self.text_search_results.total_matches,
                        };
                        if compact_toolbar {
                            format!("{} ({count})", icons::SEARCH)
                        } else {
                            format!("{} {} ({count})", icons::SEARCH, t("Buscar", "Search"))
                        }
                    }
                } else if compact_toolbar {
                    icons::SEARCH.to_string()
                } else {
                    format!("{} {}", icons::SEARCH, t("Buscar texto", "Search text"))
                };
                if ui
                    .selectable_label(has_active_query, search_btn_text)
                    .on_hover_text(if i18n::is_es() {
                        format!(
                            "Buscar texto en los cambios o en todo el proyecto [{CMD_KEY}+Shift+F]"
                        )
                    } else {
                        format!(
                            "Search text in changes or whole project [{CMD_KEY}+Shift+F]"
                        )
                    })
                    .clicked()
                {
                    self.active_view = MainWorkspaceView::TextSearch;
                    self.pending_focus_text_search = true;
                }
                if !self.text_search_query.is_empty()
                    && ui
                        .small_button(icons::CLOSE)
                        .on_hover_text(t("Limpiar búsqueda de texto", "Clear text search"))
                        .clicked()
                {
                    self.clear_text_search();
                }

            });

            let status_selected = if compact_toolbar {
                match self.status_filter.as_str() {
                    "M" => t("Mod (M)", "Mod (M)"),
                    "A" => t("Agr (A)", "Add (A)"),
                    "D" => t("Elim (D)", "Del (D)"),
                    "??" => t("Nuevos", "New"),
                    _ => t("Estado", "Status"),
                }
            } else {
                match self.status_filter.as_str() {
                    "M" => t("Modificados (M)", "Modified (M)"),
                    "A" => t("Agregados (A)", "Added (A)"),
                    "D" => t("Eliminados (D)", "Deleted (D)"),
                    "??" => t("Nuevos (??)", "Untracked (??)"),
                    _ => t("Todos los estados", "All statuses"),
                }
            };
            let status_width = if compact_toolbar { 92.0 } else { 132.0 };
            if ui.available_size_before_wrap().x < status_width {
                ui.end_row();
            }
            egui::ComboBox::from_id_salt("status_filter_combo")
                .selected_text(status_selected)
                .width(status_width)
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.status_filter,
                        "ALL".to_string(),
                        t("Todos los estados", "All statuses"),
                    );
                    ui.selectable_value(
                        &mut self.status_filter,
                        "M".to_string(),
                        t("Modificados (M)", "Modified (M)"),
                    );
                    ui.selectable_value(
                        &mut self.status_filter,
                        "A".to_string(),
                        t("Agregados (A)", "Added (A)"),
                    );
                    ui.selectable_value(
                        &mut self.status_filter,
                        "D".to_string(),
                        t("Eliminados (D)", "Deleted (D)"),
                    );
                    ui.selectable_value(
                        &mut self.status_filter,
                        "??".to_string(),
                        t("Nuevos sin seguimiento (??)", "Untracked (??)"),
                    );
                })
                .response
                .on_hover_text(t("Filtrar archivos por estado Git", "Filter files by Git status"));

            let ws_label = if compact_toolbar {
                "-w"
            } else {
                t("Ignorar espacios (-w)", "Ignore whitespace (-w)")
            };
            if ui
                .checkbox(&mut self.settings.ignore_whitespace, ws_label)
                .on_hover_text(t(
                    "Ignorar espacios en blanco al comparar (git diff -w)",
                    "Ignore whitespace when comparing (git diff -w)",
                ))
                .changed()
            {
                let _ = self.db.set_setting(
                    "ignore_whitespace",
                    &self.settings.ignore_whitespace.to_string(),
                );
                self.refresh_current_project(true, Some(ctx));
            }

            let wrap_label = if compact_toolbar {
                "Wrap"
            } else {
                t("Ajustar líneas", "Word wrap")
            };
            if ui
                .checkbox(&mut self.settings.word_wrap, wrap_label)
                .on_hover_text(t(
                    "Ajustar líneas largas automáticamente",
                    "Wrap long lines automatically",
                ))
                .changed()
            {
                let _ = self
                    .db
                    .set_setting("word_wrap", &self.settings.word_wrap.to_string());
            }

            let prev_view_mode = self.settings.diff_view_mode;
            egui::ComboBox::from_id_salt("toolbar_diff_view_mode")
                .width(if compact_toolbar { 76.0 } else { 96.0 })
                .selected_text(self.settings.diff_view_mode.short_label())
                .show_ui(ui, |ui| {
                    for mode in DiffViewMode::ALL {
                        ui.selectable_value(
                            &mut self.settings.diff_view_mode,
                            mode,
                            mode.label(),
                        );
                    }
                })
                .response
                .on_hover_text(t(
                    "Modo de visualización del diff (Automático usa Unificado en pantallas angostas)",
                    "Diff view mode (Automatic uses Unified on narrow screens)",
                ));
            if self.settings.diff_view_mode != prev_view_mode {
                self.draft_diff_view_mode = self.settings.diff_view_mode;
                let _ = self
                    .db
                    .set_setting("diff_view_mode", self.settings.diff_view_mode.as_str());
            }

            self.ensure_diff_match_counts();
            let filtered_indices = self.filtered_diff_indices();
            let all_collapsed = self.are_filtered_diffs_all_collapsed(&filtered_indices);
            let (icon, label, tooltip) = if all_collapsed {
                (icons::CHEVRON_RIGHT, t("Expandir todo", "Expand all"),
                    t("Expandir todas las tarjetas de diff", "Expand all diff cards"))
            } else {
                (icons::CHEVRON_DOWN, t("Colapsar todo", "Collapse all"),
                    t("Colapsar todas las tarjetas de diff", "Collapse all diff cards"))
            };
            let toggle_label = if compact_toolbar { icon.to_owned() } else { format!("{icon} {label}") };
            let stage_choices = [
                (StageFilter::All, t("Todos", "All")),
                (StageFilter::Unstaged, t("Pendientes", "Unstaged")),
                (StageFilter::Staged, t("Preparados", "Staged")),
            ];
            let label_width = |text: &str| {
                egui::WidgetText::from(text)
                    .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button)
                    .size().x
            };
            let mut group_width = label_width(&toggle_label) + 2.0 * ui.spacing().button_padding.x;
            if self.settings.show_staged_feature {
                // Include each button's padding, the two internal gaps, and the frame margin.
                let stage_width: f32 = stage_choices.iter().map(|(_, text)| label_width(text) + 2.0 * ui::tokens::SM).sum();
                group_width += stage_width + 2.0 * ui::tokens::XS + ui.spacing().item_spacing.x;
            }
            if ui.available_size_before_wrap().x < group_width {
                ui.end_row();
            }

            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(egui::Button::new(toggle_label).selected(all_collapsed))
                    .on_hover_text(tooltip)
                    .clicked()
                {
                    self.set_filtered_diffs_collapsed(&filtered_indices, !all_collapsed);
                }
                if self.settings.show_staged_feature {
                    ui::segmented(ui, &mut self.stage_filter, stage_choices);
                }
            });
        });
    }

    fn handle_merge_view_action(&mut self, ctx: &egui::Context, action: MergeViewAction) {
        match action {
            MergeViewAction::BackToChanges => {
                self.active_view = MainWorkspaceView::Changes;
            }
            MergeViewAction::SelectFile(rel) => {
                self.selected_conflict_file = Some(rel);
                self.active_conflict_idx = 0;
                self.pending_scroll_conflict = None;
                self.ensure_selected_conflict_loaded();
            }
            MergeViewAction::ReloadFile(rel) => {
                self.reload_conflict_file_from_disk(&rel);
            }
            MergeViewAction::SaveAndStage { rel_path, content } => {
                self.spawn_save_conflict_resolution(ctx, rel_path, content, true);
            }
            MergeViewAction::SaveDraftOnly { rel_path, content } => {
                self.spawn_save_conflict_resolution(ctx, rel_path, content, false);
            }
            MergeViewAction::ResolveDeleteModify {
                rel_path,
                resolution,
            } => {
                self.spawn_resolve_delete_modify(ctx, rel_path, resolution);
            }
            MergeViewAction::MarkResolvedWithoutWrite(rel) => {
                self.spawn_stage_file(ctx, rel);
            }
            MergeViewAction::OpenInEditor(rel) => {
                self.handle_card_action(ctx, DiffCardAction::OpenInEditor(rel));
            }
            MergeViewAction::OpenExplorer(rel) => {
                self.handle_card_action(ctx, DiffCardAction::OpenExplorer(rel));
            }
            MergeViewAction::CopyPath(rel) => {
                self.handle_card_action(ctx, DiffCardAction::CopyPath(rel));
            }
            MergeViewAction::ContinueOperation => {
                self.request_continue_merge(ctx);
            }
            MergeViewAction::AbortOperation => {
                self.confirm_abort_merge = true;
            }
        }
    }

    fn render_git_activity_banner(&self, ui: &mut egui::Ui, pal: &theme::ThemePalette) {
        if !self.is_running_git_action {
            return;
        }
        let label = self
            .running_git_action_label
            .as_deref()
            .unwrap_or_else(|| t("Ejecutando operación Git...", "Running Git operation..."));
        egui::Frame::NONE
            .fill(pal.card_selected_bg)
            .stroke(Stroke::new(1.0_f32, pal.card_selected_border))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(label).strong().color(pal.accent_blue));
                });
            });
        ui.add_space(4.0);
    }

    fn render_remote_sync_notice(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
    ) {
        if self.remote_sync_error.is_none() && self.remote_sync_fallback_cmd.is_none() {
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
                if let Some(err) = &self.remote_sync_error {
                    ui.label(RichText::new(err).small().color(pal.warn_box_fg));
                }
                if let Some(cmd) = &self.remote_sync_fallback_cmd {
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
            self.remote_sync_error = None;
            self.remote_sync_fallback_cmd = None;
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

    fn render_merge_banner(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &theme::ThemePalette,
    ) {
        if !self.merge_state.is_active() {
            return;
        }
        let conflict_count = self.merge_state.conflicted_files.len();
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
                    if let Some(src) = &self.merge_state.source_label {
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
                        if self.merge_state.operation.is_some()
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

                        if self.merge_state.operation.is_some() {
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
                            .small_button(format!(
                                "{} {}",
                                icons::CHEVRON_LEFT,
                                t("Volver a cambios", "Back to changes")
                            ))
                            .clicked()
                        {
                            back_to_changes = true;
                        }
                    });
                });
            });
        ui.add_space(4.0);

        if open_resolver {
            self.open_conflict_resolver_for(None);
        } else if back_to_changes {
            self.active_view = MainWorkspaceView::Changes;
        }
        if continue_op {
            self.request_continue_merge(ctx);
        }
        if abort_op {
            self.confirm_abort_merge = true;
        }
    }

    fn render_topbar_project_info(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        item: &ProjectItem,
        pal: &theme::ThemePalette,
        compact: bool,
    ) {
        let rec = &item.record;
        let repo_path = rec.path.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = ui::tokens::XS;
            ui.add(
                egui::Label::new(
                    RichText::new(project_display_title(rec, &self.cached_duplicate_names))
                        .heading(),
                )
                .truncate(),
            );
            if !rec.tag.is_empty() {
                let bg = parse_hex_color(&rec.color).unwrap_or(pal.ref_local_bg);
                ui::badge(ui, RichText::new(&rec.tag), bg, theme::readable_on(bg));
            }
            if let Some(branch) = &item.branch {
                let mut branches_hover = t(
                    "Gestionar ramas, tags y remotos (crear, renombrar, eliminar)",
                    "Manage branches, tags, and remotes (create, rename, delete)",
                )
                .to_string();
                if let (Some(rem), Some(url)) = (
                    self.branch_sync.default_remote.as_deref(),
                    self.branch_sync.default_remote_url.as_deref(),
                ) {
                    branches_hover.push_str(&format!("\n{rem}: {url}"));
                }
                if self.local_branches.len() > 1 {
                    let mut picked_branch = branch.clone();
                    let mut open_branch_mgr = false;
                    egui::ComboBox::from_id_salt("topbar_branch_switcher")
                        .selected_text(
                            RichText::new(format!("{} {branch}", icons::GIT_BRANCH))
                                .color(pal.accent_blue),
                        )
                        .show_ui(ui, |ui| {
                            for b in &self.local_branches {
                                ui.selectable_value(&mut picked_branch, b.clone(), b);
                            }
                            ui.separator();
                            if ui
                                .selectable_label(
                                    false,
                                    t("Gestionar ramas...", "Manage branches..."),
                                )
                                .clicked()
                            {
                                open_branch_mgr = true;
                            }
                        })
                        .response
                        .on_hover_text(t(
                            "Cambiar de rama local o gestionar ramas",
                            "Switch local branch or manage branches",
                        ));
                    if open_branch_mgr {
                        self.open_branches_modal(ctx);
                    } else if picked_branch != *branch && !self.is_running_git_action {
                        if self.working_files.is_empty() {
                            self.spawn_switch_branch(ctx, picked_branch, false);
                        } else {
                            self.confirm_switch_branch = Some(SwitchBranchConfirmState {
                                target_branch: picked_branch,
                                stash_first: true,
                            });
                        }
                    }
                    let ram_label = if compact {
                        icons::GIT_BRANCH
                    } else {
                        t("Ramas", "Branches")
                    };
                    if ui
                        .selectable_label(self.show_branches_modal, ram_label)
                        .on_hover_text(&branches_hover)
                        .clicked()
                    {
                        if self.show_branches_modal {
                            self.show_branches_modal = false;
                        } else {
                            self.open_branches_modal(ctx);
                        }
                    }
                } else {
                    if ui
                        .selectable_label(
                            self.show_branches_modal,
                            RichText::new(format!("{} {branch}", icons::GIT_BRANCH))
                                .color(pal.accent_blue),
                        )
                        .on_hover_text(&branches_hover)
                        .clicked()
                    {
                        if self.show_branches_modal {
                            self.show_branches_modal = false;
                        } else {
                            self.open_branches_modal(ctx);
                        }
                    }
                    if !compact
                        && ui
                            .selectable_label(self.show_branches_modal, t("Ramas", "Branches"))
                            .on_hover_text(&branches_hover)
                            .clicked()
                    {
                        if self.show_branches_modal {
                            self.show_branches_modal = false;
                        } else {
                            self.open_branches_modal(ctx);
                        }
                    }
                }
            }
            if ui
                .small_button(icons::EDIT)
                .on_hover_text(t("Editar alias y etiqueta", "Edit alias and tag"))
                .clicked()
            {
                self.open_edit_project_modal(rec);
            }
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                |ui| self.render_topbar_actions(ctx, ui, &repo_path, compact),
            );
        });
        ui.add(egui::Label::new(RichText::new(&rec.path).small().color(pal.text_muted)).truncate())
            .on_hover_text(&rec.path);
    }

    fn render_topbar_actions(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        repo_path: &str,
        compact: bool,
    ) {
        #[derive(Clone, Copy)]
        enum TopbarActionKind {
            Refresh,
            Explorer,
            Terminal,
            Shortcuts,
            Editor,
            Stash,
            Fetch,
            Pull,
            Push,
            Graph,
            History,
            Staged,
        }

        const ORDER: [TopbarActionKind; 12] = [
            TopbarActionKind::Refresh,
            TopbarActionKind::Explorer,
            TopbarActionKind::Terminal,
            TopbarActionKind::Shortcuts,
            TopbarActionKind::Editor,
            TopbarActionKind::Stash,
            TopbarActionKind::Graph,
            TopbarActionKind::History,
            TopbarActionKind::Staged,
            TopbarActionKind::Fetch,
            TopbarActionKind::Pull,
            TopbarActionKind::Push,
        ];

        use TopbarActionKind::*;
        let has_remote_actions =
            self.settings.enable_remote_branch_actions && self.branch_sync.has_remote();
        let has_terminal = self.settings.has_terminal_button();
        let has_editor = self.settings.resolved_editor().is_some();
        let mut previous_group = None;
        for kind in ORDER.into_iter().rev() {
            let group = match kind {
                Refresh | Explorer | Terminal | Shortcuts | Editor => 0,
                Stash | Graph | History | Staged => 1,
                Fetch | Pull | Push => 2,
            };
            let visible = match kind {
                Terminal => has_terminal,
                Editor => has_editor,
                Fetch | Pull | Push => has_remote_actions,
                Staged => self.settings.show_staged_feature,
                _ => true,
            };
            if !visible {
                continue;
            }
            if previous_group.is_some_and(|previous| previous != group) {
                ui::toolbar::toolbar_divider(ui);
            }
            previous_group = Some(group);

            match kind {
                TopbarActionKind::Staged => {
                    if self.settings.show_staged_feature {
                        let staged_count =
                            self.working_files.iter().filter(|f| f.is_staged()).count();
                        let label = if compact {
                            format!("{} {staged_count}", icons::GIT_COMMIT)
                        } else {
                            format!(
                                "{} {} ({staged_count})",
                                icons::GIT_COMMIT,
                                t("Preparados", "Staged")
                            )
                        };
                        if ui
                            .add(ui::Button::toggle(label, self.show_staged_panel))
                            .on_hover_text(t(
                                "Mostrar u ocultar lista de archivos preparados y commit",
                                "Show or hide staged files list and commit panel",
                            ))
                            .clicked()
                        {
                            self.show_staged_panel = !self.show_staged_panel;
                        }
                    }
                }
                TopbarActionKind::Fetch => {
                    if self.settings.enable_remote_branch_actions && self.branch_sync.has_remote() {
                        let label = if compact {
                            icons::CLOUD_DOWNLOAD.to_string()
                        } else {
                            format!("{} Fetch", icons::CLOUD_DOWNLOAD)
                        };
                        let enabled = !self.is_running_git_action;
                        let resp =
                            ui.add_enabled(enabled, ui::toolbar::toolbar_button(label, compact));
                        let clicked = if enabled {
                            resp.on_hover_text(t(
                                "Actualizar todos los remotos (git fetch --all --prune)",
                                "Fetch all remotes (git fetch --all --prune)",
                            ))
                            .clicked()
                        } else {
                            resp.on_disabled_hover_text(t(
                                "Operación Git en curso...",
                                "Git action in progress...",
                            ));
                            false
                        };
                        if clicked {
                            self.spawn_fetch_remote_prune(ctx, true);
                        }
                    }
                }
                TopbarActionKind::Pull => {
                    if self.settings.enable_remote_branch_actions && self.branch_sync.has_remote() {
                        let behind = self.branch_sync.behind;
                        let label = if compact {
                            if behind > 0 {
                                format!("{} {behind}", icons::ARROW_DOWN)
                            } else {
                                icons::ARROW_DOWN.to_string()
                            }
                        } else if behind > 0 {
                            format!("{} Pull ({behind})", icons::ARROW_DOWN)
                        } else {
                            format!("{} Pull", icons::ARROW_DOWN)
                        };
                        let enabled = !self.is_running_git_action
                            && !self.merge_state.is_active()
                            && !self.branch_sync.branch.is_empty();
                        let disabled_reason = if self.branch_sync.branch.is_empty() {
                            t(
                                "HEAD separado (detached HEAD): cambia a una rama para hacer Pull",
                                "Detached HEAD: switch to a branch to Pull",
                            )
                            .to_string()
                        } else if self.merge_state.is_active() {
                            t(
                                "Resuelve o aborta el merge/rebase en curso antes de hacer Pull",
                                "Resolve or abort the active merge/rebase before pulling",
                            )
                            .to_string()
                        } else {
                            t("Operación Git en curso...", "Git action in progress...").to_string()
                        };
                        let target_desc = self
                            .branch_sync
                            .upstream
                            .as_deref()
                            .or(self.branch_sync.default_remote.as_deref())
                            .unwrap_or("remote");
                        let hover_tip = if behind > 0 {
                            if i18n::is_es() {
                                format!(
                                    "Descargar {behind} commit(s) pendiente(s) desde {target_desc} (git pull)"
                                )
                            } else {
                                format!(
                                    "Download {behind} incoming commit(s) from {target_desc} (git pull)"
                                )
                            }
                        } else if i18n::is_es() {
                            format!("Descargar cambios desde {target_desc} (git pull)")
                        } else {
                            format!("Pull changes from {target_desc} (git pull)")
                        };
                        let resp =
                            ui.add_enabled(enabled, ui::toolbar::toolbar_button(label, compact));
                        let clicked = if enabled {
                            resp.on_hover_text(hover_tip).clicked()
                        } else {
                            resp.on_disabled_hover_text(disabled_reason);
                            false
                        };
                        if clicked {
                            self.confirm_pull = Some(PullConfirmState { rebase: false });
                        }
                    }
                }
                TopbarActionKind::Push => {
                    if self.settings.enable_remote_branch_actions && self.branch_sync.has_remote() {
                        let ahead = self.branch_sync.ahead;
                        let label = if compact {
                            if ahead > 0 {
                                format!("{} {ahead}", icons::ARROW_UP)
                            } else {
                                icons::ARROW_UP.to_string()
                            }
                        } else if ahead > 0 {
                            format!("{} Push ({ahead})", icons::ARROW_UP)
                        } else {
                            format!("{} Push", icons::ARROW_UP)
                        };
                        let enabled = !self.is_running_git_action
                            && !self.merge_state.is_active()
                            && !self.branch_sync.branch.is_empty();
                        let disabled_reason = if self.branch_sync.branch.is_empty() {
                            t(
                                "HEAD separado (detached HEAD): cambia a una rama para hacer Push",
                                "Detached HEAD: switch to a branch to Push",
                            )
                            .to_string()
                        } else if self.merge_state.is_active() {
                            t(
                                "Resuelve o aborta el merge/rebase en curso antes de hacer Push",
                                "Resolve or abort the active merge/rebase before pushing",
                            )
                            .to_string()
                        } else {
                            t("Operación Git en curso...", "Git action in progress...").to_string()
                        };
                        let target_desc = self
                            .branch_sync
                            .upstream
                            .as_deref()
                            .or(self.branch_sync.default_remote.as_deref())
                            .unwrap_or("remote");
                        let hover_tip = if self.branch_sync.upstream.is_none() {
                            if i18n::is_es() {
                                format!(
                                    "Publicar rama '{}' en {target_desc} (git push -u)",
                                    self.branch_sync.branch
                                )
                            } else {
                                format!(
                                    "Publish branch '{}' to {target_desc} (git push -u)",
                                    self.branch_sync.branch
                                )
                            }
                        } else if ahead > 0 {
                            if i18n::is_es() {
                                format!(
                                    "Subir {ahead} commit(s) local(es) a {target_desc} (git push)"
                                )
                            } else {
                                format!("Push {ahead} local commit(s) to {target_desc} (git push)")
                            }
                        } else if i18n::is_es() {
                            format!("Subir cambios a {target_desc} (git push)")
                        } else {
                            format!("Push changes to {target_desc} (git push)")
                        };
                        let resp =
                            ui.add_enabled(enabled, ui::toolbar::toolbar_button(label, compact));
                        let clicked = if enabled {
                            resp.on_hover_text(hover_tip).clicked()
                        } else {
                            resp.on_disabled_hover_text(disabled_reason);
                            false
                        };
                        if clicked {
                            let set_up = if self.branch_sync.upstream.is_none() {
                                self.branch_sync.default_remote.clone()
                            } else {
                                None
                            };
                            self.confirm_push = Some(PushConfirmState {
                                set_upstream_remote: set_up,
                                follow_tags: false,
                            });
                        }
                    }
                }
                TopbarActionKind::Graph => {
                    let is_active = self.active_view == MainWorkspaceView::BranchGraph;
                    let label = if compact {
                        icons::GIT_BRANCH.to_string()
                    } else {
                        format!("{} {}", icons::GIT_BRANCH, t("Grafo", "Graph"))
                    };
                    if ui
                        .add(ui::Button::toggle(label, is_active))
                        .on_hover_text(t(
                            "Modo visual de ramas y commits (Grafo Git)",
                            "Visual branch and commit graph",
                        ))
                        .clicked()
                    {
                        if is_active {
                            self.active_view = MainWorkspaceView::Changes;
                        } else {
                            self.active_view = MainWorkspaceView::BranchGraph;
                            self.spawn_graph_load(ctx);
                        }
                    }
                }
                TopbarActionKind::History => {
                    let label = if compact {
                        icons::HISTORY.to_string()
                    } else {
                        format!("{} {}", icons::HISTORY, t("Historial", "History"))
                    };
                    if ui
                        .add(ui::Button::toggle(label, self.show_history_modal))
                        .on_hover_text(t(
                            "Ver historial de commits (Git Log), rollback y respaldos",
                            "View commit history (Git Log), rollback, and backups",
                        ))
                        .clicked()
                    {
                        self.open_history_modal(ctx);
                    }
                }
                TopbarActionKind::Stash => {
                    if !self.working_files.is_empty() {
                        let label = if compact {
                            icons::ARCHIVE.to_string()
                        } else {
                            format!("{} Stash", icons::ARCHIVE)
                        };
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::toolbar::toolbar_button(label, compact),
                            )
                            .on_hover_text(t(
                                "Guardar cambios locales en un respaldo (Stash)",
                                "Save local changes to a backup (Stash)",
                            ))
                            .clicked()
                        {
                            self.draft_stash_message.clear();
                            self.draft_stash_include_untracked = true;
                            self.show_stash_create_modal = true;
                        }
                    }
                }
                TopbarActionKind::Editor => {
                    if let Some((editor_name, editor_cmd, editor_args)) =
                        self.settings.resolved_editor()
                    {
                        let label = if compact {
                            icons::LINK_EXTERNAL.to_string()
                        } else if i18n::is_es() {
                            format!("{} Abrir en {editor_name}", icons::LINK_EXTERNAL)
                        } else {
                            format!("{} Open in {editor_name}", icons::LINK_EXTERNAL)
                        };
                        let hover = if i18n::is_es() {
                            format!("Abrir en {editor_name} ({editor_cmd})")
                        } else {
                            format!("Open in {editor_name} ({editor_cmd})")
                        };
                        if ui
                            .add(ui::toolbar::toolbar_button(label, compact))
                            .on_hover_text(hover)
                            .clicked()
                        {
                            if let Err(e) =
                                git::open_in_editor(&editor_cmd, &editor_args, repo_path)
                            {
                                self.error = Some(e);
                            }
                        }
                    }
                }
                TopbarActionKind::Terminal => {
                    if self.settings.has_terminal_button() {
                        let term_hint = t("Abrir en terminal", "Open in terminal");
                        let label = if compact {
                            icons::TERMINAL.to_string()
                        } else {
                            format!("{} Terminal", icons::TERMINAL)
                        };
                        if ui
                            .add(ui::toolbar::toolbar_button(label, compact))
                            .on_hover_text(term_hint)
                            .clicked()
                        {
                            if let Err(e) = git::open_in_terminal(
                                self.settings.terminal_preset,
                                &self.settings.terminal_custom_command,
                                &self.settings.terminal_custom_args,
                                repo_path,
                            ) {
                                self.error = Some(e);
                            }
                        }
                    }
                }
                TopbarActionKind::Shortcuts => {
                    let label = if compact {
                        icons::ZAP.to_string()
                    } else {
                        format!("{} {}", icons::ZAP, t("Atajos", "Shortcuts"))
                    };
                    if ui
                        .add(ui::Button::toggle(label, self.show_shortcuts_modal))
                        .on_hover_text(t(
                            "Atajos de comandos Git guardados",
                            "Saved Git command shortcuts",
                        ))
                        .clicked()
                    {
                        self.show_shortcuts_modal = !self.show_shortcuts_modal;
                        if self.show_shortcuts_modal {
                            self.git_shortcuts = self.db.list_git_shortcuts();
                            self.shortcuts_error = None;
                        }
                    }
                }
                TopbarActionKind::Explorer => {
                    let fm = file_manager_label();
                    let label = if compact {
                        icons::FOLDER_OPENED.to_string()
                    } else {
                        format!("{} {fm}", icons::FOLDER_OPENED)
                    };
                    let hover = if i18n::is_es() {
                        format!("Abrir carpeta del proyecto en {fm}")
                    } else {
                        format!("Open project folder in {fm}")
                    };
                    if ui
                        .add(ui::toolbar::toolbar_button(label, compact))
                        .on_hover_text(hover)
                        .clicked()
                    {
                        git::open_in_explorer(repo_path);
                    }
                }
                TopbarActionKind::Refresh => {
                    if ui
                        .add(ui::toolbar::toolbar_button(icons::REFRESH, true))
                        .on_hover_text(t("Refrescar cambios", "Refresh changes"))
                        .clicked()
                    {
                        self.refresh_current_project(true, Some(ctx));
                        if self.active_view == MainWorkspaceView::BranchGraph {
                            self.spawn_graph_load(ctx);
                        }
                    }
                }
            }
        }
    }

    fn render_working_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let pal = theme::palette(self.settings.theme);

        ui.horizontal(|ui| {
            let count = self.working_files.len();
            let header_text = if i18n::is_es() {
                format!("Archivos modificados ({count})")
            } else {
                format!("Modified files ({count})")
            };
            ui.strong(header_text);
            if self.is_loading_repo {
                ui.spinner();
                ui.label(
                    RichText::new(t("Cargando cambios...", "Loading changes..."))
                        .color(pal.text_muted),
                );
            } else if count == 0 {
                ui.label(
                    RichText::new(t("— Working tree limpio", "— Clean working tree"))
                        .color(pal.text_muted),
                );
            } else if ui.small_button(t("Ver todos", "View all")).clicked() {
                self.show_files_dialog = true;
            }
        });
        ui.add_space(4.0);

        if self.settings.show_staged_feature {
            let unstaged_paths: Vec<String> = self
                .working_files
                .iter()
                .filter(|file| file.is_unstaged() || file.index_status == '?')
                .map(|file| file.path.clone())
                .collect();
            let selected_count = self.selected_stage_files.len();
            if !unstaged_paths.is_empty() || selected_count > 0 {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::tokens::XS;
                    if selected_count > 0 {
                        ui.label(
                            RichText::new(if i18n::is_es() {
                                format!("{selected_count} seleccionados")
                            } else {
                                format!("{selected_count} selected")
                            })
                            .small()
                            .color(pal.text_muted),
                        );
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::Button::primary(
                                    if i18n::is_es() {
                                        format!("{} Preparar selección", icons::ADD)
                                    } else {
                                        format!("{} Stage selection", icons::ADD)
                                    },
                                    &pal,
                                )
                                .compact(),
                            )
                            .clicked()
                        {
                            self.spawn_stage_selected(ctx);
                        }
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::Button::new(
                                    t("Limpiar selección", "Clear selection"),
                                    ui::Variant::Ghost,
                                )
                                .compact(),
                            )
                            .clicked()
                        {
                            self.selected_stage_files.clear();
                        }
                    }
                    let all_selected = unstaged_paths
                        .iter()
                        .all(|path| self.selected_stage_files.contains(path));
                    if !unstaged_paths.is_empty() && !all_selected {
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                ui::Button::new(
                                    t("Seleccionar pendientes", "Select unstaged files"),
                                    ui::Variant::Secondary,
                                )
                                .compact(),
                            )
                            .clicked()
                        {
                            self.selected_stage_files
                                .extend(unstaged_paths.iter().cloned());
                        }
                    }
                });
                ui.add_space(2.0);
            }
        }

        self.ensure_diff_match_counts();

        let filtered_indices = self.filtered_diff_indices();
        let total_filtered = filtered_indices.len();
        let visible_slice_len = self.visible_working_count.min(total_filtered);
        let visible: Vec<&FileDiff> = filtered_indices[..visible_slice_len]
            .iter()
            .map(|&idx| &self.working_file_diffs[idx])
            .collect();

        let empty_hint = if self.is_loading_repo {
            t("Cargando diferencias...", "Loading diffs...")
        } else {
            t("Sin diferencias para mostrar.", "No diffs to display.")
        };
        let editor_label = self.settings.resolved_editor().map(|(name, _, _)| name);
        let avail_w = ui.available_width();
        let effective_unified = self.settings.diff_view_mode.resolve_unified(avail_w);
        let compact_cards = self.settings.toolbar_density.resolve_compact_cards(avail_w);

        let mut action = None;
        let search_counts_ref = if self.text_search_query.trim().is_empty() {
            None
        } else {
            Some(&self.diff_search_per_file_counts)
        };
        ScrollArea::vertical().show(ui, |ui| {
            let opts = DiffRenderOptions {
                word_wrap: self.settings.word_wrap,
                unified_mode: effective_unified,
                default_collapsed: self.default_collapsed,
                compact_buttons: compact_cards,
                inline_header_actions: true,
                git_action_busy: self.is_running_git_action,
                show_stage_actions: self.settings.show_staged_feature,
                selected_stage_files: &self.selected_stage_files,
                allow_discard: true,
                editor_label: editor_label.as_deref(),
                search_query: &self.text_search_query,
                search_case_sensitive: self.text_search_options.case_sensitive,
                search_whole_word: self.text_search_options.whole_word,
                search_match_counts: search_counts_ref,
                scroll_to_card: self.pending_scroll_to_file.as_ref(),
                scroll_salt_prefix: "hscroll",
                left_title: t("Archivo previo", "Previous file"),
                right_title: t("Archivo cambiado", "Changed file"),
                copied_path: &self.copied_path,
                empty_hint,
            };
            action = diff_view::render_file_cards(
                ui,
                &visible,
                &mut self.collapsed_files,
                &mut self.expanded_large_files,
                &pal,
                &opts,
            );
            if visible_slice_len < total_filtered {
                let rem = total_filtered - visible_slice_len;
                let more_lbl = if i18n::is_es() {
                    format!("Cargar más ({rem} restantes)")
                } else {
                    format!("Load more ({rem} remaining)")
                };
                if ui.button(more_lbl).clicked() {
                    self.visible_working_count += self.settings.diff_page_size;
                }
            }
        });

        if let Some(act) = action {
            self.handle_card_action(ctx, act);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_commit_box(
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        commit_message: &mut String,
        commit_amend: &mut bool,
        staged_count: usize,
        is_running_git_action: bool,
        pal: &theme::ThemePalette,
        commit_clicked: &mut bool,
        amend_toggled_on: &mut bool,
    ) {
        ui.add_space(6.0);
        ui.label(ui::typography::section("Commit"));
        ui.add_space(4.0);
        let msg_hint = if i18n::is_es() {
            format!("Escribe el mensaje de commit... ({CMD_KEY}+Enter para confirmar)")
        } else {
            format!("Write commit message... ({CMD_KEY}+Enter to commit)")
        };
        let msg_resp = ui.add(
            egui::TextEdit::multiline(commit_message)
                .id(egui::Id::new("commit_message_input"))
                .hint_text(msg_hint)
                .margin(egui::Margin::same(ui::tokens::SM as i8))
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        if ui
            .checkbox(
                commit_amend,
                t(
                    "Enmendar último commit (--amend)",
                    "Amend last commit (--amend)",
                ),
            )
            .on_hover_text(t(
                "Reemplaza el último commit local combinando los cambios preparados",
                "Replace the last local commit combining staged changes",
            ))
            .changed()
            && *commit_amend
            && commit_message.trim().is_empty()
        {
            *amend_toggled_on = true;
        }
        ui.add_space(4.0);
        let can_commit = (staged_count > 0 || *commit_amend)
            && !commit_message.trim().is_empty()
            && !is_running_git_action;
        if msg_resp.has_focus()
            && can_commit
            && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
        {
            *commit_clicked = true;
        }
        ui.horizontal(|ui| {
            let btn_text = if *commit_amend {
                format!(
                    "{} {} ({staged_count})",
                    icons::GIT_COMMIT,
                    t("Enmendar", "Amend")
                )
            } else {
                format!("{} Commit ({staged_count})", icons::GIT_COMMIT)
            };
            let commit_btn = ui::Button::primary(btn_text, pal).loading(is_running_git_action);
            if ui.add_enabled(can_commit, commit_btn).clicked() {
                *commit_clicked = true;
            }
        });
        ui.add_space(4.0);
    }

    fn render_staged_panel(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);
        let staged_files: Vec<&WorkingFile> = self
            .working_files
            .iter()
            .filter(|f| f.is_staged())
            .collect();
        let staged_count = staged_files.len();
        let has_unstaged = self
            .working_files
            .iter()
            .any(|f| f.is_unstaged() || (f.index_status == '?' && f.worktree_status == '?'));

        let mut unstage_target: Option<String> = None;
        let mut stage_all_clicked = false;
        let mut unstage_all_clicked = false;
        let mut commit_clicked = false;
        let mut amend_toggled_on = false;
        let mut toggle_list_collapsed = false;
        let files_collapsed = self.settings.staged_files_collapsed;
        let screen = ctx.screen_rect();
        let narrow = screen.width() < ui::tokens::STAGE_DIALOG_BREAKPOINT;
        let max_panel_w = (screen.width() * 0.34).max(220.0);
        let mut render_commit = |ui: &mut egui::Ui| {
            Self::render_commit_box(
                ui,
                ctx,
                &mut self.commit_message,
                &mut self.commit_amend,
                staged_count,
                self.is_running_git_action,
                &pal,
                &mut commit_clicked,
                &mut amend_toggled_on,
            );
        };
        let render_panel = |ui: &mut egui::Ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let toggle_icon = if files_collapsed {
                    icons::CHEVRON_RIGHT
                } else {
                    icons::CHEVRON_DOWN
                };
                let toggle_tip = t("Plegar o desplegar la lista", "Collapse or expand the list");
                if ui
                    .add(ui::Button::icon(toggle_icon, toggle_tip).compact())
                    .clicked()
                {
                    toggle_list_collapsed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            ui::Button::icon(icons::CLOSE, t("Ocultar panel", "Hide panel"))
                                .compact(),
                        )
                        .clicked()
                    {
                        self.show_staged_panel = false;
                    }
                    ui::badge(
                        ui,
                        staged_count.to_string(),
                        pal.staged_badge_bg,
                        pal.staged_badge_fg,
                    );
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(ui::typography::section(t("Preparados", "Staged")))
                                .truncate(),
                        );
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                if has_unstaged
                    && ui
                        .add_enabled(
                            !self.is_running_git_action,
                            ui::Button::new(
                                t("Agregar todos", "Stage all"),
                                ui::Variant::Secondary,
                            )
                            .compact(),
                        )
                        .on_hover_text("git add -A")
                        .clicked()
                {
                    stage_all_clicked = true;
                }
                if staged_count > 0
                    && ui
                        .add_enabled(
                            !self.is_running_git_action,
                            ui::Button::new(t("Quitar todos", "Unstage all"), ui::Variant::Ghost)
                                .compact(),
                        )
                        .clicked()
                {
                    unstage_all_clicked = true;
                }
            });
            ui.add_space(ui::tokens::SM);

            if files_collapsed {
                let summary_text = if staged_count == 0 {
                    t(
                        "Sin archivos en stage (lista colapsada)",
                        "No staged files (list collapsed)",
                    )
                    .to_string()
                } else if i18n::is_es() {
                    format!("Lista colapsada — {staged_count} archivo(s) preparado(s)")
                } else {
                    format!("List collapsed — {staged_count} staged file(s)")
                };
                if ui
                    .selectable_label(
                        false,
                        RichText::new(summary_text).small().color(pal.text_muted),
                    )
                    .on_hover_text(t(
                        "Haz clic para mostrar la lista de archivos preparados",
                        "Click to show the staged files list",
                    ))
                    .clicked()
                {
                    toggle_list_collapsed = true;
                }
            } else {
                if !narrow {
                    egui::TopBottomPanel::bottom("commit_box_panel")
                        .show_separator_line(true)
                        .show_inside(ui, &mut render_commit);
                }
                if staged_files.is_empty() {
                    ui.label(
                        RichText::new(t("No hay archivos preparados.", "No staged files."))
                            .color(pal.text_muted),
                    );
                } else {
                    let list_height = if narrow {
                        screen.height() * 0.24
                    } else {
                        f32::INFINITY
                    };
                    ScrollArea::vertical().max_height(list_height).show_rows(
                        ui,
                        ui::tokens::COMPACT_HEIGHT,
                        staged_count,
                        |ui, range| {
                            for (row_idx, f) in staged_files[range.clone()].iter().enumerate() {
                                let row_fill = if ui.visuals().dark_mode {
                                    Color32::TRANSPARENT
                                } else if (range.start + row_idx) % 2 == 0 {
                                    pal.card_bg
                                } else {
                                    pal.sub_box_bg
                                };
                                let row_stroke = if ui.visuals().dark_mode {
                                    Stroke::NONE
                                } else {
                                    Stroke::new(1.0_f32, pal.card_border)
                                };
                                egui::Frame::NONE
                                    .fill(row_fill)
                                    .stroke(row_stroke)
                                    .corner_radius(ui::tokens::CONTROL_RADIUS)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = ui::tokens::XS;
                                            if ui
                                                .add_enabled(
                                                    !self.is_running_git_action,
                                                    ui::Button::icon(
                                                        icons::REMOVE,
                                                        t("Quitar de preparados", "Unstage file"),
                                                    )
                                                    .compact(),
                                                )
                                                .clicked()
                                            {
                                                unstage_target = Some(f.path.clone());
                                            }
                                            let name = Path::new(&f.path)
                                                .file_name()
                                                .map(|name| name.to_string_lossy())
                                                .unwrap_or_else(|| f.path.as_str().into());
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui::file_status(
                                                        ui,
                                                        &f.staged_status_label(),
                                                        &pal,
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::left_to_right(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(RichText::new(
                                                                    name,
                                                                ))
                                                                .truncate(),
                                                            )
                                                            .on_hover_text(&f.path);
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    });
                            }
                        },
                    );
                }
            }
            if files_collapsed || narrow {
                ui.separator();
                render_commit(ui);
            }
        };

        if narrow {
            ui::dialog(t("Stage y commit", "Stage and commit"))
                .id(egui::Id::new("narrow_staged_panel"))
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-8.0, 8.0))
                .default_width(240.0)
                .max_height((screen.height() - 70.0).max(100.0))
                .vscroll(true)
                .resizable(false)
                .show(ctx, render_panel);
        } else {
            egui::SidePanel::right("staged_panel")
                .default_width(268.0)
                .min_width(220.0)
                .max_width(max_panel_w)
                .show(ctx, render_panel);
        }

        if toggle_list_collapsed {
            self.toggle_staged_files_collapsed();
        }
        if amend_toggled_on {
            if let Some(proj) = self.selected_project() {
                if let Ok(last_msg) = git::get_last_commit_message(&proj.record.path) {
                    self.commit_message = last_msg;
                }
            }
        }
        if let Some(path) = unstage_target {
            self.spawn_unstage_file(ctx, path);
        } else if stage_all_clicked {
            self.spawn_stage_all(ctx);
        } else if unstage_all_clicked {
            self.spawn_unstage_all(ctx);
        } else if commit_clicked {
            self.spawn_commit(ctx);
        }
    }

    fn render_modals(&mut self, ctx: &egui::Context) {
        self.render_files_modal(ctx);
        self.render_settings_modal(ctx);
        self.render_project_modal(ctx);
        self.render_confirm_delete_modal(ctx);
        self.render_history_modal(ctx);
        self.render_commit_detail_modal(ctx);
        self.render_rollback_confirm_modal(ctx);
        self.render_revert_confirm_modal(ctx);
        self.render_cherry_pick_confirm_modal(ctx);
        self.render_drop_stash_confirm_modal(ctx);
        self.render_discard_confirm_modal(ctx);
        self.render_stash_create_modal(ctx);
        self.render_switch_branch_confirm_modal(ctx);
        self.render_pull_confirm_modal(ctx);
        self.render_push_confirm_modal(ctx);
        self.render_merge_branch_confirm_modal(ctx);
        self.render_finish_merge_modal(ctx);
        self.render_abort_merge_confirm_modal(ctx);
        self.render_branches_modal(ctx);
        self.render_create_branch_modal(ctx);
        self.render_rename_branch_modal(ctx);
        self.render_delete_branch_modal(ctx);
        self.render_create_tag_modal(ctx);
        self.render_delete_tag_modal(ctx);
        self.render_push_tag_confirm_modal(ctx);
        self.render_remote_form_modal(ctx);
        self.render_delete_remote_confirm_modal(ctx);
        self.render_shortcuts_modal(ctx);
        self.render_shortcut_form_modal(ctx);
        self.render_delete_shortcut_confirm_modal(ctx);
        self.render_clear_shortcuts_confirm_modal(ctx);
    }

    fn render_files_modal(&mut self, ctx: &egui::Context) {
        if !self.show_files_dialog {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_files_dialog;
        let mut copy_req: Option<String> = None;
        let mut jump_to_file: Option<String> = None;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let scroll_h = (max_h - 85.0).clamp(120.0, 420.0);

        let files_title = if i18n::is_es() {
            format!("Archivos modificados ({})", self.working_files.len())
        } else {
            format!("Modified files ({})", self.working_files.len())
        };
        ui::dialog(files_title)
            .id(egui::Id::new("modified_files_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .default_width(640.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(t(
                        "Haz clic en cualquier archivo para ir directamente a su diff.",
                        "Click any file to jump directly to its diff.",
                    ))
                    .small()
                    .color(pal.text_muted),
                );
                ui.add_space(4.0);
                ScrollArea::vertical().max_height(scroll_h).show(ui, |ui| {
                    for f in &self.working_files {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&f.status).monospace().strong());
                            if ui
                                .selectable_label(false, &f.path)
                                .on_hover_text(t(
                                    "Ir al diff de este archivo",
                                    "Go to this file's diff",
                                ))
                                .clicked()
                            {
                                jump_to_file = Some(f.path.clone());
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button(icons::COPY)
                                        .on_hover_text(t("Copiar ruta", "Copy path"))
                                        .clicked()
                                    {
                                        copy_req = Some(f.path.clone());
                                    }
                                },
                            );
                        });
                        ui.separator();
                    }
                });
            });
        self.show_files_dialog = open;
        if let Some(p) = copy_req {
            self.handle_card_action(ctx, DiffCardAction::CopyPath(p));
        }
        if let Some(target_path) = jump_to_file {
            self.show_files_dialog = false;
            // Ensure active filters do not hide the clicked file
            self.file_filter.clear();
            self.filter_diff_cards_by_search = false;
            self.status_filter = "ALL".to_string();
            self.stage_filter = StageFilter::All;

            if let Some(idx) = self
                .working_file_diffs
                .iter()
                .position(|d| d.file_path == target_path)
            {
                let key = (
                    self.working_file_diffs[idx].is_staged,
                    self.working_file_diffs[idx].file_path.clone(),
                );
                self.collapsed_files.insert(key.clone(), false);
                if idx >= self.visible_working_count {
                    self.visible_working_count = idx + 1;
                }
                self.pending_scroll_to_file = Some(key);
            } else {
                self.show_toast(t(
                    "Este archivo no tiene vista previa de diff disponible",
                    "This file has no diff preview available",
                ));
            }
        }
    }

    fn render_project_modal(&mut self, ctx: &egui::Context) {
        let Some(mode) = self.project_modal.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let (title, proj_name, proj_path, dup_warning) = match &mode {
            ProjectModalMode::Add {
                path,
                name,
                duplicate_name_warning,
            } => (
                t("Agregar proyecto", "Add project"),
                name.as_str(),
                path.as_str(),
                *duplicate_name_warning,
            ),
            ProjectModalMode::Edit(rec) => (
                t("Editar proyecto", "Edit project"),
                rec.name.as_str(),
                rec.path.as_str(),
                false,
            ),
        };

        let mut open = true;
        let mut save_clicked = false;
        let mut clear_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        ui::dialog(title)
            .id(egui::Id::new("project_form_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .resizable(false)
            .default_width(400.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(if i18n::is_es() {
                    format!("Carpeta original: {proj_name}")
                } else {
                    format!("Original folder: {proj_name}")
                });
                ui.label(RichText::new(proj_path).small().color(pal.text_muted));

                if dup_warning {
                    ui.add_space(6.0);
                    egui::Frame::NONE
                        .fill(pal.warn_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                        .corner_radius(4.0)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(t(
                                    "Ya tienes otro proyecto con este mismo nombre. Te sugerimos asignarle un alias para distinguirlos.",
                                    "You already have another project with this name. Consider assigning an alias to tell them apart.",
                                ))
                                .small()
                                .color(pal.warn_box_fg),
                            );
                        });
                }

                ui.add_space(6.0);
                ui.label(t("Alias (opcional):", "Alias (optional):"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_alias)
                        .hint_text(t("Ej. Frontend - Cliente A", "e.g. Frontend - Client A"))
                        .desired_width(f32::INFINITY),
                );

                ui.label(t("Etiqueta (opcional):", "Tag (optional):"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_tag)
                        .hint_text(t("Ej. Trabajo, Personal, Prod...", "e.g. Work, Personal, Prod..."))
                        .desired_width(f32::INFINITY),
                );

                ui.label(t("Color identificativo:", "Accent color:"));
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            self.draft_color.is_empty(),
                            format!("{} {}", icons::CLOSE, t("Ninguno", "None")),
                        )
                        .clicked()
                    {
                        self.draft_color.clear();
                    }
                    for hex in PRESET_COLORS {
                        let c = parse_hex_color(hex).unwrap_or(Color32::GRAY);
                        let selected = self.draft_color == hex;
                        let btn = egui::Button::new("   ")
                            .fill(c)
                            .stroke(if selected {
                                Stroke::new(2.0_f32, Color32::WHITE)
                            } else {
                                Stroke::NONE
                            });
                        if ui.add(btn).clicked() {
                            self.draft_color = hex.to_string();
                        }
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    let save_label = match &mode {
                        ProjectModalMode::Add { .. } => t("Agregar", "Add"),
                        ProjectModalMode::Edit(_) => t("Guardar", "Save"),
                    };
                    if ui.button(save_label).clicked() {
                        save_clicked = true;
                    }
                    if matches!(mode, ProjectModalMode::Edit(_))
                        && ui
                            .button(t("Limpiar alias/etiqueta", "Clear alias/tag"))
                            .clicked()
                    {
                        clear_clicked = true;
                    }
                    if ui.button(t("Cancelar", "Cancel")).clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if save_clicked {
            match mode {
                ProjectModalMode::Add { path, name, .. } => {
                    match self.db.add_project(
                        &path,
                        &name,
                        &self.draft_alias,
                        &self.draft_tag,
                        &self.draft_color,
                    ) {
                        Ok(new_proj) => {
                            self.reload_projects();
                            self.select_project(new_proj.id, Some(ctx));
                            self.project_modal = None;
                            self.show_toast(t("Proyecto agregado", "Project added"));
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.project_modal = None;
                        }
                    }
                }
                ProjectModalMode::Edit(rec) => {
                    if let Err(e) = self.db.update_project_metadata(
                        rec.id,
                        &self.draft_alias,
                        &self.draft_tag,
                        &self.draft_color,
                    ) {
                        self.error = Some(e);
                    } else {
                        self.reload_projects();
                    }
                    self.project_modal = None;
                }
            }
        } else if clear_clicked {
            if let ProjectModalMode::Edit(rec) = mode {
                if let Err(e) = self.db.update_project_metadata(rec.id, "", "", "") {
                    self.error = Some(e);
                } else {
                    self.reload_projects();
                }
            }
            self.project_modal = None;
        } else if cancel_clicked || !open {
            self.project_modal = None;
        }
    }

    fn render_confirm_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(rec) = self.confirm_delete_project.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;

        let display_name = if rec.alias.trim().is_empty() {
            rec.name.as_str()
        } else {
            rec.alias.trim()
        };
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        ui::dialog(t("Quitar proyecto", "Remove project"))
            .id(egui::Id::new("confirm_delete_project_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .resizable(false)
            .default_width(360.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let confirm_msg = if i18n::is_es() {
                    format!(
                        "¿Quitar '{display_name}' de tu lista? No se borrarán archivos del disco."
                    )
                } else {
                    format!(
                        "Remove '{display_name}' from your list? Files on disk will not be deleted."
                    )
                };
                ui.label(confirm_msg);
                ui.add_space(4.0);
                ui.label(RichText::new(&rec.path).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(ui::Button::danger(t("Quitar", "Remove"), &pal))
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
            let was_selected = self.selected_project_id == Some(rec.id);
            if let Err(e) = self.db.delete_project(rec.id) {
                self.error = Some(e);
            } else {
                if was_selected {
                    self.clear_active_project();
                    self.settings.last_opened_project_id = None;
                }
                self.reload_projects();
                self.show_toast(t(
                    "Proyecto quitado de la lista",
                    "Project removed from list",
                ));
            }
            self.confirm_delete_project = None;
        } else if cancel_clicked || !open {
            self.confirm_delete_project = None;
        }
    }

    fn render_splash_screen(&self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);
        egui::CentralPanel::default().show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(avail), |ui| {
                ui.vertical_centered(|ui| {
                    let top_pad = ((avail.height() - 180.0) * 0.44).max(24.0);
                    ui.add_space(top_pad);

                    if let Some(tex) = &self.splash_icon {
                        ui.add(
                            egui::Image::from_texture((tex.id(), egui::vec2(88.0, 88.0)))
                                .corner_radius(16.0),
                        );
                        ui.add_space(12.0);
                    }

                    ui.label(RichText::new(APP_NAME).size(26.0).strong());
                    ui.label(
                        RichText::new(format!("v{APP_VERSION}"))
                            .small()
                            .color(pal.text_muted),
                    );
                    ui.add_space(14.0);

                    let status = if self.is_loading_repo {
                        i18n::t("Cargando proyecto...", "Loading project...")
                    } else {
                        i18n::t("Iniciando espacio de trabajo...", "Starting workspace...")
                    };
                    ui.horizontal(|ui| {
                        let content_w = 185.0;
                        let pad = ((ui.available_width() - content_w) * 0.5).max(0.0);
                        ui.add_space(pad);
                        ui.spinner();
                        ui.label(RichText::new(status).small().color(pal.text_muted));
                    });
                });
            });
        });
    }

    fn render_splash_fade_overlay(&self, ctx: &egui::Context, alpha: f32) {
        let bg = ctx.style().visuals.panel_fill;
        let overlay = bg.gamma_multiply(alpha.clamp(0.0, 1.0));
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("splash_fade_overlay"),
        ));
        painter.rect_filled(ctx.screen_rect(), 0.0, overlay);
    }

    fn render_toast(&mut self, ctx: &egui::Context) {
        let Some(msg) = self.toast_message.as_deref() else {
            return;
        };

        let (pos, color_hex, theme_mode) = if self.show_settings_dialog {
            (
                self.draft_toast_position,
                self.draft_toast_color.as_str(),
                self.draft_theme,
            )
        } else {
            (
                self.settings.toast_position,
                self.settings.toast_color.as_str(),
                self.settings.theme,
            )
        };

        let pal = theme::palette(theme_mode);
        let bg = parse_hex_color(color_hex).unwrap_or(pal.toast_bg);
        let fg = theme::readable_on(bg);

        let (anchor, offset) = match pos {
            ToastPosition::TopLeft => (egui::Align2::LEFT_TOP, egui::vec2(16.0, 16.0)),
            ToastPosition::TopCenter => (egui::Align2::CENTER_TOP, egui::vec2(0.0, 16.0)),
            ToastPosition::TopRight => (egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 16.0)),
            ToastPosition::BottomLeft => (egui::Align2::LEFT_BOTTOM, egui::vec2(16.0, -16.0)),
            ToastPosition::BottomCenter => (egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0)),
            ToastPosition::BottomRight => (egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0)),
        };

        let max_toast_w = (ctx.screen_rect().width() - ui::tokens::XL * 2.0).clamp(80.0, 480.0);
        let text_width = ctx.fonts(|fonts| {
            fonts
                .layout_no_wrap(
                    msg.to_owned(),
                    egui::FontId::proportional(ui::typography::BODY),
                    fg,
                )
                .size()
                .x
        });
        let content_w = (text_width + 48.0).min(max_toast_w);

        let mut dismiss = false;
        egui::Area::new(egui::Id::new(("toast_area", pos.as_str())))
            .order(egui::Order::Foreground)
            .anchor(anchor, offset)
            .show(ctx, |ui| {
                ui::notice::toast_frame(ui, bg, &pal).show(ui, |ui| {
                    ui.set_width(content_w);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        if ui
                            .add(
                                ui::Button::new(
                                    RichText::new(icons::CLOSE).size(ui::tokens::ICON).color(fg),
                                    ui::Variant::Ghost,
                                )
                                .compact(),
                            )
                            .on_hover_text(i18n::t("Cerrar notificación", "Dismiss notification"))
                            .clicked()
                        {
                            dismiss = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(msg).color(fg)).wrap());
                        });
                    });
                });
            });

        if dismiss {
            self.toast_message = None;
            self.toast_until = None;
        }
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok()
}

fn load_splash_icon_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let icon = load_app_icon()?;
    let color_img = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    Some(ctx.load_texture("app_splash_icon", color_img, egui::TextureOptions::LINEAR))
}

fn main() -> eframe::Result<()> {
    let (init_lang, init_size) = Database::open()
        .ok()
        .map(|db| {
            let s = db.load_settings();
            let size = match (s.window_width, s.window_height) {
                (Some(w), Some(h)) => [w as f32, h as f32],
                _ => [1360.0, 880.0],
            };
            (s.language, size)
        })
        .unwrap_or((AppLanguage::Auto, [1360.0, 880.0]));

    i18n::set_current_lang(init_lang.resolve());

    if let Err(details) = git::check_git_installed() {
        git::show_missing_git_dialog(&details);
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(init_size)
        .with_min_inner_size([800.0, 560.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(GitDiffApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::{ShortcutSortField, filter_and_sort_shortcuts, load_app_icon};
    use crate::db::GitShortcutRecord;

    #[test]
    fn embedded_app_icon_png_decodes() {
        let icon = load_app_icon().expect("assets/icon.png debe decodificarse correctamente");
        assert_eq!(icon.width, 512);
        assert_eq!(icon.height, 512);
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
        let alpha_at = |x: usize, y: usize| icon.rgba[(y * 512 + x) * 4 + 3];
        assert_eq!(alpha_at(0, 0), 0);
        assert_eq!(alpha_at(511, 0), 0);
        assert_eq!(alpha_at(0, 511), 0);
        assert_eq!(alpha_at(511, 511), 0);
        assert_eq!(alpha_at(256, 256), 255);
    }

    #[test]
    fn shortcut_filter_and_sort_orders_and_searches() {
        let items = vec![
            GitShortcutRecord {
                id: 1,
                title: "Zeta log".to_string(),
                description: "Historial compacto".to_string(),
                command: "git log --oneline -10".to_string(),
                created_at: 1,
                updated_at: 1,
            },
            GitShortcutRecord {
                id: 2,
                title: "Alfa status".to_string(),
                description: "Estado de rama".to_string(),
                command: "git status -sb".to_string(),
                created_at: 2,
                updated_at: 2,
            },
            GitShortcutRecord {
                id: 3,
                title: "Beta diff".to_string(),
                description: "Cambios por palabra".to_string(),
                command: "git diff --word-diff".to_string(),
                created_at: 3,
                updated_at: 3,
            },
        ];

        let by_title_asc: Vec<&str> =
            filter_and_sort_shortcuts(&items, "", ShortcutSortField::Title, true)
                .into_iter()
                .map(|s| s.title.as_str())
                .collect();
        assert_eq!(by_title_asc, vec!["Alfa status", "Beta diff", "Zeta log"]);

        let by_title_desc: Vec<&str> =
            filter_and_sort_shortcuts(&items, "", ShortcutSortField::Title, false)
                .into_iter()
                .map(|s| s.title.as_str())
                .collect();
        assert_eq!(by_title_desc, vec!["Zeta log", "Beta diff", "Alfa status"]);

        let by_cmd_asc: Vec<&str> =
            filter_and_sort_shortcuts(&items, "", ShortcutSortField::Command, true)
                .into_iter()
                .map(|s| s.command.as_str())
                .collect();
        assert_eq!(
            by_cmd_asc,
            vec![
                "git diff --word-diff",
                "git log --oneline -10",
                "git status -sb"
            ]
        );

        let by_cmd_desc: Vec<&str> =
            filter_and_sort_shortcuts(&items, "", ShortcutSortField::Command, false)
                .into_iter()
                .map(|s| s.command.as_str())
                .collect();
        assert_eq!(
            by_cmd_desc,
            vec![
                "git status -sb",
                "git log --oneline -10",
                "git diff --word-diff"
            ]
        );

        let search_desc =
            filter_and_sort_shortcuts(&items, "PALABRA", ShortcutSortField::Title, true);
        assert_eq!(search_desc.len(), 1);
        assert_eq!(search_desc[0].id, 3);

        let search_cmd =
            filter_and_sort_shortcuts(&items, "--oneline", ShortcutSortField::Title, true);
        assert_eq!(search_cmd.len(), 1);
        assert_eq!(search_cmd[0].id, 1);
    }
}
