use std::collections::HashSet;

use rusqlite::params;

use crate::i18n::{self, t};
use crate::persistence::Database;
use crate::persistence::paths::current_unix_secs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitShortcutRecord {
    pub id: i64,
    pub title: String,
    pub description: String,
    pub command: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitShortcutImportItem {
    pub title: String,
    pub description: String,
    pub command: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutImportSummary {
    pub imported: usize,
    pub skipped_duplicates: usize,
    pub skipped_invalid: usize,
}

pub fn export_git_shortcuts_json(shortcuts: &[GitShortcutRecord]) -> String {
    let mut out = String::from("{\n  \"version\": 1,\n  \"shortcuts\": [");
    if shortcuts.is_empty() {
        out.push_str("]\n}\n");
        return out;
    }
    out.push('\n');
    for (idx, item) in shortcuts.iter().enumerate() {
        out.push_str("    {\n");
        out.push_str("      \"title\": \"");
        out.push_str(&escape_json_string(&item.title));
        out.push_str("\",\n");
        out.push_str("      \"description\": \"");
        out.push_str(&escape_json_string(&item.description));
        out.push_str("\",\n");
        out.push_str("      \"command\": \"");
        out.push_str(&escape_json_string(&item.command));
        out.push_str("\"\n    }");
        if idx + 1 < shortcuts.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ]\n}\n");
    out
}

pub fn parse_git_shortcuts_json(raw: &str) -> Result<Vec<GitShortcutImportItem>, String> {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut cursor = JsonCursor::new(trimmed);
    cursor.skip_ws();

    let items = match cursor.peek() {
        Some(b'[') => cursor.parse_shortcuts_array()?,
        Some(b'{') => {
            cursor.expect_byte(b'{')?;
            cursor.skip_ws();
            let mut found_shortcuts: Option<Vec<GitShortcutImportItem>> = None;
            if cursor.peek() == Some(b'}') {
                cursor.pos += 1;
            } else {
                loop {
                    cursor.skip_ws();
                    let key = cursor.parse_string()?;
                    cursor.skip_ws();
                    cursor.expect_byte(b':')?;
                    cursor.skip_ws();
                    if key == "shortcuts" {
                        found_shortcuts = Some(cursor.parse_shortcuts_array()?);
                    } else {
                        cursor.skip_value(1)?;
                    }
                    cursor.skip_ws();
                    match cursor.next_byte() {
                        Some(b',') => continue,
                        Some(b'}') => break,
                        _ => {
                            return Err(t(
                                "Se esperaba ',' o '}' en el objeto raíz del JSON.",
                                "Expected ',' or '}' in JSON root object.",
                            )
                            .to_string());
                        }
                    }
                }
            }
            found_shortcuts.ok_or_else(|| {
                t(
                    "El archivo JSON no contiene la lista 'shortcuts'.",
                    "The JSON file does not contain a 'shortcuts' list.",
                )
                .to_string()
            })?
        }
        _ => {
            return Err(t(
                "El archivo JSON debe comenzar con '{' o '['.",
                "The JSON file must start with '{' or '['.",
            )
            .to_string());
        }
    };

    cursor.skip_ws();
    if cursor.pos < cursor.src.len() {
        return Err(t(
            "El archivo JSON contiene caracteres adicionales no válidos al final.",
            "The JSON file contains trailing invalid characters.",
        )
        .to_string());
    }

    if items.is_empty() {
        return Err(t(
            "El archivo JSON no contiene atajos para importar.",
            "The JSON file contains no shortcuts to import.",
        )
        .to_string());
    }

    Ok(items)
}

fn escape_json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

struct JsonCursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        match self.next_byte() {
            Some(b) if b == expected => Ok(()),
            _ => Err(if i18n::is_es() {
                format!(
                    "JSON inválido: se esperaba '{}' en la posición {}.",
                    expected as char, self.pos
                )
            } else {
                format!(
                    "Invalid JSON: expected '{}' at position {}.",
                    expected as char, self.pos
                )
            }),
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = self.next_byte().ok_or_else(|| {
                t(
                    "Secuencia \\u incompleta en cadena JSON.",
                    "Incomplete \\u escape sequence in JSON string.",
                )
                .to_string()
            })?;
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => {
                    return Err(t(
                        "Dígito hexadecimal inválido en secuencia \\u.",
                        "Invalid hex digit in \\u escape sequence.",
                    )
                    .to_string());
                }
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        loop {
            let b = self.peek().ok_or_else(|| {
                t("Cadena JSON sin cierre '\"'.", "Unterminated JSON string.").to_string()
            })?;
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self.next_byte().ok_or_else(|| {
                    t("Escape JSON incompleto.", "Incomplete JSON escape.").to_string()
                })?;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(t(
                                    "Par sustituto UTF-16 incompleto en cadena JSON.",
                                    "Incomplete UTF-16 surrogate pair in JSON string.",
                                )
                                .to_string());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(t(
                                    "Par sustituto UTF-16 inválido en cadena JSON.",
                                    "Invalid UTF-16 surrogate pair in JSON string.",
                                )
                                .to_string());
                            }
                            let cp = 0x10000
                                + ((((code as u32) - 0xD800) << 10) | ((low as u32) - 0xDC00));
                            let ch = char::from_u32(cp).ok_or_else(|| {
                                t(
                                    "Código Unicode inválido en cadena JSON.",
                                    "Invalid Unicode code point in JSON string.",
                                )
                                .to_string()
                            })?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(t(
                                "Par sustituto UTF-16 huérfano en cadena JSON.",
                                "Orphan UTF-16 surrogate pair in JSON string.",
                            )
                            .to_string());
                        } else {
                            let ch = char::from_u32(code as u32).ok_or_else(|| {
                                t(
                                    "Código Unicode inválido en cadena JSON.",
                                    "Invalid Unicode code point in JSON string.",
                                )
                                .to_string()
                            })?;
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(if i18n::is_es() {
                            format!("Secuencia de escape JSON no válida: \\{}", other as char)
                        } else {
                            format!("Invalid JSON escape sequence: \\{}", other as char)
                        });
                    }
                }
            } else if b < 0x20 {
                return Err(t(
                    "Carácter de control sin escapar dentro de cadena JSON.",
                    "Unescaped control character in JSON string.",
                )
                .to_string());
            } else if b < 0x80 {
                self.pos += 1;
                out.push(b as char);
            } else {
                let ch = self.src[self.pos..].chars().next().ok_or_else(|| {
                    t(
                        "Carácter UTF-8 inesperado en JSON.",
                        "Unexpected UTF-8 character in JSON.",
                    )
                    .to_string()
                })?;
                self.pos += ch.len_utf8();
                out.push(ch);
            }
        }
    }

    fn parse_shortcuts_array(&mut self) -> Result<Vec<GitShortcutImportItem>, String> {
        self.expect_byte(b'[')?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(items);
        }
        loop {
            self.skip_ws();
            items.push(self.parse_shortcut_object()?);
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => {
                    return Err(t(
                        "Se esperaba ',' o ']' en el arreglo de atajos.",
                        "Expected ',' or ']' in shortcuts array.",
                    )
                    .to_string());
                }
            }
        }
        Ok(items)
    }

    fn parse_shortcut_object(&mut self) -> Result<GitShortcutImportItem, String> {
        self.expect_byte(b'{')?;
        self.skip_ws();
        let mut title = String::new();
        let mut description = String::new();
        let mut command = String::new();

        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(GitShortcutImportItem {
                title,
                description,
                command,
            });
        }

        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect_byte(b':')?;
            self.skip_ws();
            match key.as_str() {
                "title" => title = self.parse_string_or_null("title")?,
                "description" => description = self.parse_string_or_null("description")?,
                "command" => command = self.parse_string_or_null("command")?,
                _ => self.skip_value(1)?,
            }
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => {
                    return Err(t(
                        "Se esperaba ',' o '}' en el objeto del atajo.",
                        "Expected ',' or '}' in shortcut object.",
                    )
                    .to_string());
                }
            }
        }

        Ok(GitShortcutImportItem {
            title,
            description,
            command,
        })
    }

    fn parse_string_or_null(&mut self, field: &str) -> Result<String, String> {
        if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") {
            self.pos += 4;
            return Ok(String::new());
        }
        if self.peek() == Some(b'"') {
            return self.parse_string();
        }
        Err(if i18n::is_es() {
            format!("El campo '{field}' del atajo debe ser texto.")
        } else {
            format!("Shortcut field '{field}' must be text.")
        })
    }

    fn skip_value(&mut self, depth: usize) -> Result<(), String> {
        if depth > 32 {
            return Err(t(
                "El archivo JSON excede la profundidad máxima permitida.",
                "The JSON file exceeds the maximum allowed depth.",
            )
            .to_string());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'"') => {
                let _ = self.parse_string()?;
                Ok(())
            }
            Some(b'{') => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_ws();
                    let _ = self.parse_string()?;
                    self.skip_ws();
                    self.expect_byte(b':')?;
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.next_byte() {
                        Some(b',') => continue,
                        Some(b'}') => return Ok(()),
                        _ => {
                            return Err(t(
                                "JSON inválido dentro de un objeto.",
                                "Invalid JSON inside object.",
                            )
                            .to_string());
                        }
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.next_byte() {
                        Some(b',') => continue,
                        Some(b']') => return Ok(()),
                        _ => {
                            return Err(t(
                                "JSON inválido dentro de un arreglo.",
                                "Invalid JSON inside array.",
                            )
                            .to_string());
                        }
                    }
                }
            }
            Some(b't') => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"true") {
                    self.pos += 4;
                    Ok(())
                } else {
                    Err(t(
                        "Literal booleano inválido en JSON.",
                        "Invalid boolean literal in JSON.",
                    )
                    .to_string())
                }
            }
            Some(b'f') => {
                if self.bytes.get(self.pos..self.pos + 5) == Some(b"false") {
                    self.pos += 5;
                    Ok(())
                } else {
                    Err(t(
                        "Literal booleano inválido en JSON.",
                        "Invalid boolean literal in JSON.",
                    )
                    .to_string())
                }
            }
            Some(b'n') => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") {
                    self.pos += 4;
                    Ok(())
                } else {
                    Err(t(
                        "Literal null inválido en JSON.",
                        "Invalid null literal in JSON.",
                    )
                    .to_string())
                }
            }
            Some(b'-' | b'0'..=b'9') => self.skip_number(),
            _ => Err(if i18n::is_es() {
                format!("Valor JSON inesperado en la posición {}.", self.pos)
            } else {
                format!("Unexpected JSON value at position {}.", self.pos)
            }),
        }
    }

    fn skip_number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(t("Número JSON inválido.", "Invalid JSON number.").to_string()),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(t(
                    "Número decimal JSON inválido.",
                    "Invalid JSON decimal number.",
                )
                .to_string());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(t("Exponente JSON inválido.", "Invalid JSON exponent.").to_string());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(())
    }
}

