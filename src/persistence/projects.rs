use rusqlite::params;

use crate::i18n::t;
use crate::persistence::Database;
use crate::persistence::paths::{current_unix_secs, normalize_path, paths_equal};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub alias: String,
    pub tag: String,
    pub color: String,
    pub is_favorite: bool,
    pub added_at: i64,
    pub last_opened_at: Option<i64>,
}

impl Database {
    pub fn list_projects(&self) -> Vec<ProjectRecord> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, path, name, alias, tag, color, is_favorite, added_at, last_opened_at
             FROM projects
             ORDER BY is_favorite DESC,
                      COALESCE(last_opened_at, added_at) DESC,
                      LOWER(COALESCE(NULLIF(alias, ''), name)) ASC",
        ) else {
            return Vec::new();
        };

        let Ok(rows) = stmt.query_map([], map_project_row) else {
            return Vec::new();
        };

        rows.flatten().collect()
    }

    pub fn find_project_by_path(&self, path: &str) -> Option<ProjectRecord> {
        self.list_projects()
            .into_iter()
            .find(|p| paths_equal(&p.path, path))
    }

    pub fn add_project(
        &self,
        path: &str,
        name: &str,
        alias: &str,
        tag: &str,
        color: &str,
    ) -> Result<ProjectRecord, String> {
        let norm_path = normalize_path(path);
        if norm_path.is_empty() {
            return Err(t(
                "La ruta del proyecto está vacía.",
                "The project path is empty.",
            )
            .to_string());
        }
        if self.find_project_by_path(&norm_path).is_some() {
            return Err(t(
                "Este proyecto ya se encuentra agregado.",
                "This project has already been added.",
            )
            .to_string());
        }

        let clean_name = name.trim();
        let clean_alias = alias.trim();
        let clean_tag = tag.trim();
        let clean_color = color.trim();
        let now = current_unix_secs();

        self.conn
            .execute(
                "INSERT INTO projects (path, name, alias, tag, color, is_favorite, added_at, last_opened_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, NULL)",
                params![norm_path, clean_name, clean_alias, clean_tag, clean_color, now],
            )
            .map_err(|e| format!("No se pudo agregar el proyecto: {e}"))?;

        let id = self.conn.last_insert_rowid();
        Ok(ProjectRecord {
            id,
            path: norm_path,
            name: clean_name.to_string(),
            alias: clean_alias.to_string(),
            tag: clean_tag.to_string(),
            color: clean_color.to_string(),
            is_favorite: false,
            added_at: now,
            last_opened_at: None,
        })
    }

    pub fn update_project_metadata(
        &self,
        id: i64,
        alias: &str,
        tag: &str,
        color: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE projects SET alias = ?1, tag = ?2, color = ?3 WHERE id = ?4",
                params![alias.trim(), tag.trim(), color.trim(), id],
            )
            .map_err(|e| format!("No se pudo actualizar el proyecto: {e}"))?;
        Ok(())
    }

    pub fn update_project_path(
        &self,
        id: i64,
        new_path: &str,
        new_name: &str,
    ) -> Result<(), String> {
        let norm_path = normalize_path(new_path);
        if norm_path.is_empty() {
            return Err(t(
                "La ruta del proyecto está vacía.",
                "The project path is empty.",
            )
            .to_string());
        }
        if let Some(existing) = self.find_project_by_path(&norm_path) {
            if existing.id != id {
                return Err(t(
                    "Ya existe otro proyecto registrado en esa ubicación.",
                    "Another project is already registered at that location.",
                )
                .to_string());
            }
        }
        self.conn
            .execute(
                "UPDATE projects SET path = ?1, name = ?2 WHERE id = ?3",
                params![norm_path, new_name.trim(), id],
            )
            .map_err(|e| format!("No se pudo reubicar el proyecto: {e}"))?;
        Ok(())
    }

    pub fn toggle_favorite(&self, id: i64) -> Result<bool, String> {
        let current: i64 = self
            .conn
            .query_row(
                "SELECT is_favorite FROM projects WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(|e| format!("No se encontró el proyecto: {e}"))?;
        let next = if current == 0 { 1 } else { 0 };
        self.conn
            .execute(
                "UPDATE projects SET is_favorite = ?1 WHERE id = ?2",
                params![next, id],
            )
            .map_err(|e| format!("No se pudo cambiar favorito: {e}"))?;
        Ok(next != 0)
    }

    pub fn mark_project_opened(&self, id: i64) -> Result<(), String> {
        let now = current_unix_secs();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("No se pudo iniciar transacción SQLite: {e}"))?;
        tx.execute(
            "UPDATE projects SET last_opened_at = ?1 WHERE id = ?2",
            params![now, id],
        )
        .map_err(|e| format!("No se pudo registrar apertura del proyecto: {e}"))?;
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('last_opened_project_id', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![id.to_string()],
        )
        .map_err(|e| format!("No se pudo guardar 'last_opened_project_id': {e}"))?;
        tx.commit()
            .map_err(|e| format!("No se pudo confirmar apertura del proyecto: {e}"))
    }

    pub fn delete_project(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map_err(|e| format!("No se pudo quitar el proyecto: {e}"))?;

        if let Some(last_id) = self.get_setting("last_opened_project_id") {
            if last_id.trim().parse::<i64>().ok() == Some(id) {
                self.set_setting("last_opened_project_id", "")?;
            }
        }
        Ok(())
    }
}

fn map_project_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    Ok(ProjectRecord {
        id: row.get(0)?,
        path: row.get(1)?,
        name: row.get(2)?,
        alias: row.get(3)?,
        tag: row.get(4)?,
        color: row.get(5)?,
        is_favorite: row.get::<_, i64>(6)? != 0,
        added_at: row.get(7)?,
        last_opened_at: row.get(8)?,
    })
}
