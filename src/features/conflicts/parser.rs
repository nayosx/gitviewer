use std::fs;
use std::io::ErrorKind;

use crate::git::paths::{
    FileFingerprint, PathSecurityError, fingerprint_bytes, resolve_existing_repo_file,
    validate_relative_path,
};
use crate::i18n::t;

pub const MAX_CONFLICT_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    Current,
    Incoming,
    BothCurrentFirst,
    BothIncomingFirst,
    Manual(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverPreview {
    None,
    Current,
    Incoming,
    BothCurrentFirst,
    BothIncomingFirst,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictBlock {
    pub id: usize,
    pub start_line: usize,
    pub current_label: String,
    pub base_label: Option<String>,
    pub incoming_label: String,
    pub current_lines: Vec<String>,
    pub base_lines: Option<Vec<String>>,
    pub incoming_lines: Vec<String>,
    pub choice: Option<ConflictChoice>,
    pub editing_manual: bool,
    pub manual_draft: String,
}

impl ConflictBlock {
    pub fn resolved_lines(&self) -> Option<Vec<String>> {
        match self.choice.as_ref()? {
            ConflictChoice::Current => Some(self.current_lines.clone()),
            ConflictChoice::Incoming => Some(self.incoming_lines.clone()),
            ConflictChoice::BothCurrentFirst => {
                let mut out = self.current_lines.clone();
                out.extend(self.incoming_lines.iter().cloned());
                Some(out)
            }
            ConflictChoice::BothIncomingFirst => {
                let mut out = self.incoming_lines.clone();
                out.extend(self.current_lines.iter().cloned());
                Some(out)
            }
            ConflictChoice::Manual(text) => Some(split_text_lines(text)),
        }
    }

    pub fn preview_lines(&self, hover: HoverPreview) -> Option<Vec<String>> {
        match hover {
            HoverPreview::None => None,
            HoverPreview::Current => Some(self.current_lines.clone()),
            HoverPreview::Incoming => Some(self.incoming_lines.clone()),
            HoverPreview::BothCurrentFirst => {
                let mut out = self.current_lines.clone();
                out.extend(self.incoming_lines.iter().cloned());
                Some(out)
            }
            HoverPreview::BothIncomingFirst => {
                let mut out = self.incoming_lines.clone();
                out.extend(self.current_lines.iter().cloned());
                Some(out)
            }
            HoverPreview::Manual => Some(split_text_lines(&self.initial_manual_text())),
        }
    }

    pub fn initial_manual_text(&self) -> String {
        if let Some(lines) = self.resolved_lines() {
            return lines.join("\n");
        }
        let mut out = Vec::with_capacity(self.current_lines.len() + self.incoming_lines.len());
        out.extend(self.current_lines.iter().cloned());
        out.extend(self.incoming_lines.iter().cloned());
        out.join("\n")
    }

    fn raw_marker_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let cur_hdr = if self.current_label.is_empty() {
            "<<<<<<< HEAD".to_string()
        } else {
            format!("<<<<<<< {}", self.current_label)
        };
        lines.push(cur_hdr);
        lines.extend(self.current_lines.iter().cloned());

        if let Some(base) = &self.base_lines {
            let base_hdr = match &self.base_label {
                Some(lbl) if !lbl.is_empty() => format!("||||||| {lbl}"),
                _ => "|||||||".to_string(),
            };
            lines.push(base_hdr);
            lines.extend(base.iter().cloned());
        }

        lines.push("=======".to_string());
        lines.extend(self.incoming_lines.iter().cloned());

        let inc_hdr = if self.incoming_label.is_empty() {
            ">>>>>>> incoming".to_string()
        } else {
            format!(">>>>>>> {}", self.incoming_label)
        };
        lines.push(inc_hdr);
        lines
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeSegment {
    Context {
        start_line: usize,
        lines: Vec<String>,
    },
    Conflict(ConflictBlock),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedConflictFile {
    pub rel_path: String,
    pub index_status: char,
    pub worktree_status: char,
    pub line_ending: &'static str,
    pub trailing_newline: bool,
    pub has_utf8_bom: bool,
    pub non_utf8: bool,
    pub disk_fingerprint: Option<FileFingerprint>,
    pub ack_external_fingerprint: Option<FileFingerprint>,
    pub stage_failed_after_write: bool,
    pub edit_revision: u64,
    pub segments: Vec<MergeSegment>,
    pub is_binary: bool,
    pub missing_on_disk: bool,
    pub read_error: Option<String>,
    pub dirty: bool,
}

impl ParsedConflictFile {
    pub fn conflict_count(&self) -> usize {
        self.segments
            .iter()
            .filter(|seg| matches!(seg, MergeSegment::Conflict(_)))
            .count()
    }

    pub fn resolved_count(&self) -> usize {
        self.segments
            .iter()
            .filter(|seg| match seg {
                MergeSegment::Conflict(block) => block.choice.is_some(),
                MergeSegment::Context { .. } => false,
            })
            .count()
    }

    pub fn unresolved_count(&self) -> usize {
        self.conflict_count().saturating_sub(self.resolved_count())
    }

    pub fn all_resolved(&self) -> bool {
        self.unresolved_count() == 0
    }

    pub fn is_delete_modify(&self) -> bool {
        matches!(
            (self.index_status, self.worktree_status),
            ('D', 'U') | ('U', 'D') | ('A', 'U') | ('U', 'A') | ('D', 'D')
        )
    }

    pub fn render_resolved_text(&self) -> String {
        let mut all_lines: Vec<String> = Vec::new();
        for seg in &self.segments {
            match seg {
                MergeSegment::Context { lines, .. } => {
                    all_lines.extend(lines.iter().cloned());
                }
                MergeSegment::Conflict(block) => {
                    if let Some(resolved) = block.resolved_lines() {
                        all_lines.extend(resolved);
                    } else {
                        all_lines.extend(block.raw_marker_lines());
                    }
                }
            }
        }
        if all_lines.is_empty() {
            return String::new();
        }
        let mut out = String::with_capacity(
            all_lines.iter().map(String::len).sum::<usize>()
                + all_lines.len() * self.line_ending.len()
                + 4,
        );
        if self.has_utf8_bom {
            out.push('\u{FEFF}');
        }
        out.push_str(&all_lines.join(self.line_ending));
        if self.trailing_newline {
            out.push_str(self.line_ending);
        }
        out
    }

    pub fn apply_all(&mut self, choice: ConflictChoice) {
        let mut changed = false;
        for seg in &mut self.segments {
            if let MergeSegment::Conflict(block) = seg {
                block.choice = Some(choice.clone());
                block.editing_manual = false;
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
            self.edit_revision = self.edit_revision.wrapping_add(1);
        }
    }

    pub fn reset_all(&mut self) {
        let mut changed = false;
        for seg in &mut self.segments {
            if let MergeSegment::Conflict(block) = seg
                && (block.choice.is_some() || block.editing_manual)
            {
                block.choice = None;
                block.editing_manual = false;
                block.manual_draft.clear();
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
            self.edit_revision = self.edit_revision.wrapping_add(1);
        }
    }

    pub fn load_from_disk(
        repo_path: &str,
        rel_path: &str,
        index_status: char,
        worktree_status: char,
    ) -> Self {
        let mut empty = Self {
            rel_path: rel_path.to_string(),
            index_status,
            worktree_status,
            line_ending: "\n",
            trailing_newline: true,
            has_utf8_bom: false,
            non_utf8: false,
            disk_fingerprint: None,
            ack_external_fingerprint: None,
            stage_failed_after_write: false,
            edit_revision: 0,
            segments: Vec::new(),
            is_binary: false,
            missing_on_disk: false,
            read_error: None,
            dirty: false,
        };

        let full_path = match resolve_existing_repo_file(repo_path, rel_path) {
            Ok(p) => p,
            Err(PathSecurityError::NotFound) => {
                empty.missing_on_disk = true;
                return empty;
            }
            Err(err) => {
                empty.read_error = Some(err.to_string());
                return empty;
            }
        };

        let meta = match fs::metadata(&full_path) {
            Ok(m) => m,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                empty.missing_on_disk = true;
                return empty;
            }
            Err(err) => {
                empty.read_error = Some(format!(
                    "{}: {err}",
                    t("No se pudo leer el archivo", "Could not read file")
                ));
                return empty;
            }
        };

        if meta.len() > MAX_CONFLICT_FILE_BYTES {
            empty.read_error = Some(
                t(
                    "El archivo en conflicto supera el límite de 16 MB para el resolvedor visual. Ábrelo en tu editor externo.",
                    "The conflicted file exceeds the 16 MB limit for the visual resolver. Open it in your external editor.",
                )
                .to_string(),
            );
            return empty;
        }

        match fs::read(&full_path) {
            Ok(bytes) => {
                let fp = fingerprint_bytes(&bytes, meta.len(), meta.modified().ok());
                if bytes.contains(&0) {
                    empty.is_binary = true;
                    empty.disk_fingerprint = Some(fp);
                    return empty;
                }
                match std::str::from_utf8(&bytes) {
                    Ok(raw) => {
                        let mut parsed =
                            parse_conflict_text(rel_path, raw, index_status, worktree_status);
                        parsed.disk_fingerprint = Some(fp);
                        parsed
                    }
                    Err(_) => {
                        empty.non_utf8 = true;
                        empty.disk_fingerprint = Some(fp);
                        empty.read_error = Some(
                            t(
                                "El archivo no está codificado en UTF-8. Para evitar corrupción de caracteres, edítalo en un editor externo o elige una versión completa (ours/theirs).",
                                "This file is not valid UTF-8. To prevent character corruption, edit it in an external editor or pick a full version (ours/theirs).",
                            )
                            .to_string(),
                        );
                        empty
                    }
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                empty.missing_on_disk = true;
                empty
            }
            Err(err) => {
                empty.read_error = Some(format!(
                    "{}: {err}",
                    t("No se pudo leer el archivo", "Could not read file")
                ));
                empty
            }
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn is_safe_relative_path(rel_path: &str) -> bool {
    validate_relative_path(rel_path).is_ok()
}

fn split_text_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let normalized = text.replace("\r\n", "\n");
    let stripped = normalized.strip_suffix('\n').unwrap_or(&normalized);
    if stripped.is_empty() && normalized == "\n" {
        return vec![String::new()];
    }
    stripped.split('\n').map(str::to_string).collect()
}

fn match_marker_with_label(line: &str, marker_char: char) -> Option<String> {
    let count = line.bytes().take_while(|&b| b == marker_char as u8).count();
    if count < 7 {
        return None;
    }
    let rest = &line[count..];
    if rest.is_empty() {
        return Some(String::new());
    }
    if rest.starts_with(char::is_whitespace) {
        return Some(rest.trim().to_string());
    }
    None
}

fn is_separator_marker(line: &str) -> bool {
    let count = line.bytes().take_while(|&b| b == b'=').count();
    if count < 7 {
        return false;
    }
    line[count..].trim().is_empty()
}

pub fn parse_conflict_text(
    rel_path: &str,
    raw: &str,
    index_status: char,
    worktree_status: char,
) -> ParsedConflictFile {
    let (has_utf8_bom, raw) = match raw.strip_prefix('\u{FEFF}') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let crlf_count = raw.matches("\r\n").count();
    let total_lf = raw.bytes().filter(|&b| b == b'\n').count();
    let lf_only_count = total_lf.saturating_sub(crlf_count);
    let line_ending = if crlf_count > 0 && crlf_count >= lf_only_count {
        "\r\n"
    } else {
        "\n"
    };
    let trailing_newline = raw.ends_with('\n');

    let lines: Vec<String> = if raw.is_empty() {
        Vec::new()
    } else {
        let without_final = if let Some(s) = raw.strip_suffix("\r\n") {
            s
        } else {
            raw.strip_suffix('\n').unwrap_or(raw)
        };
        without_final
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect()
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ParseStage {
        Current,
        Base,
        Incoming,
    }

    let mut segments: Vec<MergeSegment> = Vec::new();
    let mut ctx_lines: Vec<String> = Vec::new();
    let mut ctx_start_line = 1usize;
    let mut conflict_counter = 0usize;

    let mut i = 0usize;
    while i < lines.len() {
        let line = &lines[i];
        if let Some(cur_lbl) = match_marker_with_label(line, '<') {
            let start_idx = i;
            let start_line = i + 1;
            let current_label = if cur_lbl.is_empty() {
                "HEAD".to_string()
            } else {
                cur_lbl
            };

            let mut stage = ParseStage::Current;
            let mut current_lines: Vec<String> = Vec::new();
            let mut base_label: Option<String> = None;
            let mut base_lines: Option<Vec<String>> = None;
            let mut incoming_lines: Vec<String> = Vec::new();
            let mut closed_incoming_label: Option<String> = None;

            let mut j = i + 1;
            while j < lines.len() {
                let inner = &lines[j];
                match stage {
                    ParseStage::Current => {
                        if let Some(b_lbl) = match_marker_with_label(inner, '|') {
                            base_label = (!b_lbl.is_empty()).then_some(b_lbl);
                            base_lines = Some(Vec::new());
                            stage = ParseStage::Base;
                        } else if is_separator_marker(inner) {
                            stage = ParseStage::Incoming;
                        } else {
                            current_lines.push(inner.clone());
                        }
                    }
                    ParseStage::Base => {
                        if is_separator_marker(inner) {
                            stage = ParseStage::Incoming;
                        } else if let Some(b) = base_lines.as_mut() {
                            b.push(inner.clone());
                        }
                    }
                    ParseStage::Incoming => {
                        if let Some(inc_lbl) = match_marker_with_label(inner, '>') {
                            closed_incoming_label = Some(if inc_lbl.is_empty() {
                                "incoming".to_string()
                            } else {
                                inc_lbl
                            });
                            break;
                        } else {
                            incoming_lines.push(inner.clone());
                        }
                    }
                }
                j += 1;
            }

            if let Some(incoming_label) = closed_incoming_label {
                if !ctx_lines.is_empty() {
                    segments.push(MergeSegment::Context {
                        start_line: ctx_start_line,
                        lines: std::mem::take(&mut ctx_lines),
                    });
                }
                segments.push(MergeSegment::Conflict(ConflictBlock {
                    id: conflict_counter,
                    start_line,
                    current_label,
                    base_label,
                    incoming_label,
                    current_lines,
                    base_lines,
                    incoming_lines,
                    choice: None,
                    editing_manual: false,
                    manual_draft: String::new(),
                }));
                conflict_counter += 1;
                i = j + 1;
                ctx_start_line = i + 1;
                continue;
            } else {
                // Unclosed conflict markers: preserve lines verbatim as context without loss.
                if ctx_lines.is_empty() {
                    ctx_start_line = start_idx + 1;
                }
                ctx_lines.extend(lines[start_idx..].iter().cloned());
                break;
            }
        }

        if ctx_lines.is_empty() {
            ctx_start_line = i + 1;
        }
        ctx_lines.push(line.clone());
        i += 1;
    }

    if !ctx_lines.is_empty() {
        segments.push(MergeSegment::Context {
            start_line: ctx_start_line,
            lines: ctx_lines,
        });
    }

    ParsedConflictFile {
        rel_path: rel_path.to_string(),
        index_status,
        worktree_status,
        line_ending,
        trailing_newline,
        has_utf8_bom,
        non_utf8: false,
        disk_fingerprint: None,
        ack_external_fingerprint: None,
        stage_failed_after_write: false,
        edit_revision: 0,
        segments,
        is_binary: false,
        missing_on_disk: false,
        read_error: None,
        dirty: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_way_conflicts_and_renders_all_choices() {
        let raw = "\
line 1
<<<<<<< HEAD
let a = 1;
=======
let a = 2;
>>>>>>> feature/two
middle
<<<<<<< HEAD
let b = 10;
=======
let b = 20;
>>>>>>> feature/two
end
";
        let mut parsed = parse_conflict_text("src/main.rs", raw, 'U', 'U');
        assert_eq!(parsed.line_ending, "\n");
        assert!(parsed.trailing_newline);
        assert_eq!(parsed.conflict_count(), 2);
        assert_eq!(parsed.resolved_count(), 0);
        assert!(!parsed.all_resolved());

        // Set Current on conflict 0 and Incoming on conflict 1
        for seg in &mut parsed.segments {
            if let MergeSegment::Conflict(b) = seg {
                if b.id == 0 {
                    assert_eq!(b.current_label, "HEAD");
                    assert_eq!(b.incoming_label, "feature/two");
                    b.choice = Some(ConflictChoice::Current);
                } else {
                    b.choice = Some(ConflictChoice::Incoming);
                }
            }
        }
        assert_eq!(parsed.resolved_count(), 2);
        assert!(parsed.all_resolved());
        assert_eq!(
            parsed.render_resolved_text(),
            "line 1\nlet a = 1;\nmiddle\nlet b = 20;\nend\n"
        );

        // Both orders + Manual on conflict 0
        if let MergeSegment::Conflict(b0) = &mut parsed.segments[1] {
            b0.choice = Some(ConflictChoice::BothCurrentFirst);
            assert_eq!(
                b0.resolved_lines().unwrap(),
                vec!["let a = 1;".to_string(), "let a = 2;".to_string()]
            );

            b0.choice = Some(ConflictChoice::BothIncomingFirst);
            assert_eq!(
                b0.resolved_lines().unwrap(),
                vec!["let a = 2;".to_string(), "let a = 1;".to_string()]
            );

            b0.choice = Some(ConflictChoice::Manual("let a = 3;\nlet c = 4;".to_string()));
            assert_eq!(
                b0.resolved_lines().unwrap(),
                vec!["let a = 3;".to_string(), "let c = 4;".to_string()]
            );
        } else {
            panic!("expected conflict at segment 1");
        }
    }

    #[test]
    fn parses_diff3_markers_preserves_crlf_and_handles_apply_reset() {
        let raw = "top\r\n<<<<<<< ours\r\nfoo\r\n||||||| base_label\r\nold_base\r\n=======\r\nbar\r\n>>>>>>> theirs\r\nbottom";
        let mut parsed = parse_conflict_text("cfg.txt", raw, 'U', 'U');
        assert_eq!(parsed.line_ending, "\r\n");
        assert!(!parsed.trailing_newline);
        assert_eq!(parsed.conflict_count(), 1);

        if let MergeSegment::Conflict(block) = &parsed.segments[1] {
            assert_eq!(block.current_label, "ours");
            assert_eq!(block.base_label.as_deref(), Some("base_label"));
            assert_eq!(
                block.base_lines.as_deref(),
                Some(&["old_base".to_string()][..])
            );
            assert_eq!(block.incoming_label, "theirs");
        } else {
            panic!("expected conflict block");
        }

        // Unresolved renders original markers faithfully without trailing newline
        let unresolved_out = parsed.render_resolved_text();
        assert!(unresolved_out.contains("||||||| base_label\r\nold_base\r\n=======\r\nbar"));
        assert!(!unresolved_out.ends_with("\r\n"));

        parsed.apply_all(ConflictChoice::BothCurrentFirst);
        assert!(parsed.dirty);
        assert!(parsed.all_resolved());
        assert_eq!(parsed.render_resolved_text(), "top\r\nfoo\r\nbar\r\nbottom");

        parsed.reset_all();
        assert_eq!(parsed.resolved_count(), 0);
        assert!(!parsed.all_resolved());
    }

    #[test]
    fn handles_unclosed_markers_safely_without_dropping_lines() {
        let raw = "a\n<<<<<<< HEAD\nb\n=======\nc\n";
        let parsed = parse_conflict_text("broken.txt", raw, 'U', 'U');
        assert_eq!(parsed.conflict_count(), 0);
        assert!(parsed.all_resolved());
        assert_eq!(parsed.render_resolved_text(), raw);
    }

    #[test]
    fn rejects_path_traversal_and_identifies_delete_modify() {
        assert!(!is_safe_relative_path("../secret.txt"));
        assert!(!is_safe_relative_path("/abs/file.txt"));
        assert!(is_safe_relative_path("src/merge_parser.rs"));

        let dm = parse_conflict_text("deleted.rs", "", 'D', 'U');
        assert!(dm.is_delete_modify());
    }
}
