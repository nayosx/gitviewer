use std::collections::HashMap;
use std::path::Path;

use eframe::egui;

use crate::app::GitDiffApp;
use crate::features::search::TextSearchResults;
use crate::features::workspace::{
    ProjectItem, ProjectModalMode, compute_duplicate_project_names, compute_unique_tags,
};
use crate::git;
use crate::i18n::t;
use crate::persistence::ProjectRecord;
use crate::platform;

impl GitDiffApp {
    pub(crate) fn selected_project(&self) -> Option<&ProjectItem> {
        let id = self.workspace.selected_project_id?;
        self.workspace.projects.iter().find(|p| p.record.id == id)
    }

    pub(crate) fn toggle_sidebar_collapsed(&mut self) {
        self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
        if let Err(e) = self.db.set_setting(
            "sidebar_collapsed",
            &self.settings.sidebar_collapsed.to_string(),
        ) {
            self.error = Some(e);
        }
    }

    pub(crate) fn reload_projects(&mut self) {
        let prev_git_state: HashMap<i64, (Option<String>, Option<usize>)> = self
            .workspace
            .projects
            .iter()
            .map(|p| (p.record.id, (p.branch.clone(), p.changed_count)))
            .collect();

        let records = self.db.list_projects();
        self.workspace.projects = records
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

        if let Some(tag) = &self.workspace.selected_tag_filter {
            let still_exists = self.workspace.projects.iter().any(|p| p.record.tag == *tag);
            if !still_exists {
                self.workspace.selected_tag_filter = None;
            }
        }

        self.workspace.cached_duplicate_names =
            compute_duplicate_project_names(&self.workspace.projects);
        self.workspace.cached_unique_tags = compute_unique_tags(&self.workspace.projects);
    }

    pub(crate) fn restore_last_session(&mut self, ctx: Option<&egui::Context>) {
        if !self.settings.remember_session {
            return;
        }
        let Some(last_id) = self.settings.last_opened_project_id else {
            return;
        };

        if let Some(item) = self
            .workspace
            .projects
            .iter()
            .find(|p| p.record.id == last_id)
        {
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

    pub(crate) fn clear_active_project(&mut self) {
        self.task_coord.cancel_all_reads();
        self.workspace.selected_project_id = None;
        self.active_load_request_id = None;
        self.is_loading_repo = false;
        self.search.in_flight_preview_key = None;
        self.conflicts.in_flight_loads.clear();
        self.sync_action_busy_view();
        self.staging.commit_message.clear();
        self.staging.commit_amend = false;
        self.changes.local_branches.clear();
        self.changes.working_files.clear();
        self.changes.working_file_diffs.clear();
        self.staging.selected_files.clear();
        self.staging.selection_pending = false;
        self.changes.collapsed_files.clear();
        self.changes.expanded_large_files.clear();
        self.changes.pending_scroll_to_file = None;
        self.clear_history_state();
        self.clear_branches_state();
        self.clear_merge_ui_state();
    }

    pub(crate) fn start_add_project_flow(&mut self, ctx: &egui::Context) {
        let Some(folder) = platform::select_folder_dialog() else {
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
                    .workspace
                    .projects
                    .iter()
                    .any(|p| p.record.name.eq_ignore_ascii_case(&name));

                if has_name_collision {
                    let suggested = Path::new(&norm_path)
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|parent| format!("{} - {name}", parent.to_string_lossy()))
                        .unwrap_or_default();
                    self.workspace.draft_alias = suggested;
                } else {
                    self.workspace.draft_alias.clear();
                }

                self.workspace.draft_tag.clear();
                self.workspace.draft_color.clear();
                self.workspace.project_modal = Some(ProjectModalMode::Add {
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

    pub(crate) fn open_edit_project_modal(&mut self, record: &ProjectRecord) {
        self.workspace.draft_alias = record.alias.clone();
        self.workspace.draft_tag = record.tag.clone();
        self.workspace.draft_color = record.color.clone();
        self.workspace.project_modal = Some(ProjectModalMode::Edit(record.clone()));
    }

    pub(crate) fn relocate_project(&mut self, project_id: i64, ctx: &egui::Context) {
        let Some(folder) = platform::select_folder_dialog() else {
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
                if self.workspace.selected_project_id == Some(project_id) {
                    self.select_project(project_id, Some(ctx));
                }
                self.show_toast(t("Proyecto reubicado", "Project relocated"));
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }

    pub(crate) fn select_project(&mut self, project_id: i64, ctx: Option<&egui::Context>) {
        let Some(path) = self
            .workspace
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

        if self.workspace.selected_project_id == Some(project_id) {
            if self.is_loading_repo {
                if let Some(c) = ctx {
                    c.request_repaint();
                }
                return;
            }
            self.refresh_current_project(true, ctx);
            return;
        }

        self.error = None;
        self.changes.collapsed_files.clear();
        self.changes.expanded_large_files.clear();
        self.changes.visible_working_count = self.settings.diff_page_size;
        self.staging.commit_message.clear();
        self.staging.commit_amend = false;
        self.changes.local_branches.clear();
        self.changes.working_files.clear();
        self.changes.working_file_diffs.clear();
        self.changes.pending_scroll_to_file = None;
        self.changes.diff_generation = self.changes.diff_generation.wrapping_add(1);
        self.search.results = TextSearchResults::default();
        self.search.diff_per_file_counts.clear();
        self.search.cached_diff_counts_key = None;
        self.search.collapsed_groups.clear();
        self.search.active_match_idx = None;
        self.search.active_request_id = None;
        self.search.pending_at = None;
        self.search.is_searching = false;
        self.task_coord.cancel_all_reads();
        self.search.in_flight_preview_key = None;
        self.conflicts.in_flight_loads.clear();
        self.clear_history_state();
        self.clear_branches_state();
        self.clear_merge_ui_state();

        if let Err(e) = self.db.mark_project_opened(project_id) {
            self.error = Some(e);
        } else {
            self.settings.last_opened_project_id = Some(project_id);
        }

        let opened_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64);
        if let Some(item) = self
            .workspace
            .projects
            .iter_mut()
            .find(|p| p.record.id == project_id)
        {
            item.exists_on_disk = true;
            if let Some(ts) = opened_at {
                item.record.last_opened_at = Some(ts);
            }
        }

        self.workspace.selected_project_id = Some(project_id);
        self.sync_action_busy_view();
        self.staging.selected_files.clear();
        self.staging.selection_pending = false;
        self.spawn_repo_load(ctx, project_id, path, self.settings.ignore_whitespace);
        if let Some(c) = ctx {
            c.request_repaint();
        }
    }
}
