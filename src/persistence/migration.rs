use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::persistence::Database;
use crate::persistence::paths::{normalize_path, paths_equal};

impl Database {
    pub(super) fn migrate_legacy_config(&self, config_path: &Path) -> Result<(), String> {
        if self.get_setting("migrated_from_txt").as_deref() == Some("true") {
            return Ok(());
        }
        let project_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
            .unwrap_or(0);

        if project_count > 0 || !config_path.is_file() {
            self.set_setting("migrated_from_txt", "true")?;
            return Ok(());
        }

        let Ok(content) = fs::read_to_string(config_path) else {
            self.set_setting("migrated_from_txt", "true")?;
            return Ok(());
        };

        let mut settings = self.load_settings();
        let mut recent_repos: Vec<String> = Vec::new();
        let mut favorite_repos: HashSet<String> = HashSet::new();
        let mut metadata: HashMap<String, (String, String, String)> = HashMap::new();

        for line in content.lines() {
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let val = val.trim();
            match key.trim() {
                "diff_page_size" => {
                    if let Ok(v) = val.parse::<usize>() {
                        settings.diff_page_size = v.clamp(1, 200);
                    }
                }
                "ignore_whitespace" => settings.ignore_whitespace = val == "true",
                "word_wrap" => settings.word_wrap = val != "false",
                "auto_refresh" => settings.auto_refresh = val != "false",
                "recent_repo" => {
                    if !val.is_empty() && !recent_repos.contains(&val.to_string()) {
                        recent_repos.push(val.to_string());
                    }
                }
                "favorite_repo" => {
                    if !val.is_empty() {
                        favorite_repos.insert(normalize_path(val));
                    }
                }
                "repo_meta" => {
                    let parts = split_escaped_pipes(val);
                    if parts.len() == 4 && !parts[0].is_empty() {
                        metadata.insert(
                            normalize_path(&parts[0]),
                            (parts[1].clone(), parts[2].clone(), parts[3].clone()),
                        );
                    }
                }
                _ => {}
            }
        }

        let _ = self.save_settings(&settings);

        let mut candidate_paths: Vec<String> = Vec::new();
        for p in recent_repos {
            let norm = normalize_path(&p);
            if !norm.is_empty() && !candidate_paths.iter().any(|x| paths_equal(x, &norm)) {
                candidate_paths.push(norm);
            }
        }
        for fav in &favorite_repos {
            if !fav.is_empty() && !candidate_paths.iter().any(|x| paths_equal(x, fav)) {
                candidate_paths.push(fav.clone());
            }
        }
        for path in metadata.keys() {
            if !path.is_empty() && !candidate_paths.iter().any(|x| paths_equal(x, path)) {
                candidate_paths.push(path.clone());
            }
        }

        for path in candidate_paths {
            if !Path::new(&path).join(".git").exists() {
                continue;
            }
            let name = Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let (alias, tag, color) = metadata
                .iter()
                .find(|(k, _)| paths_equal(k, &path))
                .map(|(_, v)| v.clone())
                .unwrap_or_default();

            if let Ok(rec) = self.add_project(&path, &name, &alias, &tag, &color) {
                if favorite_repos.iter().any(|f| paths_equal(f, &path)) {
                    let _ = self.toggle_favorite(rec.id);
                }
            }
        }

        self.set_setting("migrated_from_txt", "true")?;
        Ok(())
    }
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('p') => out.push('|'),
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn split_escaped_pipes(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push('\\');
                cur.push(next);
            }
        } else if c == '|' {
            parts.push(unescape_field(&cur));
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    parts.push(unescape_field(&cur));
    parts
}
