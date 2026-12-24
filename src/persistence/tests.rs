use crate::persistence::Database;
use crate::persistence::settings::{
    AppLanguage, DiffViewMode, EditorPreset, TerminalPreset, ThemeMode, ToastPosition,
    ToolbarDensity, normalize_ui_scale_percent, step_ui_scale_percent,
};
use crate::persistence::shortcuts::{
    GitShortcutImportItem, ShortcutImportSummary, export_git_shortcuts_json,
    parse_git_shortcuts_json,
};

#[test]
fn default_settings_values() {
    let db = Database::open_in_memory().expect("open_in_memory");
    let s = db.load_settings();
    assert!(s.remember_session);
    assert_eq!(s.editor_preset, EditorPreset::None);
    assert!(s.resolved_editor().is_none());
    assert_eq!(s.terminal_preset, TerminalPreset::Auto);
    assert!(s.has_terminal_button());
    assert_eq!(s.diff_page_size, 10);
    assert_eq!(s.log_page_size, 10);
    assert_eq!(s.theme, ThemeMode::Dark);
    assert_eq!(s.custom_theme_id, "");
    assert_eq!(s.ui_scale_percent, 100);
    assert_eq!(s.quick_merge_key, "M");
    assert_eq!(s.diff_view_mode, DiffViewMode::SideBySide);
    assert_eq!(s.toolbar_density, ToolbarDensity::Auto);
    assert_eq!(s.toast_position, ToastPosition::BottomRight);
    assert_eq!(s.toast_color, "");
    assert!(!s.sidebar_collapsed);
    assert!(!s.staged_files_collapsed);
    assert_eq!(s.window_width, None);
    assert_eq!(s.window_height, None);
    assert!(s.window_maximized);
    assert!(s.word_wrap);
    assert!(s.auto_refresh);
    assert!(!s.show_staged_feature);
    assert!(s.enable_remote_branch_actions);
    assert!(!s.show_github_cli_account);
    assert_eq!(s.last_opened_project_id, None);
    assert_eq!(s.language, AppLanguage::Auto);
    assert_eq!(s.search_exclude_patterns, "");
    assert!(s.search_exclude_enabled);
    assert!(s.search_file_preview);
}

#[test]
fn quick_merge_shortcut_persists_and_rejects_unknown_keys() {
    let db = Database::open_in_memory().expect("open_in_memory");
    let mut settings = db.load_settings();
    settings.quick_merge_key = "J".to_string();
    db.save_settings(&settings).expect("save settings");
    assert_eq!(db.load_settings().quick_merge_key, "J");
    db.set_setting("quick_merge_key", "unexpected").unwrap();
    assert_eq!(db.load_settings().quick_merge_key, "M");
}

#[test]
fn ui_scale_normalization_and_stepping() {
    assert_eq!(normalize_ui_scale_percent(80), 85);
    assert_eq!(normalize_ui_scale_percent(88), 90);
    assert_eq!(normalize_ui_scale_percent(100), 100);
    assert_eq!(normalize_ui_scale_percent(120), 125);
    assert_eq!(normalize_ui_scale_percent(250), 200);

    assert_eq!(step_ui_scale_percent(100, -1), 90);
    assert_eq!(step_ui_scale_percent(90, -1), 85);
    assert_eq!(step_ui_scale_percent(85, -1), 85);
    assert_eq!(step_ui_scale_percent(100, 1), 110);
    assert_eq!(step_ui_scale_percent(150, 1), 200);
    assert_eq!(step_ui_scale_percent(200, 1), 200);
}

