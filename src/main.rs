#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod db;
mod diff_parser;
mod diff_view;
mod git;
mod icons;
mod search;
mod theme;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use db::{
    AppSettings, Database, DiffViewMode, EditorPreset, ProjectRecord, TerminalPreset, ThemeMode,
    ToastPosition, ToolbarDensity,
};
use diff_parser::{FileDiff, parse_side_by_side_diff, untracked_to_file_diffs};
use diff_view::{DiffCardAction, DiffRenderOptions};
use eframe::egui;
use eframe::egui::{Color32, RichText, ScrollArea, Stroke};
use git::{
    BranchCatalog, CommitDetails, LogCommit, ResetMode, StashEntry, WorkingDiff, WorkingFile,
};
use search::{DiffLineFilter, MatchOrigin, SearchOptions, SearchScope, TextSearchResults};

const APP_NAME: &str = "GitViewerRust";
const APP_VERSION: &str = "1.14.12.2026";
#[cfg(target_os = "macos")]
const CMD_KEY: &str = "Cmd";
#[cfg(not(target_os = "macos"))]
const CMD_KEY: &str = "Ctrl";
#[cfg(target_os = "macos")]
const FILE_MANAGER_LABEL: &str = "Finder";
#[cfg(not(target_os = "macos"))]
const FILE_MANAGER_LABEL: &str = "Explorador";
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
enum BranchModalTab {
    Local,
    Remote,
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

struct BranchActionResult {
    project_id: i64,
    success_toast: Option<String>,
    error: Option<String>,
    fallback_command: Option<String>,
    offer_force_delete: Option<(String, Option<(String, String)>, bool)>,
    refresh_repo: bool,
    refresh_branches: bool,
}

#[derive(Clone, Debug)]
struct ProjectItem {
    record: ProjectRecord,
    exists_on_disk: bool,
    branch: Option<String>,
    changed_count: Option<usize>,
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
    show_text_search_panel: bool,
    text_search_query: String,
    text_search_options: SearchOptions,
    filter_diff_cards_by_search: bool,
    pending_focus_text_search: bool,
    pending_search_at: Option<Instant>,
    is_searching_text: bool,
    search_request_counter: u64,
    active_search_request_id: Option<u64>,
    search_tx: Sender<RepoSearchMessage>,
    search_rx: Receiver<RepoSearchMessage>,
    text_search_results: TextSearchResults,
    diff_search_per_file_counts: HashMap<(bool, String), usize>,
    diff_generation: u64,
    cached_diff_counts_key: Option<(u64, String, bool, bool, DiffLineFilter)>,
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
    draft_theme: ThemeMode,
    draft_ui_scale_percent: u16,
    draft_diff_view_mode: DiffViewMode,
    draft_toolbar_density: ToolbarDensity,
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

    // Background git loader & actions
    load_tx: Sender<RepoLoadResult>,
    load_rx: Receiver<RepoLoadResult>,
    next_load_request_id: u64,
    active_load_request_id: Option<u64>,
    is_loading_repo: bool,

    action_tx: Sender<GitActionResult>,
    action_rx: Receiver<GitActionResult>,
    is_running_git_action: bool,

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
}

impl GitDiffApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        icons::install_fonts(&cc.egui_ctx);

        let (db, startup_error) = match Database::open() {
            Ok(db) => (db, None),
            Err(err) => (
                Database::open_in_memory().expect("No se pudo abrir SQLite en memoria"),
                Some(err),
            ),
        };
        let settings = db.load_settings();
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        cc.egui_ctx
            .set_zoom_factor(db::normalize_ui_scale_percent(settings.ui_scale_percent) as f32 / 100.0);
        theme::apply_theme(&cc.egui_ctx, settings.theme);
        theme::apply_window_chrome(cc, settings.theme);
        let page_size = settings.diff_page_size;
        let log_page_size = settings.log_page_size;
        let auto_refresh = settings.auto_refresh;
        let show_staged_feature = settings.show_staged_feature;
        let enable_remote_branch_actions = settings.enable_remote_branch_actions;
        let remember_session = settings.remember_session;
        let theme_mode = settings.theme;
        let ui_scale_percent = db::normalize_ui_scale_percent(settings.ui_scale_percent);
        let diff_view_mode = settings.diff_view_mode;
        let toolbar_density = settings.toolbar_density;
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
        let splash_icon = load_splash_icon_texture(&cc.egui_ctx);

