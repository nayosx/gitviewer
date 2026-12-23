pub(crate) mod runtime;
pub(crate) mod state;

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui;

pub(crate) use state::{
    APP_NAME, APP_VERSION, MainWorkspaceView, load_app_icon, load_splash_icon_texture,
};

use crate::features::branches::BranchState;
use crate::features::changes::{ChangesState, GitActionResult, RepoLoadResult, StagingState};
use crate::features::conflicts::ConflictState;
use crate::features::graph::GraphState;
use crate::features::history::HistoryState;
use crate::features::search::{SearchOptions, SearchState};
use crate::features::settings::SettingsState;
use crate::features::shortcuts::ShortcutsState;
use crate::features::workspace::WorkspaceState;
use crate::i18n;
use crate::icons;
use crate::jobs::TaskCoordinator;
use crate::persistence::{AppSettings, Database, normalize_ui_scale_percent, themes_dir};
use crate::theme;
use crate::ui;

pub(crate) struct GitDiffApp {
    pub(crate) db: Database,
    pub(crate) settings: AppSettings,
    pub(crate) workspace: WorkspaceState,
    pub(crate) error: Option<String>,
    pub(crate) changes: ChangesState,

    // Hybrid text search (diff + repo git grep)
    pub(crate) search: SearchState,

    // Staged & commit panel
    pub(crate) staging: StagingState,

    // Modals & notifications
    pub(crate) settings_ui: SettingsState,

    // History, rollback & stash modals
    pub(crate) history: HistoryState,

    // Branches, tags, remotes & sync state
    pub(crate) branches: BranchState,

    // Global Git shortcuts modal
    pub(crate) shortcuts: ShortcutsState,

    pub(crate) copied_path: String,
    pub(crate) copied_until: Option<Instant>,
    pub(crate) toast_message: Option<String>,
    pub(crate) toast_until: Option<Instant>,

    // Focus tracking & window geometry
    pub(crate) was_focused: bool,
    pub(crate) last_focus_refresh: Option<Instant>,
    pub(crate) pending_window_chrome_frames: u8,
    pub(crate) pending_startup_maximize: bool,
    pub(crate) startup_maximize_attempts: u8,
    pub(crate) splash_icon: Option<egui::TextureHandle>,
    pub(crate) splash_started_at: Instant,
    pub(crate) splash_fade_started_at: Option<Instant>,
    pub(crate) splash_done: bool,
    pub(crate) last_window_size: Option<[f32; 2]>,
    pub(crate) last_window_maximized: bool,
    pub(crate) window_title: String,

    // Interactive merge & conflict resolver state
    pub(crate) active_view: MainWorkspaceView,
    pub(crate) conflicts: ConflictState,

    // Background git loader & actions
    pub(crate) task_coord: TaskCoordinator,
    pub(crate) load_tx: Sender<RepoLoadResult>,
    pub(crate) load_rx: Receiver<RepoLoadResult>,
    pub(crate) next_load_request_id: u64,
    pub(crate) active_load_request_id: Option<u64>,
    pub(crate) is_loading_repo: bool,

    pub(crate) action_tx: Sender<(u64, GitActionResult)>,
    pub(crate) action_rx: Receiver<(u64, GitActionResult)>,
    pub(crate) is_running_git_action: bool,
    pub(crate) running_git_action_label: Option<String>,

    // Visual branch graph view
    pub(crate) graph: GraphState,
    pub(crate) github_account: Option<Result<String, ()>>,
    pub(crate) github_account_rx: Option<Receiver<Result<String, ()>>>,
    pub(crate) github_account_project_id: Option<i64>,
    pub(crate) github_account_started: bool,
    pub(crate) github_account_refresh_pending: bool,
}