#[test]
fn diff_view_mode_and_window_geometry_persistence() {
    assert_eq!(DiffViewMode::from_str("auto"), DiffViewMode::Auto);
    assert_eq!(DiffViewMode::from_str("unified"), DiffViewMode::Unified);
    assert_eq!(DiffViewMode::from_str("other"), DiffViewMode::SideBySide);
    assert!(DiffViewMode::Auto.resolve_unified(860.0));
    assert!(!DiffViewMode::Auto.resolve_unified(1024.0));
    assert!(DiffViewMode::Unified.resolve_unified(1400.0));
    assert!(!DiffViewMode::SideBySide.resolve_unified(700.0));

    assert_eq!(ToolbarDensity::from_str("full"), ToolbarDensity::Full);
    assert_eq!(ToolbarDensity::from_str("compact"), ToolbarDensity::Compact);
    assert_eq!(ToolbarDensity::from_str("other"), ToolbarDensity::Auto);
    assert!(ToolbarDensity::Auto.resolve_compact_topbar(900.0));
    assert!(!ToolbarDensity::Auto.resolve_compact_topbar(1200.0));
    assert!(ToolbarDensity::Auto.resolve_compact_toolbar(800.0));
    assert!(!ToolbarDensity::Auto.resolve_compact_toolbar(960.0));
    assert!(ToolbarDensity::Auto.resolve_compact_cards(760.0));
    assert!(!ToolbarDensity::Auto.resolve_compact_cards(900.0));
    assert!(ToolbarDensity::Compact.resolve_compact_topbar(1600.0));
    assert!(!ToolbarDensity::Full.resolve_compact_cards(600.0));

    for pos in ToastPosition::ALL {
        assert_eq!(ToastPosition::from_str(pos.as_str()), pos);
    }
    assert_eq!(
        ToastPosition::from_str("unknown"),
        ToastPosition::BottomRight
    );

    let db = Database::open_in_memory().expect("open_in_memory");
    db.save_window_geometry(Some([1280.4, 720.6]), true)
        .expect("save geometry");
    let loaded = db.load_settings();
    assert_eq!(loaded.window_width, Some(1280));
    assert_eq!(loaded.window_height, Some(721));
    assert!(loaded.window_maximized);
}

#[test]
fn settings_roundtrip_editor_and_session() {
    let db = Database::open_in_memory().expect("open_in_memory");
    let mut s = db.load_settings();
    s.remember_session = false;
    s.diff_page_size = 25;
    s.log_page_size = 30;
    s.ignore_whitespace = true;
    s.word_wrap = false;
    s.auto_refresh = false;
    s.show_staged_feature = true;
    s.enable_remote_branch_actions = false;
    s.show_github_cli_account = true;
    s.language = AppLanguage::En;
    s.theme = ThemeMode::Light;
    s.custom_theme_id = "builtin:tokyo-night".to_string();
    s.ui_scale_percent = 125;
    s.diff_view_mode = DiffViewMode::Auto;
    s.merge_comparison_inline = true;
    s.toolbar_density = ToolbarDensity::Compact;
    s.toast_position = ToastPosition::TopRight;
    s.toast_color = "#1f6feb".to_string();
    s.sidebar_collapsed = true;
    s.staged_files_collapsed = true;
    s.window_width = Some(1440);
    s.window_height = Some(900);
    s.window_maximized = true;
    s.editor_preset = EditorPreset::Custom;
    s.editor_custom_name = "Zed Custom".to_string();
    s.editor_custom_command = "C:\\Tools\\zed.exe".to_string();
    s.editor_custom_args = "--reuse {path}".to_string();
    s.terminal_preset = TerminalPreset::Custom;
    s.terminal_custom_command = "wezterm".to_string();
    s.terminal_custom_args = "start --cwd \"{path}\"".to_string();
    s.search_exclude_patterns = "spec, mock, *.json".to_string();
    s.search_exclude_enabled = false;
    s.search_file_preview = false;
    db.save_settings(&s).expect("save_settings");

    let loaded = db.load_settings();
    assert_eq!(loaded, s);

    db.save_search_exclude("  dist/, *.lock  ", true)
        .expect("save_search_exclude");
    let after_quick = db.load_settings();
    assert_eq!(after_quick.search_exclude_patterns, "dist/, *.lock");
    assert!(after_quick.search_exclude_enabled);
    assert!(loaded.has_terminal_button());
    for preset in TerminalPreset::ALL {
        assert_eq!(TerminalPreset::from_str(preset.as_str()), preset);
    }
    for lang in AppLanguage::ALL {
        assert_eq!(AppLanguage::from_str(lang.as_str()), lang);
    }
    assert_eq!(
        loaded.resolved_editor(),
        Some((
            "Zed Custom".to_string(),
            "C:\\Tools\\zed.exe".to_string(),
            "--reuse {path}".to_string()
        ))
    );
}

