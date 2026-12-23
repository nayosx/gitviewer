pub(crate) mod actions;
pub(crate) mod view;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use eframe::egui::Color32;

use crate::persistence::ProjectRecord;

pub(crate) const PRESET_COLORS: [&str; 6] = [
    "#1f6feb", "#2ea043", "#d29922", "#db61a2", "#a371f7", "#f85149",
];

#[derive(Clone, Debug)]
pub(crate) struct ProjectItem {
    pub(crate) record: ProjectRecord,
    pub(crate) exists_on_disk: bool,
    pub(crate) branch: Option<String>,
    pub(crate) changed_count: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) enum ProjectModalMode {
    Add {
        path: String,
        name: String,
        duplicate_name_warning: bool,
    },
    Edit(ProjectRecord),
}

pub(crate) struct WorkspaceState {
    pub(crate) projects: Vec<ProjectItem>,
    pub(crate) cached_duplicate_names: HashSet<String>,
    pub(crate) cached_unique_tags: Vec<String>,
    pub(crate) selected_project_id: Option<i64>,
    pub(crate) repo_search: String,
    pub(crate) selected_tag_filter: Option<String>,
    pub(crate) project_modal: Option<ProjectModalMode>,
    pub(crate) draft_alias: String,
    pub(crate) draft_tag: String,
    pub(crate) draft_color: String,
    pub(crate) confirm_delete_project: Option<ProjectRecord>,
}

impl WorkspaceState {
    pub(crate) fn new() -> Self {
        Self {
            projects: Vec::new(),
            cached_duplicate_names: HashSet::new(),
            cached_unique_tags: Vec::new(),
            selected_project_id: None,
            repo_search: String::new(),
            selected_tag_filter: None,
            project_modal: None,
            draft_alias: String::new(),
            draft_tag: String::new(),
            draft_color: String::new(),
            confirm_delete_project: None,
        }
    }
}

pub(crate) fn compute_duplicate_project_names(projects: &[ProjectItem]) -> HashSet<String> {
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

pub(crate) fn compute_unique_tags(projects: &[ProjectItem]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for p in projects {
        let t = p.record.tag.trim();
        if !t.is_empty() {
            set.insert(t.to_string());
        }
    }
    set.into_iter().collect()
}

pub(crate) fn project_display_title(record: &ProjectRecord, dups: &HashSet<String>) -> String {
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

pub(crate) fn project_subtitle(record: &ProjectRecord, dups: &HashSet<String>) -> Option<String> {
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

pub(crate) fn parse_hex_color(hex: &str) -> Option<Color32> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

#[cfg(test)]
mod tests {
    use eframe::egui::Color32;

    use crate::features::workspace::{
        ProjectItem, compute_duplicate_project_names, compute_unique_tags, parse_hex_color,
        project_display_title, project_subtitle,
    };
    use crate::persistence::ProjectRecord;

    fn sample_project(id: i64, name: &str, path: &str, alias: &str, tag: &str) -> ProjectItem {
        ProjectItem {
            record: ProjectRecord {
                id,
                path: path.to_string(),
                name: name.to_string(),
                alias: alias.to_string(),
                tag: tag.to_string(),
                color: String::new(),
                is_favorite: false,
                added_at: 0,
                last_opened_at: None,
            },
            exists_on_disk: true,
            branch: None,
            changed_count: None,
        }
    }

    #[test]
    fn parse_hex_color_valid_and_invalid() {
        assert_eq!(
            parse_hex_color("#1f6feb"),
            Some(Color32::from_rgb(0x1f, 0x6f, 0xeb))
        );
        assert_eq!(
            parse_hex_color("#FFFFFF"),
            Some(Color32::from_rgb(255, 255, 255))
        );
        assert_eq!(parse_hex_color("1f6feb"), None);
        assert_eq!(parse_hex_color("#123"), None);
        assert_eq!(parse_hex_color("#zzzzzz"), None);
    }

    #[test]
    fn duplicate_names_and_titles_and_tags() {
        let projects = vec![
            sample_project(1, "api", "/work/team-a/api", "", "backend"),
            sample_project(2, "API", "/work/team-b/api", "Billing API", "Backend"),
            sample_project(3, "web", "/work/web", "", "  "),
        ];

        let dups = compute_duplicate_project_names(&projects);
        assert!(dups.contains("api"));
        assert!(!dups.contains("web"));

        let tags = compute_unique_tags(&projects);
        assert_eq!(tags, vec!["Backend".to_string(), "backend".to_string()]);

        assert_eq!(
            project_display_title(&projects[0].record, &dups),
            "team-a / api"
        );
        assert_eq!(
            project_display_title(&projects[1].record, &dups),
            "Billing API"
        );
        assert_eq!(project_display_title(&projects[2].record, &dups), "web");

        assert_eq!(project_subtitle(&projects[0].record, &dups), None);
        assert_eq!(
            project_subtitle(&projects[1].record, &dups),
            Some("team-b/API".to_string())
        );
    }
}