impl Database {
    pub fn list_git_shortcuts(&self) -> Vec<GitShortcutRecord> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, title, description, command, created_at, updated_at
             FROM git_shortcuts
             ORDER BY LOWER(title) ASC, id ASC",
        ) else {
            return Vec::new();
        };

        let Ok(rows) = stmt.query_map([], map_git_shortcut_row) else {
            return Vec::new();
        };

        rows.flatten().collect()
    }

    pub fn add_git_shortcut(
        &self,
        title: &str,
        description: &str,
        command: &str,
    ) -> Result<GitShortcutRecord, String> {
        let (clean_title, clean_description, clean_command) =
            validate_shortcut_fields(title, description, command)?;
        let now = current_unix_secs();

        self.conn
            .execute(
                "INSERT INTO git_shortcuts (title, description, command, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![clean_title, clean_description, clean_command, now, now],
            )
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    t("No se pudo guardar el atajo", "Could not save shortcut")
                )
            })?;

        let id = self.conn.last_insert_rowid();
        Ok(GitShortcutRecord {
            id,
            title: clean_title,
            description: clean_description,
            command: clean_command,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn update_git_shortcut(
        &self,
        id: i64,
        title: &str,
        description: &str,
        command: &str,
    ) -> Result<(), String> {
        let (clean_title, clean_description, clean_command) =
            validate_shortcut_fields(title, description, command)?;
        let now = current_unix_secs();

        let affected = self
            .conn
            .execute(
                "UPDATE git_shortcuts
                 SET title = ?1, description = ?2, command = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![clean_title, clean_description, clean_command, now, id],
            )
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    t(
                        "No se pudo actualizar el atajo",
                        "Could not update shortcut"
                    )
                )
            })?;

        if affected == 0 {
            return Err(t(
                "No se encontró el atajo para actualizar.",
                "Shortcut not found for update.",
            )
            .to_string());
        }
        Ok(())
    }

    pub fn delete_git_shortcut(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM git_shortcuts WHERE id = ?1", params![id])
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    t("No se pudo eliminar el atajo", "Could not delete shortcut")
                )
            })?;
        Ok(())
    }

    pub fn clear_all_git_shortcuts(&self) -> Result<usize, String> {
        let affected = self
            .conn
            .execute("DELETE FROM git_shortcuts", [])
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    t(
                        "No se pudieron eliminar los atajos",
                        "Could not clear shortcuts"
                    )
                )
            })?;
        Ok(affected)
    }

    pub fn import_git_shortcuts(
        &self,
        items: &[GitShortcutImportItem],
    ) -> Result<ShortcutImportSummary, String> {
        let mut seen: HashSet<(String, String)> = self
            .list_git_shortcuts()
            .into_iter()
            .map(|s| {
                (
                    s.title.trim().to_lowercase(),
                    s.command.trim().replace("\r\n", "\n"),
                )
            })
            .collect();

        let tx = self.conn.unchecked_transaction().map_err(|e| {
            format!(
                "{}: {e}",
                t(
                    "No se pudo iniciar la importación",
                    "Could not start import"
                )
            )
        })?;
        let now = current_unix_secs();
        let mut summary = ShortcutImportSummary {
            imported: 0,
            skipped_duplicates: 0,
            skipped_invalid: 0,
        };

        for item in items {
            let Ok((clean_title, clean_description, clean_command)) =
                validate_shortcut_fields(&item.title, &item.description, &item.command)
            else {
                summary.skipped_invalid += 1;
                continue;
            };

            let key = (clean_title.to_lowercase(), clean_command.clone());
            if !seen.insert(key) {
                summary.skipped_duplicates += 1;
                continue;
            }

            tx.execute(
                "INSERT INTO git_shortcuts (title, description, command, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![clean_title, clean_description, clean_command, now, now],
            )
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    t(
                        "No se pudo insertar atajo importado",
                        "Could not insert imported shortcut"
                    )
                )
            })?;
            summary.imported += 1;
        }

        tx.commit().map_err(|e| {
            format!(
                "{}: {e}",
                t(
                    "No se pudo finalizar la importación",
                    "Could not finish import"
                )
            )
        })?;
        Ok(summary)
    }
}

fn validate_shortcut_fields(
    title: &str,
    description: &str,
    command: &str,
) -> Result<(String, String, String), String> {
    let clean_title = title.trim().to_string();
    let clean_description = description.trim().replace("\r\n", "\n");
    let clean_command = command.trim().replace("\r\n", "\n");

    if clean_title.is_empty() {
        return Err(t(
            "El título del atajo no puede estar vacío.",
            "Shortcut title cannot be empty.",
        )
        .to_string());
    }
    if clean_command.is_empty() {
        return Err(t(
            "El comando no puede estar vacío.",
            "Command cannot be empty.",
        )
        .to_string());
    }

    Ok((clean_title, clean_description, clean_command))
}

fn map_git_shortcut_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<GitShortcutRecord> {
    Ok(GitShortcutRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        command: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}