#[test]
fn project_crud_duplicates_favorites_and_delete() {
    let db = Database::open_in_memory().expect("open_in_memory");

    let p1 = db
        .add_project(r"C:\Repos\app\", "app", "Cliente A", "Trabajo", "#1f6feb")
        .expect("add p1");
    assert_eq!(p1.path, r"C:\Repos\app");
    assert_eq!(p1.alias, "Cliente A");

    // Duplicate rejection (trailing slash / casing on Windows)
    let dup_err = db.add_project(r"C:\Repos\app", "app", "", "", "");
    assert!(dup_err.is_err());

    #[cfg(windows)]
    {
        let case_dup = db.add_project(r"c:\repos\APP\", "app", "", "", "");
        assert!(case_dup.is_err());
    }

    let p2 = db
        .add_project(r"C:\Repos\other\app", "app", "", "Personal", "")
        .expect("add p2");

    // Toggle favorite
    assert!(db.toggle_favorite(p2.id).expect("toggle fav"));
    let list = db.list_projects();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, p2.id); // favorite comes first

    // Update metadata
    db.update_project_metadata(p2.id, "App Personal", "Home", "#2ea043")
        .expect("update meta");
    let updated = db
        .find_project_by_path(r"C:\Repos\other\app")
        .expect("find p2");
    assert_eq!(updated.alias, "App Personal");
    assert_eq!(updated.tag, "Home");

    // Relocate path
    db.update_project_path(p2.id, r"C:\Repos\moved\app2\", "app2")
        .expect("relocate");
    let moved = db
        .find_project_by_path(r"C:\Repos\moved\app2")
        .expect("find moved");
    assert_eq!(moved.name, "app2");

    // Mark opened & delete cleans last_opened_project_id
    db.mark_project_opened(p1.id).expect("mark opened");
    assert_eq!(db.load_settings().last_opened_project_id, Some(p1.id));

    db.delete_project(p1.id).expect("delete p1");
    assert_eq!(db.load_settings().last_opened_project_id, None);
    assert_eq!(db.list_projects().len(), 1);
}

#[test]
fn git_shortcuts_crud_and_validation() {
    let db = Database::open_in_memory().expect("open_in_memory");

    assert!(db.add_git_shortcut("   ", "desc", "git status").is_err());
    assert!(db.add_git_shortcut("Estado", "desc", "   ").is_err());

    let s1 = db
        .add_git_shortcut(
            "  Estado corto  ",
            "  Ver estado compacto\r\ny ramas  ",
            "  git status -sb  ",
        )
        .expect("add s1");
    assert_eq!(s1.title, "Estado corto");
    assert_eq!(s1.description, "Ver estado compacto\ny ramas");
    assert_eq!(s1.command, "git status -sb");

    let s2 = db
        .add_git_shortcut("Árbol de commits", "", "git log --oneline --graph -15")
        .expect("add s2");

    let list = db.list_git_shortcuts();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, s1.id);
    assert_eq!(list[1].id, s2.id);

    assert!(
        db.update_git_shortcut(s1.id, "", "desc", "git status")
            .is_err()
    );
    assert!(db.update_git_shortcut(s1.id, "Título", "desc", "").is_err());
    assert!(
        db.update_git_shortcut(99999, "Inexistente", "", "git status")
            .is_err()
    );

    db.update_git_shortcut(
        s1.id,
        "Estado detallado",
        "Muestra estado y rama",
        "git status -sb --ahead-behind",
    )
    .expect("update s1");

    let updated = db
        .list_git_shortcuts()
        .into_iter()
        .find(|s| s.id == s1.id)
        .expect("updated shortcut");
    assert_eq!(updated.title, "Estado detallado");
    assert_eq!(updated.description, "Muestra estado y rama");
    assert_eq!(updated.command, "git status -sb --ahead-behind");

    db.delete_git_shortcut(s1.id).expect("delete s1");
    let after_del = db.list_git_shortcuts();
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].id, s2.id);

    assert_eq!(db.clear_all_git_shortcuts().expect("clear all"), 1);
    assert!(db.list_git_shortcuts().is_empty());
    assert_eq!(db.clear_all_git_shortcuts().expect("clear empty"), 0);
}