        let (load_tx, load_rx) = mpsc::channel();
        let (action_tx, action_rx) = mpsc::channel();
        let (history_tx, history_rx) = mpsc::channel();
        let (detail_tx, detail_rx) = mpsc::channel();
        let (stash_tx, stash_rx) = mpsc::channel();
        let (search_tx, search_rx) = mpsc::channel();
        let (branch_list_tx, branch_list_rx) = mpsc::channel();
        let (branch_action_tx, branch_action_rx) = mpsc::channel();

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
            show_text_search_panel: false,
            text_search_query: String::new(),
            text_search_options: SearchOptions::default(),
            filter_diff_cards_by_search: false,
            pending_focus_text_search: false,
            pending_search_at: None,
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
            draft_theme: theme_mode,
            draft_ui_scale_percent: ui_scale_percent,
            draft_diff_view_mode: diff_view_mode,
            draft_toolbar_density: toolbar_density,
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
            load_tx,
            load_rx,
            next_load_request_id: 0,
            active_load_request_id: None,
            is_loading_repo: false,
            action_tx,
            action_rx,
            is_running_git_action: false,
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
            self.show_toast(format!("Escala de interfaz: {norm}%"));
        }
    }

    fn toggle_sidebar_collapsed(&mut self) {
        self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
        if let Err(e) = self
            .db
            .set_setting("sidebar_collapsed", &self.settings.sidebar_collapsed.to_string())
        {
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

    fn close_topmost_modal(&mut self) -> bool {
        if self.confirm_discard_file.take().is_some() {
            return true;
        }
        if self.confirm_switch_branch.take().is_some() {
            return true;
        }
        if self.delete_branch_modal.take().is_some() {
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
        if self.show_settings_dialog {
            self.show_settings_dialog = false;
            return true;
        }
        if self.show_files_dialog {
            self.show_files_dialog = false;
            return true;
        }
        if self.show_text_search_panel {
            self.show_text_search_panel = false;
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
                self.show_toast("El último proyecto abierto ya no está disponible en disco");
            }
        } else {
            self.show_toast("El último proyecto abierto ya no está disponible en disco");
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
        self.active_branch_list_req_id = None;
    }

    fn clear_active_project(&mut self) {
        self.selected_project_id = None;
        self.active_load_request_id = None;
        self.is_loading_repo = false;
        self.is_running_git_action = false;
        self.commit_message.clear();
        self.commit_amend = false;
        self.local_branches.clear();
        self.working_files.clear();
        self.working_file_diffs.clear();
        self.collapsed_files.clear();
        self.expanded_large_files.clear();
        self.pending_scroll_to_file = None;
        self.clear_history_state();
        self.clear_branches_state();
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
                    self.show_toast("Este proyecto ya está en tu lista");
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
                if let Err(e) = self.db.update_project_path(project_id, &norm_path, &new_name) {
                    self.error = Some(e);
                    return;
                }
                self.reload_projects();
                if self.selected_project_id == Some(project_id) {
                    self.select_project(project_id, Some(ctx));
                }
                self.show_toast("Proyecto reubicado");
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
            let result = match git::get_working_diff(&path, ignore_whitespace) {
                Ok(wd) => {
                    let file_diffs = build_working_file_diffs(&wd);
                    RepoLoadResult {
                        request_id,
                        project_id,
                        branch,
                        branches,
                        files: wd.files,
                        file_diffs,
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
            self.show_toast("Carpeta no encontrada. Usa 'Reubicar' o el botón de quitar.");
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

        if let Err(e) = self.db.mark_project_opened(project_id) {
            self.error = Some(e);
        } else {
            self.settings.last_opened_project_id = Some(project_id);
        }

        self.selected_project_id = Some(project_id);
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
            self.error = Some("La carpeta del proyecto ya no existe en disco.".to_string());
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
        let key = (
            self.diff_generation,
            trimmed.clone(),
            self.text_search_options.case_sensitive,
            self.text_search_options.whole_word,
            self.text_search_options.diff_line_filter,
        );
        if self.cached_diff_counts_key.as_ref() == Some(&key) {
            return;
        }
        let opts = SearchOptions {
            scope: SearchScope::DiffOnly,
            case_sensitive: self.text_search_options.case_sensitive,
            whole_word: self.text_search_options.whole_word,
            diff_line_filter: self.text_search_options.diff_line_filter,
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
                let opts = self.text_search_options;
                let (results, counts) =
                    search::search_in_diffs(&self.working_file_diffs, &query, &opts);
                self.cached_diff_counts_key = Some((
                    self.diff_generation,
                    query,
                    opts.case_sensitive,
                    opts.whole_word,
                    opts.diff_line_filter,
                ));
                self.diff_search_per_file_counts = counts;
                self.text_search_results = results;
                self.active_search_match_idx = if self.text_search_results.total_matches > 0 {
                    Some(0)
                } else {
                    None
                };
                self.is_searching_text = false;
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

                let opts = self.text_search_options;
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
                let m = &group.matches[next - offset];
                self.collapsed_search_groups
                    .remove(&(group.is_staged, group.file_path.clone()));
                if m.in_diff {
                    let is_staged = m.is_staged;
                    let path = m.file_path.clone();
                    self.jump_to_diff_card(is_staged, &path);
                }
                break;
            }
            offset += group.matches.len();
        }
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
                self.show_toast("Copiado al portapapeles");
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

        std::thread::spawn(move || {
            let res = match git::stage_file(&repo_path, &file_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: format!("Agregado al stage: {file_path}"),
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

        std::thread::spawn(move || {
            let res = match git::unstage_file(&repo_path, &file_path, old_path.as_deref()) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: format!("Quitado del stage: {file_path}"),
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

        std::thread::spawn(move || {
            let res = match git::unstage_all(&repo_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: "Se quitaron todos los archivos del stage".to_string(),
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

        std::thread::spawn(move || {
            let res = match git::stage_all(&repo_path) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: "Todos los cambios agregados al stage".to_string(),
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
            self.error = Some("Escribe un mensaje de commit antes de confirmar.".to_string());
            return;
        }

        let amend = self.commit_amend;
        self.is_running_git_action = true;
        let tx = self.action_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = match git::commit_staged_with_options(&repo_path, &message, amend) {
                Ok(summary) => GitActionResult {
                    project_id,
                    success_toast: if amend {
                        format!("Commit enmendado: {summary}")
                    } else {
                        format!("Commit realizado: {summary}")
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

        std::thread::spawn(move || {
            let res = match git::drop_stash(&repo_path, &stash_ref) {
                Ok(()) => GitActionResult {
                    project_id,
                    success_toast: format!("Respaldo {stash_ref} eliminado."),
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
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            if let Some(err) = res.error {
                self.error = Some(err);
                if res.refresh_history && self.show_history_modal {
                    self.spawn_stash_list(ctx);
                }
            } else {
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
        self.show_toast("Comando copiado — pégalo en la terminal");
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
                },
                Err(e) => BranchActionResult {
                    project_id,
                    success_toast: None,
                    error: Some(e),
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: false,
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
                                error: Some("Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas renombrar también en el remoto:".to_string()),
                                fallback_command: Some(cmd),
                                offer_force_delete: None,
                                refresh_repo: true,
                                refresh_branches: true,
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
                    },
                    Err(e) => BranchActionResult {
                        project_id,
                        success_toast: None,
                        error: Some(e),
                        fallback_command: None,
                        offer_force_delete: None,
                        refresh_repo: false,
                        refresh_branches: false,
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
            let res = match git::rename_remote_branch_only(
                &repo_path,
                &remote,
                &old_branch,
                &new_branch,
            ) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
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
                            }
                        }
                    }
                }
                Some((remote, remote_branch)) => {
                    match git::delete_local_branch(&repo_path, &branch, force) {
                        Ok(msg) => BranchActionResult {
                            project_id,
                            success_toast: Some(msg),
                            error: Some("Las acciones remotas están desactivadas en Configuración. Ejecuta este comando si deseas eliminarla también en el remoto:".to_string()),
                            fallback_command: Some(git::build_remote_delete_command(
                                &remote,
                                &remote_branch,
                            )),
                            offer_force_delete: None,
                            refresh_repo: true,
                            refresh_branches: true,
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
                        }
                    }
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_delete_remote_branch(
        &mut self,
        ctx: &egui::Context,
        remote: String,
        branch: String,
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
            let res = match git::delete_remote_branch(&repo_path, &remote, &branch) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: false,
                    refresh_branches: true,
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
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_fetch_remote_prune(&mut self, ctx: &egui::Context) {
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
            let res = match git::fetch_remote_prune(&repo_path, None) {
                Ok(msg) => BranchActionResult {
                    project_id,
                    success_toast: Some(msg),
                    error: None,
                    fallback_command: None,
                    offer_force_delete: None,
                    refresh_repo: true,
                    refresh_branches: true,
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
                },
            };
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn drain_branch_actions(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.branch_action_rx.try_recv() {
            self.is_running_git_action = false;
            if self.selected_project_id != Some(res.project_id) {
                continue;
            }
            if let Some((branch, upstream_remote, also_delete_remote)) = res.offer_force_delete {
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

            if let Some(toast) = res.success_toast {
                self.show_toast(toast);
            }
            if res.refresh_repo {
                self.refresh_current_project(false, Some(ctx));
            }
            if res.refresh_branches && self.show_branches_modal {
                self.spawn_branch_list(ctx);
            }
        }
    }

    fn open_settings_modal(&mut self) {
        self.draft_page_size = self.settings.diff_page_size;
        self.draft_log_page_size = self.settings.log_page_size;
        self.draft_auto_refresh = self.settings.auto_refresh;
        self.draft_show_staged_feature = self.settings.show_staged_feature;
        self.draft_enable_remote_branch_actions = self.settings.enable_remote_branch_actions;
        self.draft_remember_session = self.settings.remember_session;
        self.draft_theme = self.settings.theme;
        self.draft_ui_scale_percent = db::normalize_ui_scale_percent(self.settings.ui_scale_percent);
        self.draft_diff_view_mode = self.settings.diff_view_mode;
        self.draft_toolbar_density = self.settings.toolbar_density;
        self.draft_toast_position = self.settings.toast_position;
        self.draft_toast_color = self.settings.toast_color.clone();
        self.draft_editor_preset = self.settings.editor_preset;
        self.draft_editor_custom_name = self.settings.editor_custom_name.clone();
        self.draft_editor_custom_command = self.settings.editor_custom_command.clone();
        self.draft_editor_custom_args = if self.settings.editor_custom_args.trim().is_empty() {
            "{path}".to_string()
        } else {
            self.settings.editor_custom_args.clone()
        };
        self.editor_check_status = None;
        self.draft_terminal_preset = self.settings.terminal_preset;
        self.draft_terminal_custom_command = self.settings.terminal_custom_command.clone();
        self.draft_terminal_custom_args = self.settings.terminal_custom_args.clone();
        self.terminal_check_status = None;
        self.show_settings_dialog = true;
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
            if self.error.is_none() {
                migrate_collapse_state_for_refresh(
                    &mut self.collapsed_files,
                    &mut self.expanded_large_files,
                    &res.file_diffs,
                );
            }
            self.working_file_diffs = res.file_diffs;
            self.diff_generation = self.diff_generation.wrapping_add(1);
            self.cached_diff_counts_key = None;

            if !self.text_search_query.trim().is_empty() {
                self.ensure_diff_match_counts();
                if self.show_text_search_panel
                    && self.text_search_options.scope == SearchScope::DiffOnly
                {
                    let opts = self.text_search_options;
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
        format!(
            "No se pudo autenticar automáticamente con el remoto ({}). Usa el comando de abajo en tu Terminal.",
            err.message
        )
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

fn contrasting_text_color(bg: Color32) -> Color32 {
    let lum = 0.299 * (bg.r() as f32) + 0.587 * (bg.g() as f32) + 0.114 * (bg.b() as f32);
    if lum > 160.0 {
        Color32::from_rgb(20, 24, 29)
    } else {
        Color32::WHITE
    }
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
        let (zoom_delta, zoom_reset, toggle_sidebar, esc_pressed, refresh_pressed, focus_file_filter, focus_diff_search) =
            ctx.input(|i| {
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
            self.close_topmost_modal();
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
            self.toggle_sidebar_collapsed();
        }
        if refresh_pressed {
            self.reload_all(ctx);
        }
        if focus_file_filter && self.selected_project_id.is_some() {
            self.pending_focus_file_filter = true;
        }
        if focus_diff_search && self.selected_project_id.is_some() {
            self.show_text_search_panel = true;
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
                {
                    self.render_staged_panel(ctx);
                }
                if self.selected_project_id.is_some() && self.show_text_search_panel {
                    self.render_text_search_panel(ctx);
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
        {
            self.render_staged_panel(ctx);
        }
        if self.selected_project_id.is_some() && self.show_text_search_panel {
            self.render_text_search_panel(ctx);
        }
        self.render_main(ctx);
        self.render_modals(ctx);
        self.render_toast(ctx);
        self.pending_scroll_to_file = None;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(id) = self.selected_project_id {
            let _ = self.db.set_setting("last_opened_project_id", &id.to_string());
        }
        let _ = self
            .db
            .save_window_geometry(self.last_window_size, self.last_window_maximized);
    }
}

impl GitDiffApp {
    fn render_sidebar(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);

        if self.settings.sidebar_collapsed {
            egui::SidePanel::left("repos_panel_collapsed")
                .resizable(false)
                .exact_width(42.0)
                .show(ctx, |ui| {
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        if ui
                            .button(icons::CHEVRON_RIGHT)
                            .on_hover_text(format!("Expandir lista de proyectos ({CMD_KEY}+B)"))
                            .clicked()
                        {
                            self.toggle_sidebar_collapsed();
                        }
                        ui.separator();
                        if ui
                            .button(icons::ADD)
                            .on_hover_text("Agregar proyecto")
                            .clicked()
                        {
                            self.start_add_project_flow(ctx);
                        }
                        if ui
                            .button(icons::REFRESH)
                            .on_hover_text("Recargar")
                            .clicked()
                        {
                            self.reload_projects();
                            if self.selected_project_id.is_some() {
                                self.refresh_current_project(true, Some(ctx));
                            }
                        }
                        let next_theme = self.settings.theme.toggle();
                        if ui
                            .button(icons::COLOR_MODE)
                            .on_hover_text(format!("Cambiar a tema {}", next_theme.label()))
                            .clicked()
                        {
                            self.settings.theme = next_theme;
                            theme::apply_theme(ctx, next_theme);
                            self.pending_window_chrome_frames = 2;
                            ctx.request_repaint();
                            let _ = self.db.set_setting("theme", next_theme.as_str());
                        }
                        if ui
                            .button(icons::GEAR)
                            .on_hover_text("Configuración")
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
                        .on_hover_text(format!(
                            "{} proyecto(s) agregado(s)",
                            self.projects.len()
                        ));
                    });
                });
            return;
        }

        let max_sidebar_w = (ctx.screen_rect().width() * 0.45).max(220.0);

        egui::SidePanel::left("repos_panel")
            .default_width(305.0)
            .min_width(220.0)
            .max_width(max_sidebar_w)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} Git Local", icons::GIT_BRANCH))
                            .small()
                            .color(pal.badge_local_fg)
                            .background_color(pal.badge_local_bg),
                    );
                    ui.label(
                        RichText::new(format!("v{APP_VERSION}"))
                            .small()
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(icons::CHEVRON_LEFT)
                            .on_hover_text(format!("Colapsar lista de proyectos ({CMD_KEY}+B)"))
                            .clicked()
                        {
                            self.toggle_sidebar_collapsed();
                        }
                    });
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(format!("{} Agregar proyecto", icons::ADD))
                        .clicked()
                    {
                        self.start_add_project_flow(ctx);
                    }
                    if ui
                        .button(icons::REFRESH)
                        .on_hover_text("Recargar")
                        .clicked()
                    {
                        self.reload_projects();
                        if self.selected_project_id.is_some() {
                            self.refresh_current_project(true, Some(ctx));
                        }
                    }
                    let next_theme = self.settings.theme.toggle();
                    if ui
                        .button(icons::COLOR_MODE)
                        .on_hover_text(format!("Cambiar a tema {}", next_theme.label()))
                        .clicked()
                    {
                        self.settings.theme = next_theme;
                        theme::apply_theme(ctx, next_theme);
                        self.pending_window_chrome_frames = 2;
                        ctx.request_repaint();
                        let _ = self.db.set_setting("theme", next_theme.as_str());
                    }
                    if ui
                        .button(icons::GEAR)
                        .on_hover_text("Configuración")
                        .clicked()
                    {
                        self.open_settings_modal();
                    }
                });

                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.repo_search)
                        .hint_text("Buscar por alias, etiqueta, proyecto o rama...")
                        .desired_width(f32::INFINITY),
                );

                if !self.cached_unique_tags.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let all_selected = self.selected_tag_filter.is_none();
                        if ui.selectable_label(all_selected, "Todas").clicked() {
                            self.selected_tag_filter = None;
                        }
                        for tag in &self.cached_unique_tags {
                            let is_active = self.selected_tag_filter.as_deref() == Some(tag);
                            if ui.selectable_label(is_active, tag).clicked() {
                                self.selected_tag_filter = if is_active {
                                    None
                                } else {
                                    Some(tag.clone())
                                };
                            }
                        }
                    });
                }

                ui.separator();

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
                            RichText::new(
                                "Aún no tienes proyectos. Pulsa \"+ Agregar proyecto\" para empezar.",
                            )
                            .color(pal.text_muted),
                        );
                    } else if filtered_indices.is_empty() {
                        ui.label(
                            RichText::new("Ningún proyecto coincide con el filtro.")
                                .color(pal.text_muted),
                        );
                    }

                    for &idx in &filtered_indices {
                        let item = &self.projects[idx];
                        let rec = &item.record;
                        let is_selected = self.selected_project_id == Some(rec.id);
                        let accent = parse_hex_color(&rec.color);

                        let border_color = if !item.exists_on_disk {
                            pal.warn_box_border
                        } else if is_selected {
                            pal.card_selected_border
                        } else if let Some(c) = accent {
                            c
                        } else {
                            pal.card_border
                        };
                        let bg = if is_selected {
                            pal.card_selected_bg
                        } else {
                            pal.card_bg
                        };

                        let card_resp = egui::Frame::NONE
                            .fill(bg)
                            .stroke(Stroke::new(1.0_f32, border_color))
                            .corner_radius(5.0)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let title =
                                        project_display_title(rec, &self.cached_duplicate_names);
                                    if ui
                                        .selectable_label(is_selected, title)
                                        .on_hover_text(&rec.path)
                                        .clicked()
                                    {
                                        to_select = Some(rec.id);
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button(icons::CLOSE)
                                                .on_hover_text("Quitar de la lista")
                                                .clicked()
                                            {
                                                to_confirm_delete = Some(rec.clone());
                                            }
                                            if ui
                                                .small_button(icons::EDIT)
                                                .on_hover_text("Editar alias y etiqueta")
                                                .clicked()
                                            {
                                                to_edit_meta = Some(rec.clone());
                                            }
                                            let star = if rec.is_favorite {
                                                RichText::new(icons::STAR_FULL)
                                                    .color(pal.star_active)
                                            } else {
                                                RichText::new(icons::STAR_EMPTY)
                                                    .color(pal.star_inactive)
                                            };
                                            if ui
                                                .small_button(star)
                                                .on_hover_text("Marcar favorito")
                                                .clicked()
                                            {
                                                to_toggle_fav = Some(rec.id);
                                            }
                                        },
                                    );
                                });

                                if let Some(sub) =
                                    project_subtitle(rec, &self.cached_duplicate_names)
                                {
                                    ui.label(
                                        RichText::new(sub)
                                            .small()
                                            .color(pal.text_muted),
                                    );
                                }

                                if !item.exists_on_disk {
                                    ui.add_space(2.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} No encontrado",
                                                icons::WARNING
                                            ))
                                            .small()
                                            .color(pal.warn_box_border),
                                        );
                                        if ui
                                            .small_button(format!(
                                                "{} Reubicar",
                                                icons::FOLDER_OPENED
                                            ))
                                            .clicked()
                                        {
                                            to_relocate = Some(rec.id);
                                        }
                                    });
                                }

                                let has_tag = !rec.tag.is_empty();
                                if has_tag || item.branch.is_some() || item.changed_count.is_some()
                                {
                                    ui.horizontal_wrapped(|ui| {
                                        if has_tag {
                                            let tag_bg = accent.unwrap_or(pal.ref_local_bg);
                                            ui.label(
                                                RichText::new(&rec.tag)
                                                    .small()
                                                    .color(Color32::WHITE)
                                                    .background_color(tag_bg),
                                            );
                                        }
                                        if let Some(branch) = &item.branch {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} {branch}",
                                                    icons::GIT_BRANCH
                                                ))
                                                .small()
                                                .color(pal.text_muted),
                                            );
                                        }
                                        if let Some(cnt) = item.changed_count {
                                            if cnt > 0 {
                                                ui.label(
                                                    RichText::new(format!("{cnt} cambios"))
                                                        .small()
                                                        .color(pal.status_modified),
                                                );
                                            }
                                        }
                                    });
                                }
                            });
                        card_resp.response.on_hover_text(&rec.path);
                        ui.add_space(4.0);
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
                }
            });
    }

    fn render_text_search_panel(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);
        let max_h = (ctx.screen_rect().height() * 0.55).max(200.0);

        let mut scope_changed = false;
        let mut query_changed = false;
        let mut enter_pressed = false;
        let mut shift_enter = false;
        let mut options_changed = false;
        let mut nav_delta: isize = 0;
        let mut clear_clicked = false;
        let mut close_clicked = false;
        let mut expand_all_groups = false;
        let mut collapse_all_groups = false;
        let mut toggle_group: Option<(bool, String)> = None;
        let mut select_match_idx: Option<usize> = None;
        let mut copy_location: Option<String> = None;
        let mut open_editor_path: Option<String> = None;

        let editor_info = self.settings.resolved_editor();

        egui::TopBottomPanel::bottom("text_search_panel")
            .resizable(true)
            .default_height(240.0)
            .min_height(150.0)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.add_space(4.0);

                // Controls row
                ui.horizontal_wrapped(|ui| {
                    let prev_scope = self.text_search_options.scope;
                    ui.selectable_value(
                        &mut self.text_search_options.scope,
                        SearchScope::DiffOnly,
                        "En cambios",
                    )
                    .on_hover_text("Buscar solo dentro de las líneas del diff actual");
                    ui.selectable_value(
                        &mut self.text_search_options.scope,
                        SearchScope::WholeRepo,
                        "Todo el proyecto",
                    )
                    .on_hover_text("Buscar en todo el repositorio con git grep (incluye archivos sin cambios y untracked)");
                    if self.text_search_options.scope != prev_scope {
                        scope_changed = true;
                    }

                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.text_search_query)
                            .id(egui::Id::new("text_search_panel_input"))
                            .hint_text(format!(
                                "{} Buscar texto exacto (ej. OldClass)...",
                                icons::SEARCH
                            ))
                            .desired_width(240.0),
                    );
                    if self.pending_focus_text_search {
                        search_resp.request_focus();
                        self.pending_focus_text_search = false;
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
                        .selectable_label(
                            self.text_search_options.case_sensitive,
                            icons::CASE_SENSITIVE,
                        )
                        .on_hover_text("Distinguir mayúsculas y minúsculas (Aa)")
                        .clicked()
                    {
                        self.text_search_options.case_sensitive =
                            !self.text_search_options.case_sensitive;
                        options_changed = true;
                    }
                    if ui
                        .selectable_label(self.text_search_options.whole_word, icons::WHOLE_WORD)
                        .on_hover_text("Coincidir palabra completa")
                        .clicked()
                    {
                        self.text_search_options.whole_word = !self.text_search_options.whole_word;
                        options_changed = true;
                    }

                    if self.text_search_options.scope == SearchScope::DiffOnly {
                        let prev_line_filter = self.text_search_options.diff_line_filter;
                        ui.selectable_value(
                            &mut self.text_search_options.diff_line_filter,
                            DiffLineFilter::All,
                            "Todas",
                        )
                        .on_hover_text("Buscar en todas las líneas del diff");
                        ui.selectable_value(
                            &mut self.text_search_options.diff_line_filter,
                            DiffLineFilter::AddedOnly,
                            "+",
                        )
                        .on_hover_text("Solo líneas agregadas (+)");
                        ui.selectable_value(
                            &mut self.text_search_options.diff_line_filter,
                            DiffLineFilter::DeletedOnly,
                            "-",
                        )
                        .on_hover_text("Solo líneas eliminadas (-)");
                        if self.text_search_options.diff_line_filter != prev_line_filter {
                            options_changed = true;
                        }

                        if ui
                            .checkbox(&mut self.filter_diff_cards_by_search, "Filtrar tarjetas")
                            .on_hover_text(
                                "Ocultar en el visor principal los archivos sin coincidencias en el diff",
                            )
                            .changed()
                        {
                            self.ensure_diff_match_counts();
                        }
                    }

                    let total = self.text_search_results.total_matches;
                    if ui
                        .add_enabled(total > 0, egui::Button::new(icons::ARROW_UP).small())
                        .on_hover_text("Coincidencia anterior (Shift+Enter)")
                        .clicked()
                    {
                        nav_delta = -1;
                    }
                    if ui
                        .add_enabled(total > 0, egui::Button::new(icons::ARROW_DOWN).small())
                        .on_hover_text("Siguiente coincidencia (Enter)")
                        .clicked()
                    {
                        nav_delta = 1;
                    }
                    let cur_num = self.active_search_match_idx.map_or(0, |i| i + 1);
                    ui.label(
                        RichText::new(format!("{cur_num} / {total}"))
                            .small()
                            .monospace()
                            .color(pal.text_muted),
                    );

                    if !self.text_search_query.is_empty()
                        && ui
                            .small_button(icons::CLOSE)
                            .on_hover_text("Limpiar búsqueda")
                            .clicked()
                    {
                        clear_clicked = true;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(icons::CLOSE)
                            .on_hover_text("Cerrar buscador (Esc)")
                            .clicked()
                        {
                            close_clicked = true;
                        }
                    });
                });

                // Status row
                ui.horizontal(|ui| {
                    if self.is_searching_text {
                        ui.spinner();
                        ui.label(RichText::new("Buscando...").small().color(pal.text_muted));
                    } else if let Some(err) = &self.text_search_results.error {
                        ui.colored_label(pal.error_fg, format!("Error: {err}"));
                    } else if self.text_search_query.trim().is_empty() {
                        ui.label(
                            RichText::new(
                                "Escribe texto para buscar coincidencias en los cambios locales o en todo el proyecto.",
                            )
                            .small()
                            .color(pal.text_muted),
                        );
                    } else if self.text_search_results.total_matches == 0 {
                        ui.label(
                            RichText::new(format!(
                                "{} 0 coincidencias ({} ms)",
                                icons::CHECK,
                                self.text_search_results.elapsed_ms
                            ))
                            .small()
                            .strong()
                            .color(pal.success_fg),
                        );
                        if self.text_search_options.scope == SearchScope::WholeRepo {
                            ui.label(
                                RichText::new(
                                    "— Sin ocurrencias en archivos rastreados ni nuevos",
                                )
                                .small()
                                .color(pal.text_muted),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "{} coincidencia(s) en {} archivo(s) ({} ms)",
                                self.text_search_results.total_matches,
                                self.text_search_results.total_files,
                                self.text_search_results.elapsed_ms
                            ))
                            .small()
                            .color(pal.text_muted),
                        );
                        if self.text_search_results.truncated {
                            ui.label(
                                RichText::new(format!(
                                    "Mostrando las primeras {} coincidencias — afina la búsqueda",
                                    search::MAX_SEARCH_RESULTS
                                ))
                                .small()
                                .color(pal.warn_box_fg)
                                .background_color(pal.warn_box_bg),
                            );
                        }
                    }

                    if !self.text_search_results.groups.is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Colapsar").clicked() {
                                collapse_all_groups = true;
                            }
                            if ui.small_button("Expandir").clicked() {
                                expand_all_groups = true;
                            }
                        });
                    }
                });

                ui.separator();

                // Virtualized results list (dimmed slightly while a new search is in flight)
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
                for (g_idx, group) in self.text_search_results.groups.iter().enumerate() {
                    display_rows.push(SearchDisplayRow::GroupHeader(g_idx));
                    let key = (group.is_staged, group.file_path.clone());
                    let is_collapsed = self.collapsed_search_groups.contains(&key);
                    if is_collapsed {
                        flat_idx += group.matches.len();
                    } else {
                        for m_idx in 0..group.matches.len() {
                            if Some(flat_idx) == self.active_search_match_idx {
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

                let active_query = self.text_search_results.query.as_str();
                let hl_opts = diff_view::SearchHighlight {
                    query: active_query,
                    case_sensitive: self.text_search_results.options.case_sensitive,
                    whole_word: self.text_search_results.options.whole_word,
                };
                let mono_font = egui::FontId::monospace(11.5);
                let row_h = 22.0_f32;
                let row_step = row_h + 2.0;

                ui.scope(|ui| {
                    if self.is_searching_text {
                        ui.multiply_opacity(0.55);
                    }
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ScrollArea::vertical()
                        .id_salt("text_search_results_scroll")
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, display_rows.len(), |ui, row_range| {
                            if self.pending_scroll_search_panel {
                                self.pending_scroll_search_panel = false;
                                if let Some(target_row) = active_display_row {
                                    let target_rect = egui::Rect::from_min_size(
                                        egui::pos2(
                                            ui.min_rect().left(),
                                            ui.min_rect().top() + target_row as f32 * row_step,
                                        ),
                                        egui::vec2(ui.available_width().max(100.0), row_h),
                                    );
                                    ui.scroll_to_rect(target_rect, Some(egui::Align::Center));
                                }
                            }

                            for row_idx in row_range {
                                match display_rows[row_idx] {
                                    SearchDisplayRow::GroupHeader(g_idx) => {
                                        let group = &self.text_search_results.groups[g_idx];
                                        let key = (group.is_staged, group.file_path.clone());
                                        let is_collapsed =
                                            self.collapsed_search_groups.contains(&key);
                                        let arrow = if is_collapsed {
                                            icons::CHEVRON_RIGHT
                                        } else {
                                            icons::CHEVRON_DOWN
                                        };

                                        ui.horizontal(|ui| {
                                            ui.set_height(row_h);
                                            if ui.small_button(arrow).clicked() {
                                                toggle_group = Some(key.clone());
                                            }
                                            if ui
                                                .selectable_label(
                                                    false,
                                                    RichText::new(&group.file_path).strong(),
                                                )
                                                .clicked()
                                            {
                                                toggle_group = Some(key);
                                            }
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}",
                                                    group.matches.len()
                                                ))
                                                .small()
                                                .strong()
                                                .color(pal.search_match_fg)
                                                .background_color(pal.search_match_bg),
                                            );
                                            if group.in_diff {
                                                let lbl = if group.is_staged {
                                                    "En diff (Staged)"
                                                } else {
                                                    "En diff"
                                                };
                                                ui.label(
                                                    RichText::new(lbl)
                                                        .small()
                                                        .color(pal.badge_local_fg)
                                                        .background_color(pal.badge_local_bg),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("Sin cambios")
                                                        .small()
                                                        .color(pal.text_muted)
                                                        .background_color(pal.sub_box_bg),
                                                );
                                            }
                                        });
                                    }
                                    SearchDisplayRow::MatchRow {
                                        group_idx,
                                        match_idx,
                                        flat_idx,
                                    } => {
                                        let m =
                                            &self.text_search_results.groups[group_idx].matches
                                                [match_idx];
                                        let is_active =
                                            Some(flat_idx) == self.active_search_match_idx;
                                        let row_bg = if is_active {
                                            pal.card_selected_bg
                                        } else {
                                            Color32::TRANSPARENT
                                        };

                                        let frame_resp = egui::Frame::NONE
                                            .fill(row_bg)
                                            .corner_radius(3.0)
                                            .inner_margin(egui::Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.set_height(row_h - 2.0);
                                                ui.horizontal(|ui| {
                                                    ui.add_space(16.0);
                                                    let line_lbl = match m.line_number {
                                                        Some(n) => format!("L{n:<4}"),
                                                        None => "L-   ".to_string(),
                                                    };
                                                    ui.label(
                                                        RichText::new(line_lbl)
                                                            .monospace()
                                                            .size(11.5)
                                                            .color(pal.line_num_fg),
                                                    );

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

                                                    let snippet = search::build_centered_snippet(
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
                                                        &pal,
                                                    );

                                                    let loc_str = match m.line_number {
                                                        Some(n) => format!("{}:{n}", m.file_path),
                                                        None => m.file_path.clone(),
                                                    };

                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if let Some((ed_name, _, _)) =
                                                                &editor_info
                                                            {
                                                                if ui
                                                                    .small_button(format!(
                                                                        "{} {ed_name}",
                                                                        icons::LINK_EXTERNAL
                                                                    ))
                                                                    .on_hover_text(format!(
                                                                        "Abrir {} en {ed_name}",
                                                                        m.file_path
                                                                    ))
                                                                    .clicked()
                                                                {
                                                                    open_editor_path =
                                                                        Some(m.file_path.clone());
                                                                }
                                                            }
                                                            let copy_lbl = if self.copied_path
                                                                == loc_str
                                                            {
                                                                icons::CHECK
                                                            } else {
                                                                icons::COPY
                                                            };
                                                            if ui
                                                                .small_button(copy_lbl)
                                                                .on_hover_text(format!(
                                                                    "Copiar {loc_str}"
                                                                ))
                                                                .clicked()
                                                            {
                                                                copy_location = Some(loc_str);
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
                                                                    if snippet_resp.clicked() {
                                                                        select_match_idx =
                                                                            Some(flat_idx);
                                                                    }
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                            });
                                        if frame_resp.response.interact(egui::Sense::click()).clicked()
                                        {
                                            select_match_idx = Some(flat_idx);
                                        }
                                    }
                                }
                            }
                        });
                });
            });

        if close_clicked {
            self.show_text_search_panel = false;
            return;
        }
        if clear_clicked {
            self.clear_text_search();
            return;
        }
        if expand_all_groups {
            self.collapsed_search_groups.clear();
        }
        if collapse_all_groups {
            for g in &self.text_search_results.groups {
                self.collapsed_search_groups
                    .insert((g.is_staged, g.file_path.clone()));
            }
        }
        if let Some(key) = toggle_group {
            if !self.collapsed_search_groups.remove(&key) {
                self.collapsed_search_groups.insert(key);
            }
        }
        if let Some(loc) = copy_location {
            ctx.copy_text(loc.clone());
            self.copied_path = loc;
            self.copied_until = Some(Instant::now() + Duration::from_millis(1600));
        }
        if let Some(rel) = open_editor_path {
            if let (Some((_, cmd, args)), Some(proj)) =
                (self.settings.resolved_editor(), self.selected_project())
            {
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
        if let Some(idx) = select_match_idx {
            self.active_search_match_idx = Some(idx);
            self.navigate_search_match(0);
        } else if nav_delta != 0 {
            self.navigate_search_match(nav_delta);
        }

        if scope_changed || options_changed {
            self.schedule_text_search(ctx, true);
        } else if enter_pressed {
            if self.pending_search_at.is_some()
                || self.text_search_results.query != self.text_search_query.trim()
            {
                self.schedule_text_search(ctx, true);
            } else {
                self.navigate_search_match(if shift_enter { -1 } else { 1 });
            }
        } else if query_changed {
            self.schedule_text_search(ctx, false);
        }
    }

    fn render_main(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);

        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(item) = self.selected_project().cloned() else {
                if let Some(err) = &self.error {
                    ui.colored_label(pal.error_fg, err);
                }
                ui.centered_and_justified(|ui| {
                    let msg = if self.projects.is_empty() {
                        "Agrega un proyecto con \"+ Agregar proyecto\" en la barra lateral."
                    } else {
                        "Selecciona un proyecto de la izquierda para ver sus cambios."
                    };
                    ui.label(RichText::new(msg).color(pal.text_muted));
                });
                return;
            };

            let avail_w = ui.available_width();
            let compact_topbar = self.settings.toolbar_density.resolve_compact_topbar(avail_w);
            let stacked_topbar = avail_w < 760.0 || (!compact_topbar && avail_w < 1060.0);

            // Topbar
            if stacked_topbar {
                self.render_topbar_project_info(ctx, ui, &item, &pal, compact_topbar);
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    self.render_topbar_actions(ctx, ui, &item.record.path, compact_topbar, false);
                });
            } else {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        self.render_topbar_project_info(ctx, ui, &item, &pal, compact_topbar);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.render_topbar_actions(ctx, ui, &item.record.path, compact_topbar, true);
                    });
                });
            }

            if let Some(err) = &self.error {
                ui.colored_label(pal.error_fg, format!("Error: {err}"));
            }

            ui.separator();

            // Diff toolbar
            let compact_toolbar = self.settings.toolbar_density.resolve_compact_toolbar(avail_w);
            ui.horizontal_wrapped(|ui| {
                let (filter_hint, filter_w) = if compact_toolbar {
                    (format!("Filtrar [{CMD_KEY}+F]"), 140.0)
                } else {
                    (format!("Filtrar archivo (.rs, .ts...) [{CMD_KEY}+F]"), 210.0)
                };
                let file_filter_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.file_filter)
                        .id(egui::Id::new("file_filter_input"))
                        .hint_text(filter_hint)
                        .desired_width(filter_w),
                );
                if self.pending_focus_file_filter {
                    file_filter_resp.request_focus();
                    self.pending_focus_file_filter = false;
                }

                let has_active_query = !self.text_search_query.trim().is_empty();
                let search_btn_text = if has_active_query {
                    if self.is_searching_text {
                        if compact_toolbar {
                            format!("{} ...", icons::SEARCH)
                        } else {
                            format!("{} Buscando...", icons::SEARCH)
                        }
                    } else {
                        let count = match self.text_search_options.scope {
                            SearchScope::DiffOnly => self.diff_search_per_file_counts.values().sum(),
                            SearchScope::WholeRepo => self.text_search_results.total_matches,
                        };
                        if compact_toolbar {
                            format!("{} ({count})", icons::SEARCH)
                        } else {
                            format!("{} Buscar ({count})", icons::SEARCH)
                        }
                    }
                } else if compact_toolbar {
                    icons::SEARCH.to_string()
                } else {
                    format!("{} Buscar texto", icons::SEARCH)
                };
                if ui
                    .selectable_label(self.show_text_search_panel, search_btn_text)
                    .on_hover_text(format!(
                        "Buscar texto en los cambios o en todo el proyecto [{CMD_KEY}+Shift+F]"
                    ))
                    .clicked()
                {
                    self.show_text_search_panel = !self.show_text_search_panel;
                    if self.show_text_search_panel {
                        self.pending_focus_text_search = true;
                    }
                }
                if !self.text_search_query.is_empty()
                    && ui
                        .small_button(icons::CLOSE)
                        .on_hover_text("Limpiar búsqueda de texto")
                        .clicked()
                {
                    self.clear_text_search();
                }

                let status_selected = if compact_toolbar {
                    match self.status_filter.as_str() {
                        "M" => "Mod (M)",
                        "A" => "Agr (A)",
                        "D" => "Elim (D)",
                        "??" => "Nuevos",
                        _ => "Estado",
                    }
                } else {
                    match self.status_filter.as_str() {
                        "M" => "Modificados (M)",
                        "A" => "Agregados (A)",
                        "D" => "Eliminados (D)",
                        "??" => "Nuevos (??)",
                        _ => "Todos los estados",
                    }
                };
                let mut status_combo = egui::ComboBox::from_id_salt("status_filter_combo")
                    .selected_text(status_selected);
                if compact_toolbar {
                    status_combo = status_combo.width(92.0);
                }
                status_combo
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.status_filter,
                            "ALL".to_string(),
                            "Todos los estados",
                        );
                        ui.selectable_value(
                            &mut self.status_filter,
                            "M".to_string(),
                            "Modificados (M)",
                        );
                        ui.selectable_value(
                            &mut self.status_filter,
                            "A".to_string(),
                            "Agregados (A)",
                        );
                        ui.selectable_value(
                            &mut self.status_filter,
                            "D".to_string(),
                            "Eliminados (D)",
                        );
                        ui.selectable_value(
                            &mut self.status_filter,
                            "??".to_string(),
                            "Nuevos sin seguimiento (??)",
                        );
                    })
                    .response
                    .on_hover_text("Filtrar archivos por estado Git");

                let ws_label = if compact_toolbar {
                    "-w"
                } else {
                    "Ignorar espacios (-w)"
                };
                if ui
                    .checkbox(&mut self.settings.ignore_whitespace, ws_label)
                    .on_hover_text("Ignorar espacios en blanco al comparar (git diff -w)")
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
                    "Ajustar líneas"
                };
                if ui
                    .checkbox(&mut self.settings.word_wrap, wrap_label)
                    .on_hover_text("Ajustar líneas largas automáticamente")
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
                    .on_hover_text("Modo de visualización del diff (Automático usa Unificado en pantallas angostas)");
                if self.settings.diff_view_mode != prev_view_mode {
                    self.draft_diff_view_mode = self.settings.diff_view_mode;
                    let _ = self
                        .db
                        .set_setting("diff_view_mode", self.settings.diff_view_mode.as_str());
                }

                if self.settings.show_staged_feature {
                    ui.selectable_value(&mut self.stage_filter, StageFilter::All, "Todos");
                    ui.selectable_value(
                        &mut self.stage_filter,
                        StageFilter::Unstaged,
                        "Pendientes",
                    );
                    ui.selectable_value(&mut self.stage_filter, StageFilter::Staged, "Staged");
                }

                self.ensure_diff_match_counts();
                let filtered_indices = self.filtered_diff_indices();
                let all_collapsed = self.are_filtered_diffs_all_collapsed(&filtered_indices);
                let (toggle_label, toggle_tip) = if all_collapsed {
                    (
                        if compact_toolbar {
                            icons::CHEVRON_RIGHT.to_string()
                        } else {
                            format!("{} Expandir todo", icons::CHEVRON_RIGHT)
                        },
                        "Expandir todas las tarjetas de diff",
                    )
                } else {
                    (
                        if compact_toolbar {
                            icons::CHEVRON_DOWN.to_string()
                        } else {
                            format!("{} Colapsar todo", icons::CHEVRON_DOWN)
                        },
                        "Colapsar todas las tarjetas de diff",
                    )
                };
                if ui
                    .add(egui::Button::new(toggle_label).selected(all_collapsed))
                    .on_hover_text(toggle_tip)
                    .clicked()
                {
                    self.set_filtered_diffs_collapsed(&filtered_indices, !all_collapsed);
                }
            });

            ui.separator();

            self.render_working_tab(ctx, ui);
        });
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
        ui.horizontal_wrapped(|ui| {
            ui.heading(project_display_title(rec, &self.cached_duplicate_names));
            if !rec.tag.is_empty() {
                let bg = parse_hex_color(&rec.color).unwrap_or(pal.ref_local_bg);
                ui.label(
                    RichText::new(&rec.tag)
                        .small()
                        .color(Color32::WHITE)
                        .background_color(bg),
                );
            }
            if let Some(branch) = &item.branch {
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
                            if ui.selectable_label(false, "Gestionar ramas...").clicked() {
                                open_branch_mgr = true;
                            }
                        })
                        .response
                        .on_hover_text("Cambiar de rama local o gestionar ramas");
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
                        "Ramas"
                    };
                    if ui
                        .selectable_label(self.show_branches_modal, ram_label)
                        .on_hover_text("Gestionar ramas locales y remotas (crear, renombrar, eliminar)")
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
                        .on_hover_text("Gestionar ramas locales y remotas (crear, renombrar, eliminar)")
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
                            .selectable_label(self.show_branches_modal, "Ramas")
                            .on_hover_text("Gestionar ramas locales y remotas (crear, renombrar, eliminar)")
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
                .on_hover_text("Editar alias y etiqueta")
                .clicked()
            {
                self.open_edit_project_modal(rec);
            }
        });
        ui.add(
            egui::Label::new(RichText::new(&rec.path).small().color(pal.text_muted)).truncate(),
        )
        .on_hover_text(&rec.path);
    }

    fn render_topbar_actions(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        repo_path: &str,
        compact: bool,
        right_to_left: bool,
    ) {
        #[derive(Clone, Copy)]
        enum TopbarActionKind {
            Refresh,
            Explorer,
            Terminal,
            Editor,
            Stash,
            History,
            Staged,
        }

        const ORDER: [TopbarActionKind; 7] = [
            TopbarActionKind::Refresh,
            TopbarActionKind::Explorer,
            TopbarActionKind::Terminal,
            TopbarActionKind::Editor,
            TopbarActionKind::Stash,
            TopbarActionKind::History,
            TopbarActionKind::Staged,
        ];

        for i in 0..ORDER.len() {
            let kind = if right_to_left {
                ORDER[ORDER.len() - 1 - i]
            } else {
                ORDER[i]
            };

            match kind {
                TopbarActionKind::Staged => {
                    if self.settings.show_staged_feature {
                        let staged_count = self
                            .working_files
                            .iter()
                            .filter(|f| f.is_staged())
                            .count();
                        let label = if compact {
                            format!("{} {staged_count}", icons::GIT_COMMIT)
                        } else {
                            format!("{} Preparados ({staged_count})", icons::GIT_COMMIT)
                        };
                        if ui
                            .selectable_label(self.show_staged_panel, label)
                            .on_hover_text(
                                "Mostrar u ocultar lista de archivos preparados y commit",
                            )
                            .clicked()
                        {
                            self.show_staged_panel = !self.show_staged_panel;
                        }
                    }
                }
                TopbarActionKind::History => {
                    let label = if compact {
                        icons::HISTORY.to_string()
                    } else {
                        format!("{} Historial", icons::HISTORY)
                    };
                    if ui
                        .selectable_label(self.show_history_modal, label)
                        .on_hover_text("Ver historial de commits (Git Log), rollback y respaldos")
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
                            .add_enabled(!self.is_running_git_action, egui::Button::new(label))
                            .on_hover_text("Guardar cambios locales en un respaldo (Stash)")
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
                        } else {
                            format!("{} Abrir en {editor_name}", icons::LINK_EXTERNAL)
                        };
                        if ui
                            .button(label)
                            .on_hover_text(format!("Abrir en {editor_name} ({editor_cmd})"))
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
                        let term_hint = if self.settings.terminal_preset == TerminalPreset::Custom {
                            format!(
                                "Abrir terminal en el proyecto ({})",
                                self.settings.terminal_custom_command.trim()
                            )
                        } else {
                            format!(
                                "Abrir terminal en el proyecto ({})",
                                self.settings.terminal_preset.label()
                            )
                        };
                        let label = if compact {
                            icons::TERMINAL.to_string()
                        } else {
                            format!("{} Terminal", icons::TERMINAL)
                        };
                        if ui.button(label).on_hover_text(term_hint).clicked() {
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
                TopbarActionKind::Explorer => {
                    let label = if compact {
                        icons::FOLDER_OPENED.to_string()
                    } else {
                        format!("{} {FILE_MANAGER_LABEL}", icons::FOLDER_OPENED)
                    };
                    if ui
                        .button(label)
                        .on_hover_text(format!("Abrir carpeta del proyecto en {FILE_MANAGER_LABEL}"))
                        .clicked()
                    {
                        git::open_in_explorer(repo_path);
                    }
                }
                TopbarActionKind::Refresh => {
                    if ui
                        .button(icons::REFRESH)
                        .on_hover_text("Refrescar cambios")
                        .clicked()
                    {
                        self.refresh_current_project(true, Some(ctx));
                    }
                }
            }
        }
    }

    fn render_working_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let pal = theme::palette(self.settings.theme);

        ui.horizontal(|ui| {
            let count = self.working_files.len();
            ui.strong(format!("Archivos modificados ({count})"));
            if self.is_loading_repo {
                ui.spinner();
                ui.label(RichText::new("Cargando cambios...").color(pal.text_muted));
            } else if count == 0 {
                ui.label(RichText::new("— Working tree limpio").color(pal.text_muted));
            } else if ui.small_button("Ver todos").clicked() {
                self.show_files_dialog = true;
            }
        });
        ui.add_space(4.0);

        self.ensure_diff_match_counts();

        let filtered_indices = self.filtered_diff_indices();
        let total_filtered = filtered_indices.len();
        let visible_slice_len = self.visible_working_count.min(total_filtered);
        let visible: Vec<&FileDiff> = filtered_indices[..visible_slice_len]
            .iter()
            .map(|&idx| &self.working_file_diffs[idx])
            .collect();

        let empty_hint = if self.is_loading_repo {
            "Cargando diferencias..."
        } else {
            "Sin diferencias para mostrar."
        };
        let editor_label = self
            .settings
            .resolved_editor()
            .map(|(name, _, _)| name);
        let avail_w = ui.available_width();
        let effective_unified = self
            .settings
            .diff_view_mode
            .resolve_unified(avail_w);
        let compact_cards = self
            .settings
            .toolbar_density
            .resolve_compact_cards(avail_w);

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
                git_action_busy: self.is_running_git_action,
                show_stage_actions: self.settings.show_staged_feature,
                allow_discard: true,
                editor_label: editor_label.as_deref(),
                search_query: &self.text_search_query,
                search_case_sensitive: self.text_search_options.case_sensitive,
                search_whole_word: self.text_search_options.whole_word,
                search_match_counts: search_counts_ref,
                scroll_to_card: self.pending_scroll_to_file.as_ref(),
                scroll_salt_prefix: "hscroll",
                left_title: "Archivo previo",
                right_title: "Archivo cambiado",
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
                if ui.button(format!("Cargar más ({rem} restantes)")).clicked() {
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
        ui.strong("Commit");
        ui.add_space(4.0);
        let msg_resp = ui.add(
            egui::TextEdit::multiline(commit_message)
                .id(egui::Id::new("commit_message_input"))
                .hint_text(format!(
                    "Escribe el mensaje de commit... ({CMD_KEY}+Enter para confirmar)"
                ))
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        if ui
            .checkbox(commit_amend, "Enmendar último commit (--amend)")
            .on_hover_text("Reemplaza el último commit local combinando los cambios preparados")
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
                format!("{} Enmendar ({staged_count})", icons::GIT_COMMIT)
            } else {
                format!("{} Commit ({staged_count})", icons::GIT_COMMIT)
            };
            let commit_label = RichText::new(btn_text).color(if can_commit {
                pal.commit_btn_fg
            } else {
                pal.text_muted
            });
            let commit_btn = egui::Button::new(commit_label).fill(if can_commit {
                pal.commit_btn_enabled
            } else {
                pal.commit_btn_disabled
            });
            if ui.add_enabled(can_commit, commit_btn).clicked() {
                *commit_clicked = true;
            }
            if is_running_git_action {
                ui.spinner();
            }
        });
        ui.add_space(4.0);
    }

    fn render_staged_panel(&mut self, ctx: &egui::Context) {
        let pal = theme::palette(self.settings.theme);
        let staged_files: Vec<WorkingFile> = self
            .working_files
            .iter()
            .filter(|f| f.is_staged())
            .cloned()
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
        let max_panel_w = (ctx.screen_rect().width() * 0.45).max(220.0);

        egui::SidePanel::right("staged_panel")
            .default_width(300.0)
            .min_width(220.0)
            .max_width(max_panel_w)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let toggle_icon = if files_collapsed {
                        icons::CHEVRON_RIGHT
                    } else {
                        icons::CHEVRON_DOWN
                    };
                    let toggle_tip = if files_collapsed {
                        "Expandir lista de archivos preparados"
                    } else {
                        "Colapsar lista de archivos preparados"
                    };
                    if ui
                        .small_button(toggle_icon)
                        .on_hover_text(toggle_tip)
                        .clicked()
                    {
                        toggle_list_collapsed = true;
                    }
                    if ui
                        .selectable_label(
                            false,
                            RichText::new(format!(
                                "{} Preparados ({staged_count})",
                                icons::GIT_COMMIT
                            ))
                            .strong(),
                        )
                        .on_hover_text(toggle_tip)
                        .clicked()
                    {
                        toggle_list_collapsed = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(icons::CLOSE)
                            .on_hover_text("Ocultar panel")
                            .clicked()
                        {
                            self.show_staged_panel = false;
                        }
                        if staged_count > 0
                            && ui
                                .add_enabled(
                                    !self.is_running_git_action,
                                    egui::Button::new("Quitar todos").small(),
                                )
                                .clicked()
                        {
                            unstage_all_clicked = true;
                        }
                        if has_unstaged
                            && ui
                                .add_enabled(
                                    !self.is_running_git_action,
                                    egui::Button::new("Agregar todos").small(),
                                )
                                .on_hover_text("git add -A")
                                .clicked()
                        {
                            stage_all_clicked = true;
                        }
                    });
                });

                ui.separator();

                if files_collapsed {
                    let summary_text = if staged_count == 0 {
                        "Sin archivos en stage (lista colapsada)".to_string()
                    } else {
                        format!("Lista colapsada — {staged_count} archivo(s) preparado(s)")
                    };
                    if ui
                        .selectable_label(false, RichText::new(summary_text).small().color(pal.text_muted))
                        .on_hover_text("Haz clic para mostrar la lista de archivos preparados")
                        .clicked()
                    {
                        toggle_list_collapsed = true;
                    }
                    ui.separator();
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
                } else {
                    egui::TopBottomPanel::bottom("commit_box_panel")
                        .show_separator_line(true)
                        .show_inside(ui, |ui| {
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
                        });

                    ScrollArea::vertical().show(ui, |ui| {
                        if staged_files.is_empty() {
                            ui.label(
                                RichText::new(
                                    "No hay archivos en stage.\nUsa \"+ Agregar\" en cualquier cambio para prepararlo.",
                                )
                                .small()
                                .color(pal.text_muted),
                            );
                        } else {
                            for f in &staged_files {
                                let st_label = f.staged_status_label();
                                let st_color = match st_label.as_str() {
                                    "A" => pal.status_added,
                                    "D" => pal.status_deleted,
                                    "R" => pal.status_renamed,
                                    _ => pal.status_modified,
                                };

                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .stroke(Stroke::new(1.0_f32, pal.card_border))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&st_label)
                                                    .monospace()
                                                    .strong()
                                                    .color(st_color),
                                            );
                                            let display_name = Path::new(&f.path)
                                                .file_name()
                                                .map(|n| n.to_string_lossy().into_owned())
                                                .unwrap_or_else(|| f.path.clone());
                                            ui.add(
                                                egui::Label::new(RichText::new(display_name))
                                                    .truncate(),
                                            )
                                            .on_hover_text(&f.path);

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new(icons::REMOVE).small(),
                                                        )
                                                        .on_hover_text("Quitar de preparados")
                                                        .clicked()
                                                    {
                                                        unstage_target = Some(f.path.clone());
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(3.0);
                            }
                        }
                    });
                }
            });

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
        self.render_drop_stash_confirm_modal(ctx);
        self.render_discard_confirm_modal(ctx);
        self.render_stash_create_modal(ctx);
        self.render_switch_branch_confirm_modal(ctx);
        self.render_branches_modal(ctx);
        self.render_create_branch_modal(ctx);
        self.render_rename_branch_modal(ctx);
        self.render_delete_branch_modal(ctx);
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

        egui::Window::new(format!(
            "Archivos modificados ({})",
            self.working_files.len()
        ))
        .id(egui::Id::new("modified_files_window"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
        .open(&mut open)
        .collapsible(false)
        .default_width(640.0_f32.min(max_w))
        .max_width(max_w)
        .max_height(max_h)
        .show(ctx, |ui| {
            ui.label(
                RichText::new("Haz clic en cualquier archivo para ir directamente a su diff.")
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
                            .on_hover_text("Ir al diff de este archivo")
                            .clicked()
                        {
                            jump_to_file = Some(f.path.clone());
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui
                                    .small_button(icons::COPY)
                                    .on_hover_text("Copiar ruta")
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
                self.show_toast("Este archivo no tiene vista previa de diff disponible");
            }
        }
    }

    fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings_dialog {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_settings_dialog;
        let mut save_clicked = false;
        let mut cancel_clicked = false;
        let mut test_toast_clicked = false;
        let mut validate_clicked = false;
        let mut browse_exe_clicked = false;
        let mut validate_terminal_clicked = false;
        let mut browse_terminal_exe_clicked = false;
        let prev_preset = self.draft_editor_preset;
        let prev_terminal_preset = self.draft_terminal_preset;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let form_scroll_h = (screen.height() - 175.0).max(160.0);

        egui::Window::new("Configuración")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(500.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsModalTab::Ui,
                        format!("{} Interfaz (UI)", icons::COLOR_MODE),
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsModalTab::General,
                        format!("{} General", icons::GEAR),
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsModalTab::Tools,
                        format!("{} Herramientas", icons::TERMINAL),
                    );
                });
                ui.separator();

                ScrollArea::vertical()
                    .max_height(form_scroll_h)
                    .show(ui, |ui| match self.settings_tab {
                        SettingsModalTab::Ui => {
                            ui.strong("Apariencia");
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Tema:");
                                egui::ComboBox::from_id_salt("settings_theme_mode")
                                    .width(200.0)
                                    .selected_text(self.draft_theme.label())
                                    .show_ui(ui, |ui| {
                                        for mode in ThemeMode::ALL {
                                            ui.selectable_value(
                                                &mut self.draft_theme,
                                                mode,
                                                mode.label(),
                                            );
                                        }
                                    });
                            });
                            ui.horizontal(|ui| {
                                ui.label("Escala de interfaz:");
                                let current_label = if self.draft_ui_scale_percent == 100 {
                                    "100% (Predeterminado)".to_string()
                                } else {
                                    format!("{}%", self.draft_ui_scale_percent)
                                };
                                egui::ComboBox::from_id_salt("settings_ui_scale")
                                    .width(190.0)
                                    .selected_text(current_label)
                                    .show_ui(ui, |ui| {
                                        for preset in db::UI_SCALE_PRESETS {
                                            let label = if preset == 100 {
                                                "100% (Predeterminado)".to_string()
                                            } else {
                                                format!("{preset}%")
                                            };
                                            ui.selectable_value(
                                                &mut self.draft_ui_scale_percent,
                                                preset,
                                                label,
                                            );
                                        }
                                    });
                                ui.label(
                                    RichText::new(format!("{CMD_KEY} + / - / 0"))
                                        .small()
                                        .color(pal.text_muted),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label("Vista de diferencias:");
                                egui::ComboBox::from_id_salt("settings_diff_view_mode")
                                    .width(230.0)
                                    .selected_text(self.draft_diff_view_mode.label())
                                    .show_ui(ui, |ui| {
                                        for mode in DiffViewMode::ALL {
                                            ui.selectable_value(
                                                &mut self.draft_diff_view_mode,
                                                mode,
                                                mode.label(),
                                            );
                                        }
                                    });
                            });
                            if self.draft_diff_view_mode == DiffViewMode::Auto {
                                ui.label(
                                    RichText::new("Usa vista Unificada (1 columna) en ventanas angostas (< 920 px) como laptop.")
                                        .small()
                                        .color(pal.text_muted),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.label("Botones de barra:");
                                egui::ComboBox::from_id_salt("settings_toolbar_density")
                                    .width(230.0)
                                    .selected_text(self.draft_toolbar_density.label())
                                    .show_ui(ui, |ui| {
                                        for density in ToolbarDensity::ALL {
                                            ui.selectable_value(
                                                &mut self.draft_toolbar_density,
                                                density,
                                                density.label(),
                                            );
                                        }
                                    });
                            });
                            if self.draft_toolbar_density == ToolbarDensity::Auto {
                                ui.label(
                                    RichText::new("Compacta automáticamente botones a solo iconos con tooltip en pantallas modestas.")
                                        .small()
                                        .color(pal.text_muted),
                                );
                            }

                            ui.add_space(8.0);
                            ui.separator();
                            ui.strong("Notificaciones");
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Posición:");
                                egui::ComboBox::from_id_salt("settings_toast_position")
                                    .width(230.0)
                                    .selected_text(self.draft_toast_position.label())
                                    .show_ui(ui, |ui| {
                                        for pos in ToastPosition::ALL {
                                            ui.selectable_value(
                                                &mut self.draft_toast_position,
                                                pos,
                                                pos.label(),
                                            );
                                        }
                                    });
                            });
                            let default_toast_bg = theme::palette(self.draft_theme).toast_bg;
                            let cur_toast_color =
                                parse_hex_color(&self.draft_toast_color).unwrap_or(default_toast_bg);
                            ui.horizontal(|ui| {
                                ui.label("Color de fondo:");
                                let mut rgb = [
                                    cur_toast_color.r(),
                                    cur_toast_color.g(),
                                    cur_toast_color.b(),
                                ];
                                if ui.color_edit_button_srgb(&mut rgb).changed() {
                                    self.draft_toast_color =
                                        format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                                }
                                let color_text = if self.draft_toast_color.trim().is_empty() {
                                    "Predeterminado del tema"
                                } else {
                                    self.draft_toast_color.as_str()
                                };
                                ui.label(RichText::new(color_text).small().color(pal.text_muted));
                                if !self.draft_toast_color.trim().is_empty()
                                    && ui.small_button("Restablecer").clicked()
                                {
                                    self.draft_toast_color.clear();
                                }
                                if ui
                                    .small_button("Probar")
                                    .on_hover_text(
                                        "Mostrar una notificación de ejemplo con esta posición y color",
                                    )
                                    .clicked()
                                {
                                    test_toast_clicked = true;
                                }
                            });
                            ui.add_space(4.0);
                            let preview_fg = contrasting_text_color(cur_toast_color);
                            egui::Frame::NONE
                                .fill(cur_toast_color)
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(12, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} Vista previa de notificación",
                                            icons::CHECK
                                        ))
                                        .small()
                                        .color(preview_fg),
                                    );
                                });
                        }
                        SettingsModalTab::General => {
                            ui.strong("Comportamiento");
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut self.draft_remember_session,
                                "Recordar sesión al iniciar (reabrir último proyecto)",
                            );
                            ui.checkbox(
                                &mut self.draft_auto_refresh,
                                "Auto-refrescar cambios al enfocar la ventana",
                            );
                            ui.checkbox(
                                &mut self.draft_show_staged_feature,
                                "Mostrar botón y panel de Preparados / Commit",
                            );
                            ui.checkbox(
                                &mut self.draft_enable_remote_branch_actions,
                                "Habilitar acciones de red para ramas remotas (fetch, renombrar, eliminar)",
                            );

                            ui.add_space(8.0);
                            ui.separator();
                            ui.strong("Paginación");
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Cambios mostrados por página:");
                                ui.add(egui::DragValue::new(&mut self.draft_page_size).range(1..=200));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Commits mostrados por página (Git Log):");
                                ui.add(
                                    egui::DragValue::new(&mut self.draft_log_page_size).range(1..=100),
                                );
                            });
                        }
                        SettingsModalTab::Tools => {
                            ui.strong("Editor externo");
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label("Editor:");
                                egui::ComboBox::from_id_salt("settings_editor_preset")
                                    .width(240.0)
                                    .selected_text(self.draft_editor_preset.label())
                                    .show_ui(ui, |ui| {
                                        for preset in EditorPreset::ALL {
                                            ui.selectable_value(
                                                &mut self.draft_editor_preset,
                                                preset,
                                                preset.label(),
                                            );
                                        }
                                    });
                            });

                            if self.draft_editor_preset != prev_preset {
                                self.editor_check_status = None;
                            }

                            if self.draft_editor_preset == EditorPreset::Custom {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label("Nombre:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.draft_editor_custom_name)
                                            .hint_text("Ej. JetBrains Fleet")
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Comando o ruta:");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.draft_editor_custom_command,
                                        )
                                        .hint_text("Ej. code, nvim o C:\\ruta\\editor.exe")
                                        .desired_width(210.0),
                                    );
                                    if ui.button("Examinar...").clicked() {
                                        browse_exe_clicked = true;
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Argumentos:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.draft_editor_custom_args)
                                            .hint_text("{path}")
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            }

                            if self.draft_editor_preset != EditorPreset::None {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Validar").clicked() {
                                        validate_clicked = true;
                                    }
                                    if let Some((ok, msg)) = &self.editor_check_status {
                                        let color = if *ok { pal.success_fg } else { pal.error_fg };
                                        ui.colored_label(color, msg);
                                    }
                                });
                            }

                            ui.add_space(8.0);
                            ui.separator();
                            ui.strong("Terminal externa");
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label("Terminal:");
                                egui::ComboBox::from_id_salt("settings_terminal_preset")
                                    .width(240.0)
                                    .selected_text(self.draft_terminal_preset.label())
                                    .show_ui(ui, |ui| {
                                        for &preset in TerminalPreset::available_for_os() {
                                            ui.selectable_value(
                                                &mut self.draft_terminal_preset,
                                                preset,
                                                preset.label(),
                                            );
                                        }
                                    });
                            });

                            if self.draft_terminal_preset != prev_terminal_preset {
                                self.terminal_check_status = None;
                            }

                            if self.draft_terminal_preset == TerminalPreset::Custom {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label("Comando o ruta:");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.draft_terminal_custom_command,
                                        )
                                        .hint_text("Ej. wt.exe, pwsh, alacritty o ruta al ejecutable")
                                        .desired_width(210.0),
                                    );
                                    if ui.button("Examinar...").clicked() {
                                        browse_terminal_exe_clicked = true;
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Argumentos:");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.draft_terminal_custom_args,
                                        )
                                        .hint_text("Opcional (usa la carpeta del proyecto por defecto; soporta {path})")
                                        .desired_width(f32::INFINITY),
                                    );
                                });
                            }

                            if self.draft_terminal_preset != TerminalPreset::None {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Validar").clicked() {
                                        validate_terminal_clicked = true;
                                    }
                                    if let Some((ok, msg)) = &self.terminal_check_status {
                                        let color = if *ok { pal.success_fg } else { pal.error_fg };
                                        ui.colored_label(color, msg);
                                    }
                                });
                            }
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Guardar").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{APP_NAME} v{APP_VERSION}"))
                                .small()
                                .color(pal.text_muted),
                        );
                    });
                });
            });

        if browse_exe_clicked {
            if let Some(exe) = git::select_executable_dialog() {
                self.draft_editor_custom_command = exe;
                self.editor_check_status = None;
            }
        }

        if browse_terminal_exe_clicked {
            if let Some(exe) = git::select_terminal_executable_dialog() {
                self.draft_terminal_custom_command = exe;
                self.terminal_check_status = None;
            }
        }

        if validate_clicked {
            let cmd = match self.draft_editor_preset {
                EditorPreset::None => "",
                EditorPreset::Custom => self.draft_editor_custom_command.trim(),
                preset => preset.default_command(),
            };
            if cmd.is_empty() {
                self.editor_check_status =
                    Some((false, "Ingresa un comando o ejecutable.".to_string()));
            } else if git::check_editor_available(cmd) {
                self.editor_check_status =
                    Some((true, format!("{} Disponible ({cmd})", icons::CHECK)));
            } else {
                self.editor_check_status =
                    Some((false, format!("No se encontró '{cmd}' en PATH o disco.")));
            }
        }

        if validate_terminal_clicked {
            match git::check_terminal_available(
                self.draft_terminal_preset,
                &self.draft_terminal_custom_command,
            ) {
                Ok(resolved) => {
                    self.terminal_check_status =
                        Some((true, format!("{} Disponible ({resolved})", icons::CHECK)));
                }
                Err(msg) => {
                    self.terminal_check_status = Some((false, msg));
                }
            }
        }

        if test_toast_clicked {
            self.show_toast(
                "Notificación de prueba: así se mostrarán los mensajes largos cuando realices acciones en tus repositorios.",
            );
        }

        if cancel_clicked {
            self.show_settings_dialog = false;
        } else if save_clicked {
            self.settings.diff_page_size = self.draft_page_size.clamp(1, 200);
            self.settings.log_page_size = self.draft_log_page_size.clamp(1, 100);
            self.settings.auto_refresh = self.draft_auto_refresh;
            self.settings.show_staged_feature = self.draft_show_staged_feature;
            self.settings.enable_remote_branch_actions = self.draft_enable_remote_branch_actions;
            if !self.settings.show_staged_feature {
                self.show_staged_panel = false;
                self.stage_filter = StageFilter::All;
            }
            self.settings.remember_session = self.draft_remember_session;
            self.settings.theme = self.draft_theme;
            self.settings.ui_scale_percent =
                db::normalize_ui_scale_percent(self.draft_ui_scale_percent);
            self.draft_ui_scale_percent = self.settings.ui_scale_percent;
            self.settings.diff_view_mode = self.draft_diff_view_mode;
            self.settings.toolbar_density = self.draft_toolbar_density;
            self.settings.toast_position = self.draft_toast_position;
            self.settings.toast_color = self.draft_toast_color.trim().to_string();
            self.settings.editor_preset = self.draft_editor_preset;
            self.settings.editor_custom_name = self.draft_editor_custom_name.trim().to_string();
            self.settings.editor_custom_command =
                self.draft_editor_custom_command.trim().to_string();
            self.settings.editor_custom_args = if self.draft_editor_custom_args.trim().is_empty() {
                "{path}".to_string()
            } else {
                self.draft_editor_custom_args.trim().to_string()
            };
            self.settings.terminal_preset = self.draft_terminal_preset;
            self.settings.terminal_custom_command =
                self.draft_terminal_custom_command.trim().to_string();
            self.settings.terminal_custom_args =
                self.draft_terminal_custom_args.trim().to_string();
            self.apply_ui_scale(ctx);
            theme::apply_theme(ctx, self.settings.theme);
            self.pending_window_chrome_frames = 2;
            ctx.request_repaint();
            if let Err(e) = self.db.save_settings(&self.settings) {
                self.error = Some(e);
            }
            self.visible_working_count = self.settings.diff_page_size;
            self.show_settings_dialog = false;
            self.show_toast("Configuración guardada");
        } else {
            self.show_settings_dialog = open;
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
                "Agregar proyecto",
                name.as_str(),
                path.as_str(),
                *duplicate_name_warning,
            ),
            ProjectModalMode::Edit(rec) => (
                "Editar proyecto",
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

        egui::Window::new(title)
            .id(egui::Id::new("project_form_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(400.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(format!("Carpeta original: {proj_name}"));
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
                                RichText::new(
                                    "Ya tienes otro proyecto con este mismo nombre. Te sugerimos asignarle un alias para distinguirlos.",
                                )
                                .small()
                                .color(pal.warn_box_fg),
                            );
                        });
                }

                ui.add_space(6.0);
                ui.label("Alias (opcional):");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_alias)
                        .hint_text("Ej. Frontend - Cliente A")
                        .desired_width(f32::INFINITY),
                );

                ui.label("Etiqueta (opcional):");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_tag)
                        .hint_text("Ej. Trabajo, Personal, Prod...")
                        .desired_width(f32::INFINITY),
                );

                ui.label("Color identificativo:");
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            self.draft_color.is_empty(),
                            format!("{} Ninguno", icons::CLOSE),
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
                        ProjectModalMode::Add { .. } => "Agregar",
                        ProjectModalMode::Edit(_) => "Guardar",
                    };
                    if ui.button(save_label).clicked() {
                        save_clicked = true;
                    }
                    if matches!(mode, ProjectModalMode::Edit(_))
                        && ui.button("Limpiar alias/etiqueta").clicked()
                    {
                        clear_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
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
                            self.show_toast("Proyecto agregado");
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

        egui::Window::new("Quitar proyecto")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(format!(
                    "¿Quitar '{display_name}' de tu lista? No se borrarán archivos del disco."
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(&rec.path).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Quitar").color(pal.error_fg))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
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
                self.show_toast("Proyecto quitado de la lista");
            }
            self.confirm_delete_project = None;
        } else if cancel_clicked || !open {
            self.confirm_delete_project = None;
        }
    }

    fn render_history_modal(&mut self, ctx: &egui::Context) {
        if !self.show_history_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_history_modal;
        let mut to_refresh = false;
        let mut to_load_more = false;
        let mut to_open_detail: Option<LogCommit> = None;
        let mut to_apply_stash: Option<(String, bool)> = None;
        let mut to_drop_stash: Option<StashEntry> = None;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);
        let history_scroll_h = (max_h - 115.0).clamp(120.0, 410.0);

        egui::Window::new("Historial y Respaldos")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .default_width(740.0_f32.min(max_w))
            .default_height(520.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.history_tab,
                        HistoryModalTab::Log,
                        format!("{} Historial (Git Log)", icons::HISTORY),
                    );
                    ui.selectable_value(
                        &mut self.history_tab,
                        HistoryModalTab::Stashes,
                        format!(
                            "{} Respaldos / Stash ({})",
                            icons::ARCHIVE,
                            self.stashes.len()
                        ),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(icons::REFRESH)
                            .on_hover_text("Recargar historial y respaldos")
                            .clicked()
                        {
                            to_refresh = true;
                        }
                    });
                });

                ui.separator();

                match self.history_tab {
                    HistoryModalTab::Log => {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.history_search)
                                .hint_text(
                                    "Filtrar commits cargados por hash, mensaje o autor...",
                                )
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(6.0);

                        if let Some(err) = &self.history_error {
                            ui.colored_label(pal.error_fg, err);
                        }

                        let q = self.history_search.trim().to_lowercase();
                        ScrollArea::vertical().max_height(history_scroll_h).show(ui, |ui| {
                            let mut shown = 0usize;
                            for c in &self.log_commits {
                                if !q.is_empty()
                                    && !c.short_hash.to_lowercase().contains(&q)
                                    && !c.full_hash.to_lowercase().contains(&q)
                                    && !c.subject.to_lowercase().contains(&q)
                                    && !c.author_name.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;

                                let border = if c.is_head {
                                    pal.card_selected_border
                                } else {
                                    pal.divider
                                };
                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .stroke(Stroke::new(1.0_f32, border))
                                    .corner_radius(5.0)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&c.short_hash)
                                                    .monospace()
                                                    .strong()
                                                    .color(pal.accent_blue),
                                            );
                                            if c.is_head {
                                                ui.label(
                                                    RichText::new("HEAD")
                                                        .small()
                                                        .strong()
                                                        .color(Color32::WHITE)
                                                        .background_color(Color32::from_rgb(
                                                            31, 111, 235,
                                                        )),
                                                );
                                            }
                                            if c.is_merge {
                                                ui.label(
                                                    RichText::new("Merge")
                                                        .small()
                                                        .color(Color32::WHITE)
                                                        .background_color(Color32::from_rgb(
                                                            110, 64, 201,
                                                        )),
                                                );
                                            }
                                            for r in &c.refs {
                                                if r == "HEAD" || r.starts_with("HEAD -> ") {
                                                    continue;
                                                }
                                                let bg = if r.contains('/') {
                                                    pal.ref_remote_bg
                                                } else {
                                                    pal.ref_local_bg
                                                };
                                                ui.label(
                                                    RichText::new(r)
                                                        .small()
                                                        .color(pal.ref_fg)
                                                        .background_color(bg),
                                                );
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.small_button("Ver detalle").clicked() {
                                                        to_open_detail = Some(c.clone());
                                                    }
                                                },
                                            );
                                        });

                                        if ui
                                            .selectable_label(false, RichText::new(&c.subject).strong())
                                            .clicked()
                                        {
                                            to_open_detail = Some(c.clone());
                                        }

                                        ui.label(
                                            RichText::new(format!(
                                                "{} · {} ({})",
                                                c.author_name, c.date_relative, c.date_iso
                                            ))
                                            .small()
                                            .color(pal.text_muted),
                                        );
                                    });
                                ui.add_space(4.0);
                            }

                            if self.is_loading_log {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Cargando historial...");
                                });
                            } else if self.log_commits.is_empty() {
                                ui.label(
                                    RichText::new("Aún no hay commits en este repositorio.")
                                        .color(pal.text_muted),
                                );
                            } else if shown == 0 {
                                ui.label(
                                    RichText::new(
                                        "Ningún commit cargado coincide con el filtro.",
                                    )
                                    .color(pal.text_muted),
                                );
                            }

                            if self.log_has_more && !self.is_loading_log {
                                ui.add_space(4.0);
                                if ui
                                    .button(format!(
                                        "Cargar más (+{})",
                                        self.settings.log_page_size
                                    ))
                                    .clicked()
                                {
                                    to_load_more = true;
                                }
                            }
                        });
                    }
                    HistoryModalTab::Stashes => {
                        ui.label(
                            RichText::new(
                                "Los respaldos (Stash) guardan tus cambios locales de forma segura antes de un rollback o revert.",
                            )
                            .small()
                            .color(pal.text_muted),
                        );
                        ui.add_space(6.0);

                        if let Some(err) = &self.stash_error {
                            ui.colored_label(pal.error_fg, err);
                        }

                        ScrollArea::vertical().max_height(history_scroll_h).show(ui, |ui| {
                            if self.is_loading_stashes {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Cargando respaldos...");
                                });
                            } else if self.stashes.is_empty() {
                                ui.label(
                                    RichText::new("No hay respaldos (Stash) guardados.")
                                        .color(pal.text_muted),
                                );
                            } else {
                                for st in &self.stashes {
                                    egui::Frame::NONE
                                        .fill(pal.card_bg)
                                        .stroke(Stroke::new(1.0_f32, pal.divider))
                                        .corner_radius(5.0)
                                        .inner_margin(egui::Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&st.reference)
                                                        .monospace()
                                                        .strong()
                                                        .color(pal.accent_blue),
                                                );
                                                ui.label(
                                                    RichText::new(&st.date_relative)
                                                        .small()
                                                        .color(pal.text_muted),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new("Eliminar")
                                                                    .small(),
                                                            )
                                                            .clicked()
                                                        {
                                                            to_drop_stash = Some(st.clone());
                                                        }
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new(
                                                                    "Aplicar y quitar",
                                                                )
                                                                .small(),
                                                            )
                                                            .on_hover_text("git stash pop")
                                                            .clicked()
                                                        {
                                                            to_apply_stash =
                                                                Some((st.reference.clone(), true));
                                                        }
                                                        if ui
                                                            .add_enabled(
                                                                !self.is_running_git_action,
                                                                egui::Button::new("Aplicar")
                                                                    .small(),
                                                            )
                                                            .on_hover_text(
                                                                "git stash apply (mantiene el respaldo)",
                                                            )
                                                            .clicked()
                                                        {
                                                            to_apply_stash =
                                                                Some((st.reference.clone(), false));
                                                        }
                                                    },
                                                );
                                            });
                                            ui.label(RichText::new(&st.message).strong());
                                            if !st.files.is_empty() {
                                                ui.add_space(2.0);
                                                let preview = if st.files.len() > 6 {
                                                    format!(
                                                        "{} (+{} más)",
                                                        st.files[..6].join(", "),
                                                        st.files.len() - 6
                                                    )
                                                } else {
                                                    st.files.join(", ")
                                                };
                                                ui.label(
                                                    RichText::new(format!("Archivos: {preview}"))
                                                        .small()
                                                        .color(pal.text_muted),
                                                );
                                            }
                                        });
                                    ui.add_space(4.0);
                                }
                            }
                        });
                    }
                }
            });

        self.show_history_modal = open;
        if to_refresh {
            self.spawn_history_load(ctx, false);
            self.spawn_stash_list(ctx);
        }
        if to_load_more {
            self.spawn_history_load(ctx, true);
        }
        if let Some(commit) = to_open_detail {
            self.open_commit_detail(ctx, commit);
        }
        if let Some((stash_ref, drop_after)) = to_apply_stash {
            self.spawn_apply_stash(ctx, stash_ref, drop_after);
        }
        if let Some(st) = to_drop_stash {
            self.confirm_drop_stash = Some(st);
        }
    }

    fn render_commit_detail_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.selected_commit_detail.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut close_clicked = false;
        let mut copy_hash: Option<String> = None;
        let mut open_rollback: Option<RollbackConfirmState> = None;
        let mut open_revert: Option<RevertConfirmState> = None;
        let mut card_action: Option<DiffCardAction> = None;

        let title = format!(
            "Commit {} — {}",
            state.commit.short_hash, state.commit.subject
        );
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 44.0).max(200.0);

        egui::Window::new(title)
            .id(egui::Id::new("commit_detail_window"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .default_width(820.0_f32.min(max_w))
            .default_height(560.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&state.commit.full_hash)
                            .monospace()
                            .color(pal.accent_blue),
                    );
                    if ui
                        .small_button(format!("{} Copiar hash", icons::COPY))
                        .clicked()
                    {
                        copy_hash = Some(state.commit.full_hash.clone());
                    }
                    if state.commit.is_head {
                        ui.label(
                            RichText::new("HEAD actual")
                                .small()
                                .strong()
                                .color(Color32::WHITE)
                                .background_color(Color32::from_rgb(31, 111, 235)),
                        );
                    }
                    if state.commit.is_merge {
                        ui.label(
                            RichText::new("Commit de Merge")
                                .small()
                                .color(Color32::WHITE)
                                .background_color(Color32::from_rgb(110, 64, 201)),
                        );
                    }
                });

                ui.label(
                    RichText::new(format!(
                        "Autor: {} <{}> · Fecha: {} ({})",
                        state.commit.author_name,
                        state.commit.author_email,
                        state.commit.date_iso,
                        state.commit.date_relative
                    ))
                    .small()
                    .color(pal.text_muted),
                );

                if !state.commit.body.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(pal.card_bg)
                        .inner_margin(8.0)
                        .corner_radius(4.0)
                        .show(ui, |ui| {
                            ui.label(&state.commit.body);
                        });
                }

                if state.is_loading {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Cargando archivos y diff del commit...");
                    });
                } else if let Some(err) = &state.error {
                    ui.add_space(6.0);
                    ui.colored_label(pal.error_fg, err);
                } else if let Some(details) = &state.details {
                    if !details.on_remote_branches.is_empty() {
                        ui.add_space(6.0);
                        egui::Frame::NONE
                            .fill(pal.warn_box_bg)
                            .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                            .corner_radius(4.0)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} Este commit ya existe en rama(s) remota(s): {}. Hacer 'Rollback (reset)' reescribirá el historial; si ya lo compartiste, considera usar 'Revertir'.",
                                        icons::WARNING,
                                        details.on_remote_branches.join(", ")
                                    ))
                                    .small()
                                    .color(pal.warn_box_fg),
                                );
                            });
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.strong(format!("Archivos afectados ({})", details.files.len()));
                        if !state.diffs.is_empty() {
                            let toggle_label = if state.show_diff_preview {
                                format!("{} Ocultar diff del commit", icons::DIFF)
                            } else {
                                format!(
                                    "{} Ver diff del commit ({})",
                                    icons::DIFF,
                                    state.diffs.len()
                                )
                            };
                            if ui.small_button(toggle_label).clicked() {
                                state.show_diff_preview = !state.show_diff_preview;
                            }
                        }
                    });
                    ui.add_space(4.0);

                    let max_scroll_h = if state.show_diff_preview {
                        (max_h - 190.0).clamp(120.0, 360.0)
                    } else {
                        (max_h - 210.0).clamp(110.0, 220.0)
                    };
                    ScrollArea::vertical().max_height(max_scroll_h).show(ui, |ui| {
                        if details.files.is_empty() {
                            ui.label(
                                RichText::new("Sin cambios de archivos en este commit.")
                                    .color(pal.text_muted),
                            );
                        } else {
                            for f in &details.files {
                                let st_color = match f.status.as_str() {
                                    "A" => pal.status_added,
                                    "D" => pal.status_deleted,
                                    "R" => pal.status_renamed,
                                    _ => pal.status_modified,
                                };
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&f.status)
                                            .monospace()
                                            .strong()
                                            .color(st_color),
                                    );
                                    ui.label(&f.path);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let (Some(a), Some(d)) = (f.additions, f.deletions) {
                                                ui.label(
                                                    RichText::new(format!("-{d}"))
                                                        .small()
                                                        .monospace()
                                                        .color(pal.error_fg),
                                                );
                                                ui.label(
                                                    RichText::new(format!("+{a}"))
                                                        .small()
                                                        .monospace()
                                                        .color(pal.success_fg),
                                                );
                                            }
                                        },
                                    );
                                });
                            }
                        }

                        if state.show_diff_preview && !state.diffs.is_empty() {
                            ui.add_space(8.0);
                            ui.separator();
                            let refs: Vec<&FileDiff> = state.diffs.iter().collect();
                            let avail_w = ui.available_width();
                            let unified = self
                                .settings
                                .diff_view_mode
                                .resolve_unified(avail_w);
                            let compact_cards = self
                                .settings
                                .toolbar_density
                                .resolve_compact_cards(avail_w);
                            let opts = DiffRenderOptions {
                                word_wrap: self.settings.word_wrap,
                                unified_mode: unified,
                                default_collapsed: false,
                                compact_buttons: compact_cards,
                                git_action_busy: true,
                                show_stage_actions: false,
                                allow_discard: false,
                                editor_label: None,
                                search_query: "",
                                search_case_sensitive: false,
                                search_whole_word: false,
                                search_match_counts: None,
                                scroll_to_card: None,
                                scroll_salt_prefix: "commit_hscroll",
                                left_title: "Antes",
                                right_title: "En este commit",
                                copied_path: &self.copied_path,
                                empty_hint: "Sin diff disponible.",
                            };
                            card_action = diff_view::render_file_cards(
                                ui,
                                &refs,
                                &mut state.collapsed,
                                &mut state.expanded,
                                &pal,
                                &opts,
                            );
                        }
                    });
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let can_rollback = !state.commit.is_head && !self.is_running_git_action;
                    let rb_btn = egui::Button::new(format!(
                        "{} Rollback a este commit",
                        icons::DISCARD
                    ));
                    let rb_resp = ui.add_enabled(can_rollback, rb_btn);
                    if state.commit.is_head {
                        rb_resp.on_disabled_hover_text("Este commit ya es tu HEAD actual.");
                    } else if rb_resp.clicked() {
                        let on_remote = state
                            .details
                            .as_ref()
                            .map(|d| d.on_remote_branches.clone())
                            .unwrap_or_default();
                        open_rollback = Some(RollbackConfirmState {
                            commit: state.commit.clone(),
                            mode: ResetMode::Mixed,
                            stash_first: !self.working_files.is_empty(),
                            on_remote,
                        });
                    }

                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(format!(
                                "{} Revertir este commit",
                                icons::HISTORY
                            )),
                        )
                        .on_hover_text("Crea un nuevo commit inverso sin borrar historial")
                        .clicked()
                    {
                        open_revert = Some(RevertConfirmState {
                            commit: state.commit.clone(),
                            stash_first: !self.working_files.is_empty(),
                        });
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cerrar").clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });

        if open && !close_clicked {
            self.selected_commit_detail = Some(state);
        }
        if let Some(hash) = copy_hash {
            ctx.copy_text(hash);
            self.show_toast("Hash copiado al portapapeles");
        }
        if let Some(act) = card_action {
            self.handle_card_action(ctx, act);
        }
        if let Some(rb) = open_rollback {
            self.confirm_rollback = Some(rb);
        }
        if let Some(rv) = open_revert {
            self.confirm_revert = Some(rv);
        }
    }

    fn render_rollback_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut rb) = self.confirm_rollback.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Confirmar Rollback")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(480.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Volver al commit {} — {}",
                    rb.commit.short_hash, rb.commit.subject
                ));

                if !rb.on_remote.is_empty() {
                    ui.add_space(6.0);
                    ui.colored_label(
                        pal.warn_box_fg,
                        format!(
                            "{} Advertencia: este commit ya está en remoto ({}).",
                            icons::WARNING,
                            rb.on_remote.join(", ")
                        ),
                    );
                }

                ui.add_space(8.0);
                ui.strong("Modo de rollback (git reset):");
                ui.radio_value(
                    &mut rb.mode,
                    ResetMode::Soft,
                    "Suave (--soft): conserva cambios posteriores en Preparados (Staged)",
                );
                ui.radio_value(
                    &mut rb.mode,
                    ResetMode::Mixed,
                    "Pendientes (--mixed): conserva cambios posteriores como Modificados",
                );
                ui.radio_value(
                    &mut rb.mode,
                    ResetMode::Hard,
                    "Completo (--hard): descarta los commits posteriores del árbol de trabajo",
                );

                if !self.working_files.is_empty() {
                    ui.add_space(8.0);
                    egui::Frame::NONE
                        .fill(pal.sub_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.divider))
                        .corner_radius(4.0)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.strong(format!(
                                "Tienes {} cambio(s) local(es) sin commitear:",
                                self.working_files.len()
                            ));
                            let preview_limit = 5;
                            for f in self.working_files.iter().take(preview_limit) {
                                ui.label(
                                    RichText::new(format!("  {}  {}", f.status, f.path))
                                        .small()
                                        .monospace(),
                                );
                            }
                            if self.working_files.len() > preview_limit {
                                ui.label(
                                    RichText::new(format!(
                                        "  ... y {} archivo(s) más",
                                        self.working_files.len() - preview_limit
                                    ))
                                    .small()
                                    .color(pal.text_muted),
                                );
                            }
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut rb.stash_first,
                                "Guardar cambios locales en un respaldo (Stash) antes del rollback",
                            );
                        });
                }

                if rb.mode == ResetMode::Hard {
                    ui.add_space(6.0);
                    let warn_text = if !self.working_files.is_empty() && !rb.stash_first {
                        "PELIGRO: --hard sin Stash eliminará permanentemente tus cambios locales y los commits posteriores."
                    } else {
                        "Atención: --hard descartará del historial actual los commits posteriores a este punto."
                    };
                    ui.colored_label(pal.error_fg, warn_text);
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let confirm_text = RichText::new("Confirmar Rollback").color(Color32::WHITE);
                    let btn = egui::Button::new(confirm_text).fill(if rb.mode == ResetMode::Hard {
                        Color32::from_rgb(182, 35, 36)
                    } else {
                        Color32::from_rgb(31, 111, 235)
                    });
                    if ui.add_enabled(!self.is_running_git_action, btn).clicked() {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_rollback(ctx, rb.commit, rb.mode, rb.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_rollback = Some(rb);
        }
    }

    fn render_revert_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut rv) = self.confirm_revert.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Confirmar Revert")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(450.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Se creará un nuevo commit que deshace los cambios de {} — {}",
                    rv.commit.short_hash, rv.commit.subject
                ));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("El historial previo no se borra (seguro para ramas ya subidas).")
                        .small()
                        .color(pal.text_muted),
                );

                if !self.working_files.is_empty() {
                    ui.add_space(8.0);
                    ui.checkbox(
                        &mut rv.stash_first,
                        format!(
                            "Guardar {} cambio(s) local(es) en Stash antes de revertir",
                            self.working_files.len()
                        ),
                    );
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new("Confirmar Revert"),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_revert(ctx, rv.commit, rv.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_revert = Some(rv);
        }
    }

    fn render_drop_stash_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(st) = self.confirm_drop_stash.clone() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Eliminar respaldo (Stash)")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(format!("¿Eliminar {} permanentemente?", st.reference));
                ui.add_space(4.0);
                ui.label(RichText::new(&st.message).small().color(pal.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new(RichText::new("Eliminar").color(pal.error_fg)),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_drop_stash(ctx, st.reference);
            self.confirm_drop_stash = None;
        } else if cancel_clicked || !open {
            self.confirm_drop_stash = None;
        }
    }

    fn render_discard_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.confirm_discard_file.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Descartar cambios")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                let msg = if state.is_untracked {
                    format!("¿Eliminar el archivo sin seguimiento '{}'?", state.file_path)
                } else {
                    format!(
                        "¿Descartar los cambios locales en '{}'?",
                        state.file_path
                    )
                };
                ui.label(msg);
                ui.add_space(4.0);
                ui.checkbox(
                    &mut state.stash_first,
                    "Guardar respaldo en Stash antes de descartar",
                );
                if !state.stash_first {
                    ui.add_space(4.0);
                    ui.colored_label(
                        pal.error_fg,
                        "Esta acción revertirá el archivo en tu disco y no se puede deshacer.",
                    );
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let btn_label = RichText::new("Confirmar descarte").color(Color32::WHITE);
                    let btn = egui::Button::new(btn_label).fill(Color32::from_rgb(182, 35, 36));
                    if ui.add_enabled(!self.is_running_git_action, btn).clicked() {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_discard_file(ctx, state.file_path, state.is_untracked, state.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_discard_file = Some(state);
        }
    }

    fn render_stash_create_modal(&mut self, ctx: &egui::Context) {
        if !self.show_stash_create_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_stash_create_modal;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Guardar respaldo (Stash)")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Se guardarán tus {} cambio(s) actual(es) en Stash y el árbol de trabajo quedará limpio.",
                        self.working_files.len()
                    ))
                    .small()
                    .color(pal.text_muted),
                );
                ui.add_space(6.0);
                ui.label("Descripción (opcional):");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_stash_message)
                        .hint_text("Ej. WIP antes de probar rama")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.draft_stash_include_untracked,
                    "Incluir archivos nuevos sin seguimiento (-u)",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new("Guardar en Stash"),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            let msg = self.draft_stash_message.clone();
            let inc = self.draft_stash_include_untracked;
            self.show_stash_create_modal = false;
            self.spawn_create_stash(ctx, msg, inc);
        } else if cancel_clicked || !open {
            self.show_stash_create_modal = false;
        }
    }

    fn render_switch_branch_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.confirm_switch_branch.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Cambiar de rama local")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Cambiar a la rama '{}' con {} cambio(s) local(es) pendiente(s).",
                    state.target_branch,
                    self.working_files.len()
                ));
                ui.add_space(6.0);
                ui.checkbox(
                    &mut state.stash_first,
                    "Guardar cambios en Stash antes de cambiar de rama (recomendado)",
                );
                if !state.stash_first {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Si algún archivo modificado entra en conflicto con la rama destino, Git cancelará el cambio de forma segura.",
                        )
                        .small()
                        .color(pal.text_muted),
                    );
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new("Cambiar rama"),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            self.spawn_switch_branch(ctx, state.target_branch, state.stash_first);
        } else if !cancel_clicked && open {
            self.confirm_switch_branch = Some(state);
        }
    }

    fn render_branches_modal(&mut self, ctx: &egui::Context) {
        if !self.show_branches_modal {
            return;
        }
        let pal = theme::palette(self.settings.theme);
        let mut open = self.show_branches_modal;
        let mut refresh_local_clicked = false;
        let mut fetch_prune_clicked = false;
        let mut open_create_clicked = false;
        let mut switch_to_branch: Option<String> = None;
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

        egui::Window::new("Gestión de Ramas")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 22.0))
            .open(&mut open)
            .collapsible(false)
            .default_width(740.0_f32.min(max_w))
            .default_height(520.0_f32.min(max_h))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.branch_modal_tab,
                        BranchModalTab::Local,
                        format!(
                            "{} Locales ({})",
                            icons::GIT_BRANCH,
                            self.branch_catalog.local.len()
                        ),
                    );
                    ui.selectable_value(
                        &mut self.branch_modal_tab,
                        BranchModalTab::Remote,
                        format!(
                            "{} Remotas ({})",
                            icons::LINK_EXTERNAL,
                            self.branch_catalog.remote.len()
                        ),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.is_loading_branches,
                                egui::Button::new(icons::REFRESH),
                            )
                            .on_hover_text("Recargar lista local de ramas")
                            .clicked()
                        {
                            refresh_local_clicked = true;
                        }
                        let fetch_label = if compact_modal {
                            format!("{} Fetch", icons::REFRESH)
                        } else {
                            format!("{} Fetch (--prune)", icons::REFRESH)
                        };
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                egui::Button::new(fetch_label),
                            )
                            .on_hover_text("Sincronizar referencias remotas y limpiar ramas ya eliminadas en el servidor")
                            .clicked()
                        {
                            fetch_prune_clicked = true;
                        }
                        let new_branch_label = if compact_modal {
                            format!("{} Nueva", icons::ADD)
                        } else {
                            format!("{} Nueva rama", icons::ADD)
                        };
                        if ui
                            .add_enabled(
                                !self.is_running_git_action,
                                egui::Button::new(new_branch_label),
                            )
                            .on_hover_text("Crear nueva rama local")
                            .clicked()
                        {
                            open_create_clicked = true;
                        }
                    });
                });

                ui.separator();

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.branch_search)
                            .hint_text("Filtrar ramas por nombre o último commit...")
                            .desired_width(f32::INFINITY),
                    );
                });
                ui.add_space(4.0);

                if self.is_loading_branches || self.is_running_git_action {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let status = if self.is_running_git_action {
                            "Ejecutando operación de rama..."
                        } else {
                            "Cargando ramas..."
                        };
                        ui.label(RichText::new(status).small().color(pal.text_muted));
                    });
                }

                if self.branch_error.is_some() || self.branch_fallback_cmd.is_some() {
                    egui::Frame::NONE
                        .fill(pal.warn_box_bg)
                        .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if let Some(err) = &self.branch_error {
                                ui.label(RichText::new(err).small().color(pal.warn_box_fg));
                            }
                            if let Some(cmd) = &self.branch_fallback_cmd {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("Alternativa manual (usa tus credenciales en consola):")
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
                                        .small_button(format!("{} Copiar comando", icons::COPY))
                                        .clicked()
                                    {
                                        copy_fallback_cmd = Some(cmd.clone());
                                    }
                                    if self.settings.has_terminal_button()
                                        && ui
                                            .small_button(format!(
                                                "{} Copiar y abrir Terminal",
                                                icons::TERMINAL
                                            ))
                                            .clicked()
                                    {
                                        terminal_fallback_cmd = Some(cmd.clone());
                                    }
                                    if ui.small_button("Cerrar aviso").clicked() {
                                        clear_notice_clicked = true;
                                    }
                                });
                            } else {
                                ui.add_space(2.0);
                                if ui.small_button("Cerrar aviso").clicked() {
                                    clear_notice_clicked = true;
                                }
                            }
                        });
                    ui.add_space(6.0);
                }

                let q = self.branch_search.trim().to_lowercase();

                match self.branch_modal_tab {
                    BranchModalTab::Local => {
                        ScrollArea::vertical().max_height(list_scroll_h).show(ui, |ui| {
                            let mut shown = 0usize;
                            for b in &self.branch_catalog.local {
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

                                let border = if b.is_current {
                                    pal.card_selected_border
                                } else {
                                    pal.divider
                                };
                                let fill = if b.is_current {
                                    pal.card_selected_bg
                                } else {
                                    pal.card_bg
                                };
                                let upstream_remote = b
                                    .upstream
                                    .as_deref()
                                    .and_then(|u| {
                                        git::parse_upstream_remote(u, &self.branch_catalog.remotes)
                                    });

                                egui::Frame::NONE
                                    .fill(fill)
                                    .stroke(Stroke::new(1.0_f32, border))
                                    .corner_radius(5.0)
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
                                                ui.label(
                                                    RichText::new("Actual")
                                                        .small()
                                                        .strong()
                                                        .color(Color32::WHITE)
                                                        .background_color(Color32::from_rgb(31, 111, 235)),
                                                );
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
                                                    RichText::new("remota eliminada")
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
                                                        egui::Button::new("Eliminar").small(),
                                                    );
                                                    if b.is_current {
                                                        del_btn.on_disabled_hover_text(
                                                            "No puedes eliminar la rama activa",
                                                        );
                                                    } else if del_btn.clicked() {
                                                        delete_local = Some((
                                                            b.name.clone(),
                                                            upstream_remote.clone(),
                                                        ));
                                                    }

                                                    if ui
                                                        .add_enabled(
                                                            !self.is_running_git_action,
                                                            egui::Button::new("Renombrar").small(),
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
                                                                egui::Button::new("Cambiar").small(),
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

                            if shown == 0 && !self.is_loading_branches {
                                ui.label(
                                    RichText::new(
                                        "No hay ramas locales que coincidan con el filtro.",
                                    )
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    }
                    BranchModalTab::Remote => {
                        let banner = if self.settings.enable_remote_branch_actions {
                            "Modo híbrido activo: las acciones remotas usan la autenticación de tu sistema (GitHub CLI, Credential Manager o SSH). Si falla o pide contraseña interactiva, podrás copiar el comando o abrir la Terminal."
                        } else {
                            "Acciones de red desactivadas en Configuración: solo lectura local. Al pedir renombrar o eliminar en remoto se generará el comando listo para copiar o abrir en Terminal."
                        };
                        ui.label(RichText::new(banner).small().color(pal.text_muted));
                        ui.add_space(4.0);

                        ScrollArea::vertical().max_height(list_scroll_h - 28.0).show(ui, |ui| {
                            let mut shown = 0usize;
                            for rb in &self.branch_catalog.remote {
                                if !q.is_empty()
                                    && !rb.full_name.to_lowercase().contains(&q)
                                    && !rb.subject.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                shown += 1;

                                egui::Frame::NONE
                                    .fill(pal.card_bg)
                                    .stroke(Stroke::new(1.0_f32, pal.divider))
                                    .corner_radius(5.0)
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
                                                            egui::Button::new("Eliminar").small(),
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
                                                            egui::Button::new("Renombrar").small(),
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
                                                            egui::Button::new("Crear local").small(),
                                                        )
                                                        .on_hover_text("Crear rama local siguiendo a esta rama remota")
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

                            if shown == 0 && !self.is_loading_branches {
                                ui.label(
                                    RichText::new(
                                        "No hay ramas remotas en caché local (usa 'Fetch (--prune)' si agregaste un remoto).",
                                    )
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    }
                }
            });

        self.show_branches_modal = open;

        if clear_notice_clicked {
            self.branch_error = None;
            self.branch_fallback_cmd = None;
        }
        if let Some(cmd) = copy_fallback_cmd {
            ctx.copy_text(cmd);
            self.show_toast("Comando copiado al portapapeles");
        }
        if let Some(cmd) = terminal_fallback_cmd {
            self.copy_and_open_terminal_with_command(ctx, &cmd);
        }
        if refresh_local_clicked {
            self.spawn_branch_list(ctx);
        } else if fetch_prune_clicked {
            if self.settings.enable_remote_branch_actions {
                self.spawn_fetch_remote_prune(ctx);
            } else {
                self.branch_error = Some(
                    "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:".to_string(),
                );
                self.branch_fallback_cmd = Some(git::build_fetch_prune_command(None));
            }
        } else if open_create_clicked {
            self.create_branch_modal = Some(CreateBranchModalState {
                name: String::new(),
                base_ref: None,
                track_remote: false,
                switch_after_create: true,
                stash_first: !self.working_files.is_empty(),
            });
        } else if let Some(target_branch) = switch_to_branch {
            if self.working_files.is_empty() {
                self.spawn_switch_branch(ctx, target_branch, false);
            } else {
                self.confirm_switch_branch = Some(SwitchBranchConfirmState {
                    target_branch,
                    stash_first: true,
                });
            }
        } else if let Some((old_name, upstream_remote)) = rename_local {
            self.rename_branch_modal = Some(RenameBranchModalState::Local {
                new_name: old_name.clone(),
                old_name,
                upstream_remote,
                also_rename_remote: false,
            });
        } else if let Some((branch, upstream_remote)) = delete_local {
            self.delete_branch_modal = Some(DeleteBranchModalState::Local {
                branch,
                upstream_remote,
                force: false,
                also_delete_remote: false,
                unmerged_hint: false,
            });
        } else if let Some((branch_name, full_name)) = create_from_remote {
            self.create_branch_modal = Some(CreateBranchModalState {
                name: branch_name,
                base_ref: Some(full_name),
                track_remote: true,
                switch_after_create: true,
                stash_first: !self.working_files.is_empty(),
            });
        } else if let Some((remote, old_branch)) = rename_remote {
            self.rename_branch_modal = Some(RenameBranchModalState::Remote {
                remote,
                new_branch: old_branch.clone(),
                old_branch,
            });
        } else if let Some((remote, branch)) = delete_remote {
            self.delete_branch_modal = Some(DeleteBranchModalState::Remote { remote, branch });
        }
    }

    fn render_create_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.create_branch_modal.take() else {
            return;
        };
        let pal = theme::palette(self.settings.theme);

        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_clicked = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 24.0).max(260.0);
        let max_h = (screen.height() - 60.0).max(200.0);

        egui::Window::new("Nueva rama")
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0_f32.min(max_w))
            .max_width(max_w)
            .max_height(max_h)
            .show(ctx, |ui| {
                ui.label("Nombre de la nueva rama:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.name)
                        .hint_text("Ej. feat/nueva-funcion")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);

                let base_label = state
                    .base_ref
                    .as_deref()
                    .unwrap_or("HEAD actual (rama activa)")
                    .to_string();
                ui.horizontal(|ui| {
                    ui.label("Basada en:");
                    egui::ComboBox::from_id_salt("create_branch_base_ref")
                        .width(260.0)
                        .selected_text(base_label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(
                                    &mut state.base_ref,
                                    None,
                                    "HEAD actual (rama activa)",
                                )
                                .clicked()
                            {
                                state.track_remote = false;
                            }
                            if !self.branch_catalog.local.is_empty() {
                                ui.separator();
                                for b in &self.branch_catalog.local {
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
                            if !self.branch_catalog.remote.is_empty() {
                                ui.separator();
                                for rb in &self.branch_catalog.remote {
                                    if ui
                                        .selectable_value(
                                            &mut state.base_ref,
                                            Some(rb.full_name.clone()),
                                            format!("remota: {}", rb.full_name),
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
                        .branch_catalog
                        .remote
                        .iter()
                        .any(|r| Some(r.full_name.as_str()) == state.base_ref.as_deref())
                {
                    ui.checkbox(
                        &mut state.track_remote,
                        "Configurar seguimiento (upstream) con la rama remota (--track)",
                    );
                }

                ui.add_space(4.0);
                ui.checkbox(
                    &mut state.switch_after_create,
                    "Cambiar a la nueva rama al crearla",
                );
                if state.switch_after_create && !self.working_files.is_empty() {
                    ui.checkbox(
                        &mut state.stash_first,
                        "Guardar cambios locales en Stash antes de cambiar",
                    );
                }

                if state.name.trim().is_empty() {
                    ui.label(
                        RichText::new("Ingresa un nombre válido sin espacios.")
                            .small()
                            .color(pal.text_muted),
                    );
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let can_create = !state.name.trim().is_empty() && !self.is_running_git_action;
                    if ui
                        .add_enabled(can_create, egui::Button::new("Crear rama"))
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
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
                state.switch_after_create && state.stash_first && !self.working_files.is_empty(),
            );
        } else if !cancel_clicked && open {
            self.create_branch_modal = Some(state);
        }
    }

    fn render_rename_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.rename_branch_modal.take() else {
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
            RenameBranchModalState::Local { .. } => "Renombrar rama local",
            RenameBranchModalState::Remote { .. } => "Renombrar rama remota",
        };

        egui::Window::new(title)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .collapsible(false)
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
                        ui.label(format!("Rama actual: {old_name}"));
                        ui.add_space(4.0);
                        ui.label("Nuevo nombre:");
                        ui.add(
                            egui::TextEdit::singleline(new_name).desired_width(f32::INFINITY),
                        );
                        if let Some((remote, remote_branch)) = upstream_remote {
                            ui.add_space(6.0);
                            ui.checkbox(
                                also_rename_remote,
                                format!("Renombrar también en remoto ({remote}/{remote_branch})"),
                            );
                            if *also_rename_remote {
                                let note = if self.settings.enable_remote_branch_actions {
                                    "Subirá la nueva rama con -u y eliminará la antigua en el remoto."
                                } else {
                                    "Las acciones remotas están desactivadas: se renombrará en local y se te dará el comando para el remoto."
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
                        ui.label(format!("Rama remota: {remote}/{old_branch}"));
                        ui.add_space(4.0);
                        ui.label("Nuevo nombre en el remoto:");
                        ui.add(
                            egui::TextEdit::singleline(new_branch).desired_width(f32::INFINITY),
                        );
                        ui.add_space(4.0);
                        let note = if self.settings.enable_remote_branch_actions {
                            "Git no tiene un 'rename' remoto atómico: se creará la nueva rama en el remoto y se eliminará la antigua."
                        } else {
                            "Las acciones remotas están desactivadas en Configuración: al confirmar se generará el comando para tu terminal."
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
                            egui::Button::new("Renombrar"),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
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
                        self.branch_error = Some(
                            "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:".to_string(),
                        );
                        self.branch_fallback_cmd = Some(git::build_remote_rename_command(
                            &remote,
                            &old_branch,
                            new_branch.trim(),
                            false,
                        ));
                    }
                }
            }
        } else if !cancel_clicked && open {
            self.rename_branch_modal = Some(state);
        }
    }

    fn render_delete_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.delete_branch_modal.take() else {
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
            DeleteBranchModalState::Local { .. } => "Eliminar rama local",
            DeleteBranchModalState::Remote { .. } => "Eliminar rama remota",
        };

        egui::Window::new(title)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 44.0))
            .open(&mut open)
            .collapsible(false)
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
                        ui.label(format!("¿Eliminar la rama local '{branch}'?"));
                        if *unmerged_hint {
                            ui.add_space(4.0);
                            egui::Frame::NONE
                                .fill(pal.warn_box_bg)
                                .stroke(Stroke::new(1.0_f32, pal.warn_box_border))
                                .corner_radius(4.0)
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(
                                            "Esta rama tiene commits que aún no están integrados (not fully merged). Marca 'Forzar eliminación (-D)' si estás seguro de descartarlos.",
                                        )
                                        .small()
                                        .color(pal.warn_box_fg),
                                    );
                                });
                        }
                        ui.add_space(6.0);
                        ui.checkbox(force, "Forzar eliminación (-D) aunque tenga commits sin fusionar");
                        if let Some((remote, remote_branch)) = upstream_remote {
                            ui.checkbox(
                                also_delete_remote,
                                format!("Eliminar también en remoto ({remote}/{remote_branch})"),
                            );
                        }
                    }
                    DeleteBranchModalState::Remote { remote, branch } => {
                        ui.label(format!(
                            "¿Eliminar la rama remota '{remote}/{branch}' en el servidor?"
                        ));
                        ui.add_space(4.0);
                        let note = if self.settings.enable_remote_branch_actions {
                            "Esta acción ejecutará 'git push --delete' usando las credenciales configuradas en tu equipo."
                        } else {
                            "Las acciones remotas están desactivadas en Configuración: se generará el comando para copiar o ejecutar en Terminal."
                        };
                        ui.label(RichText::new(note).small().color(pal.text_muted));
                    }
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.is_running_git_action,
                            egui::Button::new("Eliminar"),
                        )
                        .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if ui.button("Cancelar").clicked() {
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
                        self.branch_error = Some(
                            "Las acciones remotas están desactivadas en Configuración. Ejecuta este comando en tu terminal:".to_string(),
                        );
                        self.branch_fallback_cmd =
                            Some(git::build_remote_delete_command(&remote, &branch));
                    }
                }
            }
        } else if !cancel_clicked && open {
            self.delete_branch_modal = Some(state);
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
                        "Cargando proyecto..."
                    } else {
                        "Iniciando espacio de trabajo..."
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
        let Some(msg) = self.toast_message.clone() else {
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
        let fg = contrasting_text_color(bg);

        let (anchor, offset) = match pos {
            ToastPosition::TopLeft => (egui::Align2::LEFT_TOP, egui::vec2(16.0, 16.0)),
            ToastPosition::TopCenter => (egui::Align2::CENTER_TOP, egui::vec2(0.0, 16.0)),
            ToastPosition::TopRight => (egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 16.0)),
            ToastPosition::BottomLeft => (egui::Align2::LEFT_BOTTOM, egui::vec2(16.0, -16.0)),
            ToastPosition::BottomCenter => (egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0)),
            ToastPosition::BottomRight => (egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0)),
        };

        let display_text = format!("{} {msg}", icons::CHECK);
        let max_toast_w = (ctx.screen_rect().width() - 32.0).clamp(240.0, 520.0);
        let min_toast_w = 240.0_f32.min(max_toast_w);
        let natural_w = ctx.fonts(|f| {
            f.layout_no_wrap(
                display_text.clone(),
                egui::FontId::proportional(13.5),
                fg,
            )
            .size()
            .x
        });
        let content_w = (natural_w + 46.0).clamp(min_toast_w, max_toast_w);

        let mut dismiss = false;
        egui::Area::new(egui::Id::new(("toast_area", pos.as_str())))
            .order(egui::Order::Foreground)
            .anchor(anchor, offset)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(bg)
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 4],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_black_alpha(95),
                    })
                    .show(ui, |ui| {
                        ui.set_width(content_w);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(icons::CLOSE).small().color(fg))
                                        .frame(false),
                                )
                                .on_hover_text("Cerrar notificación")
                                .clicked()
                            {
                                dismiss = true;
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(display_text).size(13.5).color(fg),
                                    )
                                    .wrap(),
                                );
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
    if let Err(details) = git::check_git_installed() {
        git::show_missing_git_dialog(&details);
        return Ok(());
    }

    let init_size = Database::open()
        .ok()
        .and_then(|db| {
            let s = db.load_settings();
            match (s.window_width, s.window_height) {
                (Some(w), Some(h)) => Some([w as f32, h as f32]),
                _ => None,
            }
        })
        .unwrap_or([1360.0, 880.0]);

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
    use super::load_app_icon;

    #[test]
    fn embedded_app_icon_png_decodes() {
        let icon = load_app_icon().expect("assets/icon.png debe decodificarse correctamente");
        assert_eq!(icon.width, 512);
        assert_eq!(icon.height, 512);
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
    }
}
