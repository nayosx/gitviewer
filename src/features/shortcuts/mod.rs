pub(crate) mod actions;
pub(crate) mod modal;

use crate::persistence::GitShortcutRecord;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutSortField {
    Title,
    Command,
}

#[derive(Clone, Debug)]
pub(crate) struct ShortcutFormModalState {
    pub(crate) editing_id: Option<i64>,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) command: String,
    pub(crate) error: Option<String>,
}

pub(crate) struct ShortcutsState {
    pub(crate) items: Vec<GitShortcutRecord>,
    pub(crate) show_modal: bool,
    pub(crate) search: String,
    pub(crate) sort_field: ShortcutSortField,
    pub(crate) sort_asc: bool,
    pub(crate) error: Option<String>,
    pub(crate) form_modal: Option<ShortcutFormModalState>,
    pub(crate) confirm_delete: Option<GitShortcutRecord>,
    pub(crate) confirm_clear: bool,
}

impl ShortcutsState {
    pub(crate) fn new(items: Vec<GitShortcutRecord>) -> Self {
        Self {
            items,
            show_modal: false,
            search: String::new(),
            sort_field: ShortcutSortField::Title,
            sort_asc: true,
            error: None,
            form_modal: None,
            confirm_delete: None,
            confirm_clear: false,
        }
    }
}

pub(crate) fn filter_and_sort_shortcuts<'a>(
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

#[cfg(test)]
mod tests {
    use super::{ShortcutSortField, filter_and_sort_shortcuts};
    use crate::persistence::GitShortcutRecord;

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