#[test]
fn git_shortcuts_export_parse_and_import_dedup() {
    let db = Database::open_in_memory().expect("open_in_memory");
    let s1 = db
        .add_git_shortcut(
            "Estado \"corto\"",
            "Línea 1\nLínea 2 \\ ruta",
            "git status -sb",
        )
        .expect("add s1");
    let s2 = db
        .add_git_shortcut(
            "Árbol 🚀",
            "Con emoji y acentos",
            "git log --oneline --graph -10",
        )
        .expect("add s2");

    let json = export_git_shortcuts_json(&[s1.clone(), s2.clone()]);
    let parsed = parse_git_shortcuts_json(&json).expect("roundtrip parse");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].title, "Estado \"corto\"");
    assert_eq!(parsed[0].description, "Línea 1\nLínea 2 \\ ruta");
    assert_eq!(parsed[0].command, "git status -sb");
    assert_eq!(parsed[1].title, "Árbol 🚀");

    // Parse root array with BOM, unknown keys, null description, and surrogate pair emoji
    let raw_alt = "\u{feff}[
            {\"title\": \"Nuevo\", \"description\": null, \"command\": \"git fetch --prune\", \"extra\": {\"nested\": [1, true, false]}},
            {\"title\": \"Con emoji\", \"description\": \"Test \\uD83D\\uDE80\", \"command\": \"git diff --stat\"}
        ]";
    let alt_items = parse_git_shortcuts_json(raw_alt).expect("alt parse");
    assert_eq!(alt_items.len(), 2);
    assert_eq!(alt_items[0].description, "");
    assert_eq!(alt_items[1].description, "Test 🚀");

    // Reject malformed or empty JSON
    assert!(parse_git_shortcuts_json("{\"version\": 1, \"shortcuts\": []}").is_err());
    assert!(parse_git_shortcuts_json("{invalido").is_err());
    assert!(parse_git_shortcuts_json("[] extra").is_err());

    // Import into a DB that already has s1: deduplicates existing + in-file duplicates and skips invalid
    let db2 = Database::open_in_memory().expect("open db2");
    db2.add_git_shortcut("estado \"corto\"", "otro", "git status -sb")
        .expect("existing");

    let batch = vec![
        GitShortcutImportItem {
            title: "Estado \"corto\"".to_string(),
            description: "Duplicado por case".to_string(),
            command: "git status -sb".to_string(),
        },
        GitShortcutImportItem {
            title: "Ramas".to_string(),
            description: "Listar".to_string(),
            command: "git branch -vv".to_string(),
        },
        GitShortcutImportItem {
            title: "  ramas ".to_string(),
            description: "Duplicado en mismo archivo".to_string(),
            command: "git branch -vv".to_string(),
        },
        GitShortcutImportItem {
            title: "   ".to_string(),
            description: "Inválido".to_string(),
            command: "git status".to_string(),
        },
    ];

    let summary = db2.import_git_shortcuts(&batch).expect("import");
    assert_eq!(
        summary,
        ShortcutImportSummary {
            imported: 1,
            skipped_duplicates: 2,
            skipped_invalid: 1,
        }
    );
    assert_eq!(db2.list_git_shortcuts().len(), 2);
}
