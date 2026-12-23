mod migration;
pub(crate) mod paths;
pub(crate) mod projects;
pub(crate) mod settings;
pub(crate) mod shortcuts;
#[cfg(test)]
mod tests;

use std::fs;

use rusqlite::Connection;

use crate::persistence::paths::{db_file_path, legacy_config_file_path};

pub(crate) use paths::{normalize_path, themes_dir};
pub(crate) use projects::ProjectRecord;
pub(crate) use settings::{
    AppLanguage, AppSettings, DiffViewMode, EditorPreset, TerminalPreset, ThemeMode, ToastPosition,
    ToolbarDensity, UI_SCALE_PRESETS, normalize_ui_scale_percent, step_ui_scale_percent,
};
pub(crate) use shortcuts::{
    GitShortcutRecord, export_git_shortcuts_json, parse_git_shortcuts_json,
};

pub(crate) struct Database {
    pub(super) conn: Connection,
}

impl Database {
    pub(crate) fn open() -> Result<Self, String> {
        let path = db_file_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("No se pudo crear la carpeta de datos: {e}"))?;
        }
        let conn = Connection::open(&path)
            .map_err(|e| format!("No se pudo abrir la base de datos SQLite: {e}"))?;
        let _ = conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;",
        );
        let db = Self { conn };
        db.init_schema()?;
        db.migrate_legacy_config(&legacy_config_file_path())?;
        Ok(db)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("No se pudo crear SQLite en memoria: {e}"))?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS projects (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT UNIQUE NOT NULL,
                    name TEXT NOT NULL,
                    alias TEXT NOT NULL DEFAULT '',
                    tag TEXT NOT NULL DEFAULT '',
                    color TEXT NOT NULL DEFAULT '',
                    is_favorite INTEGER NOT NULL DEFAULT 0,
                    added_at INTEGER NOT NULL,
                    last_opened_at INTEGER
                );
                CREATE TABLE IF NOT EXISTS git_shortcuts (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    command TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                ",
            )
            .map_err(|e| format!("Error inicializando esquema SQLite: {e}"))
    }
}