impl GitDiffApp {
    pub(crate) fn new_with_db(
        cc: &eframe::CreationContext<'_>,
        db: Database,
        settings: AppSettings,
        startup_error: Option<String>,
    ) -> Self {
        icons::install_fonts(&cc.egui_ctx);
        ui::install(&cc.egui_ctx);

        i18n::set_current_lang(settings.language.resolve());
        let initial_custom =
            theme::load_startup_custom_theme(&themes_dir(), &settings.custom_theme_id);
        let available_custom_themes = initial_custom.clone().into_iter().collect();
        let effective_startup_theme = initial_custom
            .as_ref()
            .map(|c| c.base)
            .unwrap_or(settings.theme);
        theme::set_active_custom_theme(initial_custom);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        cc.egui_ctx
            .set_zoom_factor(normalize_ui_scale_percent(settings.ui_scale_percent) as f32 / 100.0);
        theme::apply_theme(&cc.egui_ctx, effective_startup_theme);
        theme::apply_window_chrome(cc, effective_startup_theme);
        let page_size = settings.diff_page_size;
        let search_file_preview = settings.search_file_preview;
        let saved_window_size = match (settings.window_width, settings.window_height) {
            (Some(w), Some(h)) => Some([w as f32, h as f32]),
            _ => None,
        };
        let saved_window_maximized = settings.window_maximized;
        let initial_search_options = SearchOptions {
            exclude_patterns: settings.search_exclude_patterns.clone(),
            exclude_enabled: settings.search_exclude_enabled,
            ..Default::default()
        };
        // Shortcuts are loaded lazily from SQLite when the Shortcuts modal opens.
        let splash_icon = load_splash_icon_texture(&cc.egui_ctx);

        let (load_tx, load_rx) = mpsc::channel();
        let (action_tx, action_rx) = mpsc::channel();

        let settings_ui = SettingsState::new(&settings, available_custom_themes);
        let settings_for_app = settings;
        let mut app = Self {
            db,
            settings: settings_for_app,
            workspace: WorkspaceState::new(),
            error: startup_error,
            changes: ChangesState::new(page_size),
            search: SearchState::new(initial_search_options, search_file_preview),
            staging: StagingState::new(),
            settings_ui,
            history: HistoryState::new(),
            branches: BranchState::new(),
            shortcuts: ShortcutsState::new(Vec::new()),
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
            window_title: APP_NAME.to_owned(),
            active_view: MainWorkspaceView::Changes,
            conflicts: ConflictState::new(),
            task_coord: TaskCoordinator::default(),
            load_tx,
            load_rx,
            next_load_request_id: 0,
            active_load_request_id: None,
            is_loading_repo: false,
            action_tx,
            action_rx,
            is_running_git_action: false,
            running_git_action_label: None,

            graph: GraphState::new(),
            github_account: None,
            github_account_rx: None,
            github_account_project_id: None,
            github_account_started: false,
            github_account_refresh_pending: false,
        };

        app.reload_projects();
        app.restore_last_session(Some(&cc.egui_ctx));
        app
    }

    pub(crate) fn show_toast(&mut self, message: impl Into<String>) {
        let msg = message.into();
        let extra_ms = (msg.chars().count() as u64).saturating_sub(40) * 35;
        let duration_ms = (2400 + extra_ms).clamp(2400, 5000);
        self.toast_message = Some(msg);
        self.toast_until = Some(Instant::now() + Duration::from_millis(duration_ms));
    }

    pub(crate) fn reload_all(&mut self, ctx: &egui::Context) {
        self.reload_projects();
        if self.workspace.selected_project_id.is_some() {
            self.refresh_current_project(true, Some(ctx));
        }
    }

    /// Reloads saved projects from SQLite and checks disk existence without invoking git.
    pub(crate) fn sync_action_busy_view(&mut self) {
        self.is_running_git_action = self
            .task_coord
            .is_project_busy(self.workspace.selected_project_id);
        self.running_git_action_label = self
            .task_coord
            .project_action_label(self.workspace.selected_project_id)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }

    pub(crate) fn begin_project_action(
        &mut self,
        project_id: i64,
        label: Option<String>,
    ) -> Option<u64> {
        let task_id = self
            .task_coord
            .begin_action(project_id, label.unwrap_or_default())?;
        self.sync_action_busy_view();
        Some(task_id)
    }
}
