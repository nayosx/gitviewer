use std::collections::HashMap;

use crate::git::UntrackedFile;
use crate::i18n::t;

#[derive(Clone, Debug)]
pub struct DiffSegment {
    pub text: String,
    pub changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowType {
    Del,
    Add,
    Ctx,
    Empty,
    Hunk,
}

#[derive(Clone, Debug)]
pub struct SideBySideRow {
    pub left_num: Option<usize>,
    pub left_text: String,
    pub left_type: RowType,
    pub left_parts: Option<Vec<DiffSegment>>,
    pub right_num: Option<usize>,
    pub right_text: String,
    pub right_type: RowType,
    pub right_parts: Option<Vec<DiffSegment>>,
}

#[derive(Clone, Debug)]
pub struct UnifiedRow {
    pub old_num: Option<usize>,
    pub new_num: Option<usize>,
    pub prefix: char,
    pub text: String,
    pub row_type: RowType,
    pub parts: Option<Vec<DiffSegment>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum FileDiffKind {
    #[default]
    Text,
    #[allow(dead_code)]
    Unchanged,
    Binary,
    TooLarge,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct FileDiff {
    pub file_path: String,
    pub status: String,
    pub is_staged: bool,
    pub kind: FileDiffKind,
    pub rows: Vec<SideBySideRow>,
    pub unified_rows: Vec<UnifiedRow>,
    pub max_col_chars: usize,
    pub max_unified_chars: usize,
    pub additions: usize,
    pub deletions: usize,
}

impl FileDiff {
    #[cfg(test)]
    pub fn count_text_matches(&self, query_lower: &str) -> usize {
        if query_lower.is_empty() {
            return 0;
        }
        self.unified_rows
            .iter()
            .map(|r| {
                crate::features::search::engine::count_matches(&r.text, query_lower, false, false)
            })
            .sum()
    }
}

fn compute_max_col_chars(rows: &[SideBySideRow]) -> usize {
    rows.iter()
        .map(|r| {
            r.left_text
                .chars()
                .count()
                .max(r.right_text.chars().count())
        })
        .max()
        .unwrap_or(0)
}

fn build_unified_rows_and_stats(rows: &[SideBySideRow]) -> (Vec<UnifiedRow>, usize, usize, usize) {
    let mut unified = Vec::with_capacity(rows.len());
    let mut pending_adds: Vec<UnifiedRow> = Vec::new();
    let mut additions = 0usize;
    let mut deletions = 0usize;
    let mut max_chars = 0usize;

    let flush_adds = |unified: &mut Vec<UnifiedRow>, pending_adds: &mut Vec<UnifiedRow>| {
        unified.append(pending_adds);
    };

    for r in rows {
        if r.left_type == RowType::Hunk {
            flush_adds(&mut unified, &mut pending_adds);
            max_chars = max_chars.max(r.left_text.chars().count());
            unified.push(UnifiedRow {
                old_num: None,
                new_num: None,
                prefix: ' ',
                text: r.left_text.clone(),
                row_type: RowType::Hunk,
                parts: None,
            });
            continue;
        }

        if r.left_type == RowType::Ctx {
            flush_adds(&mut unified, &mut pending_adds);
            max_chars = max_chars.max(r.left_text.chars().count());
            unified.push(UnifiedRow {
                old_num: r.left_num,
                new_num: r.right_num,
                prefix: ' ',
                text: r.left_text.clone(),
                row_type: RowType::Ctx,
                parts: None,
            });
            continue;
        }

        if r.left_type == RowType::Del {
            deletions += 1;
            max_chars = max_chars.max(r.left_text.chars().count());
            unified.push(UnifiedRow {
                old_num: r.left_num,
                new_num: None,
                prefix: '-',
                text: r.left_text.clone(),
                row_type: RowType::Del,
                parts: r.left_parts.clone(),
            });
        }

        if r.right_type == RowType::Add {
            additions += 1;
            max_chars = max_chars.max(r.right_text.chars().count());
            pending_adds.push(UnifiedRow {
                old_num: None,
                new_num: r.right_num,
                prefix: '+',
                text: r.right_text.clone(),
                row_type: RowType::Add,
                parts: r.right_parts.clone(),
            });
        }
    }

    flush_adds(&mut unified, &mut pending_adds);
    (unified, max_chars, additions, deletions)
}

fn finalize_file_diff(mut diff: FileDiff) -> FileDiff {
    diff.max_col_chars = compute_max_col_chars(&diff.rows);
    let (unified_rows, max_unified_chars, additions, deletions) =
        build_unified_rows_and_stats(&diff.rows);
    diff.unified_rows = unified_rows;
    diff.max_unified_chars = max_unified_chars;
    diff.additions = additions;
    diff.deletions = deletions;
    diff
}

fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();

    while let Some(&c) = chars.peek() {
        let mut tok = String::new();
        if c.is_alphanumeric() || c == '_' {
            while let Some(&nc) = chars.peek() {
                if nc.is_alphanumeric() || nc == '_' {
                    tok.push(nc);
                    chars.next();
                } else {
                    break;
                }
            }
        } else if c.is_whitespace() {
            while let Some(&nc) = chars.peek() {
                if nc.is_whitespace() {
                    tok.push(nc);
                    chars.next();
                } else {
                    break;
                }
            }
        } else {
            while let Some(&nc) = chars.peek() {
                if !nc.is_alphanumeric() && nc != '_' && !nc.is_whitespace() {
                    tok.push(nc);
                    chars.next();
                } else {
                    break;
                }
            }
        }
        tokens.push(tok);
    }

    tokens
}

pub fn compute_inline_segments(left: &str, right: &str) -> (Vec<DiffSegment>, Vec<DiffSegment>) {
    let a = tokenize(left);
    let b = tokenize(right);

    let mut start = 0usize;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }

    let mut end_a = a.len() as isize - 1;
    let mut end_b = b.len() as isize - 1;
    while end_a >= start as isize
        && end_b >= start as isize
        && a[end_a as usize] == b[end_b as usize]
    {
        end_a -= 1;
        end_b -= 1;
    }

    let build_parts = |tokens: &[String], end_idx: isize| -> Vec<DiffSegment> {
        let mut parts = Vec::new();
        let end_pos = if end_idx + 1 >= start as isize {
            (end_idx + 1) as usize
        } else {
            start
        };
        let prefix: String = tokens[..start].concat();
        let mid: String = tokens[start..end_pos].concat();
        let suffix: String = tokens[end_pos..].concat();

        if !prefix.is_empty() {
            parts.push(DiffSegment {
                text: prefix,
                changed: false,
            });
        }
        if !mid.is_empty() {
            parts.push(DiffSegment {
                text: mid,
                changed: true,
            });
        }
        if !suffix.is_empty() {
            parts.push(DiffSegment {
                text: suffix,
                changed: false,
            });
        }
        if parts.is_empty() {
            parts.push(DiffSegment {
                text: String::new(),
                changed: false,
            });
        }
        parts
    };

    (build_parts(&a, end_a), build_parts(&b, end_b))
}

fn parse_diff_git_header_path(rest: &str) -> String {
    if let Some(after_a) = rest.strip_prefix("a/") {
        if let Some((_old, new_path)) = after_a.rsplit_once(" b/") {
            if !new_path.is_empty() {
                return new_path.to_string();
            }
        }
    }
    rest.rsplit_once(" b/")
        .map(|(_, s)| s.to_string())
        .unwrap_or_else(|| rest.to_string())
}

pub fn parse_side_by_side_diff(
    raw: &str,
    status_by_path: &HashMap<String, String>,
    is_staged: bool,
) -> Vec<FileDiff> {
    if raw.trim().is_empty() {
        return Vec::new();
    }

    let mut files: Vec<FileDiff> = Vec::new();
    let mut current: Option<FileDiff> = None;
    let mut left_line = 0usize;
    let mut right_line = 0usize;
    let mut pending_dels: Vec<(usize, String)> = Vec::new();
    let mut pending_adds: Vec<(usize, String)> = Vec::new();

    let flush_pending = |current: &mut Option<FileDiff>,
                         pending_dels: &mut Vec<(usize, String)>,
                         pending_adds: &mut Vec<(usize, String)>| {
        let Some(cur) = current.as_mut() else {
            return;
        };
        let count = pending_dels.len().max(pending_adds.len());
        for i in 0..count {
            let del = pending_dels.get(i);
            let add = pending_adds.get(i);
            let (left_parts, right_parts) = match (del, add) {
                (Some((_, dt)), Some((_, at))) => {
                    let (lp, rp) = compute_inline_segments(dt, at);
                    (Some(lp), Some(rp))
                }
                _ => (None, None),
            };
            cur.rows.push(SideBySideRow {
                left_num: del.map(|(n, _)| *n),
                left_text: del.map(|(_, t)| t.clone()).unwrap_or_default(),
                left_type: if del.is_some() {
                    RowType::Del
                } else {
                    RowType::Empty
                },
                left_parts,
                right_num: add.map(|(n, _)| *n),
                right_text: add.map(|(_, t)| t.clone()).unwrap_or_default(),
                right_type: if add.is_some() {
                    RowType::Add
                } else {
                    RowType::Empty
                },
                right_parts,
            });
        }
        pending_dels.clear();
        pending_adds.clear();
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_pending(&mut current, &mut pending_dels, &mut pending_adds);
            if let Some(prev) = current.take() {
                files.push(finalize_file_diff(prev));
            }
            let file_path = parse_diff_git_header_path(rest);
            let status = status_by_path
                .get(&file_path)
                .cloned()
                .unwrap_or_else(|| "M".to_string());
            current = Some(FileDiff {
                file_path,
                status,
                is_staged,
                kind: FileDiffKind::Text,
                rows: Vec::new(),
                unified_rows: Vec::new(),
                max_col_chars: 0,
                max_unified_chars: 0,
                additions: 0,
                deletions: 0,
            });
            continue;
        }

        let Some(cur) = current.as_mut() else {
            continue;
        };

        if line.starts_with("Binary files ") && line.ends_with(" differ")
            || line == "GIT binary patch"
        {
            cur.kind = FileDiffKind::Binary;
            if cur.rows.is_empty() {
                let msg = t("[Archivo binario modificado]", "[Binary file changed]").to_string();
                cur.rows.push(SideBySideRow {
                    left_num: None,
                    left_text: msg.clone(),
                    left_type: RowType::Hunk,
                    left_parts: None,
                    right_num: None,
                    right_text: msg,
                    right_type: RowType::Hunk,
                    right_parts: None,
                });
            }
            continue;
        }

        if let Some(plus_path) = line.strip_prefix("+++ b/") {
            if !plus_path.is_empty() && plus_path != cur.file_path {
                cur.file_path = plus_path.to_string();
                if let Some(st) = status_by_path.get(&cur.file_path) {
                    cur.status = st.clone();
                }
            }
            continue;
        }

        if line.starts_with("new file mode") {
            cur.status = status_by_path
                .get(&cur.file_path)
                .cloned()
                .unwrap_or_else(|| "A".to_string());
            continue;
        }
        if line.starts_with("deleted file mode") {
            cur.status = status_by_path
                .get(&cur.file_path)
                .cloned()
                .unwrap_or_else(|| "D".to_string());
            continue;
        }
        if line.starts_with("rename ") {
            cur.status = status_by_path
                .get(&cur.file_path)
                .cloned()
                .unwrap_or_else(|| "R".to_string());
            continue;
        }
        if line.starts_with("index ") || line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }

        if line.starts_with("@@") {
            flush_pending(&mut current, &mut pending_dels, &mut pending_adds);
            if let Some((l_start, r_start)) = parse_hunk_header(line) {
                left_line = l_start;
                right_line = r_start;
            }
            if let Some(cur) = current.as_mut() {
                cur.rows.push(SideBySideRow {
                    left_num: None,
                    left_text: line.to_string(),
                    left_type: RowType::Hunk,
                    left_parts: None,
                    right_num: None,
                    right_text: line.to_string(),
                    right_type: RowType::Hunk,
                    right_parts: None,
                });
            }
            continue;
        }

        if let Some(stripped) = line.strip_prefix('-') {
            pending_dels.push((left_line, stripped.to_string()));
            left_line += 1;
        } else if let Some(stripped) = line.strip_prefix('+') {
            pending_adds.push((right_line, stripped.to_string()));
            right_line += 1;
        } else if let Some(stripped) = line.strip_prefix(' ') {
            flush_pending(&mut current, &mut pending_dels, &mut pending_adds);
            if let Some(cur) = current.as_mut() {
                cur.rows.push(SideBySideRow {
                    left_num: Some(left_line),
                    left_text: stripped.to_string(),
                    left_type: RowType::Ctx,
                    left_parts: None,
                    right_num: Some(right_line),
                    right_text: stripped.to_string(),
                    right_type: RowType::Ctx,
                    right_parts: None,
                });
            }
            left_line += 1;
            right_line += 1;
        }
    }

    flush_pending(&mut current, &mut pending_dels, &mut pending_adds);
    if let Some(last) = current.take() {
        files.push(finalize_file_diff(last));
    }

    files
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    // Format: @@ -12,5 +20,8 @@ ...
    let rest = line.strip_prefix("@@ -")?;
    let mut parts = rest.split_whitespace();
    let left_part = parts.next()?;
    let right_part = parts.next()?.strip_prefix('+')?;
    let l_num = left_part.split(',').next()?.parse::<usize>().ok()?;
    let r_num = right_part.split(',').next()?.parse::<usize>().ok()?;
    Some((l_num, r_num))
}

pub fn untracked_to_file_diffs(untracked: &[UntrackedFile]) -> Vec<FileDiff> {
    untracked
        .iter()
        .map(|file| {
            if file.read_error.is_some() || file.is_binary || file.too_large || file.skipped_limit {
                let (kind, msg) = if let Some(err) = &file.read_error {
                    (
                        FileDiffKind::Error(err.clone()),
                        format!(
                            "[{}]: {err}",
                            t("Error al leer archivo nuevo", "Error reading new file")
                        ),
                    )
                } else if file.is_binary {
                    (
                        FileDiffKind::Binary,
                        t("[Archivo binario nuevo]", "[New binary file]").to_string(),
                    )
                } else if file.skipped_limit {
                    (
                        FileDiffKind::TooLarge,
                        t(
                            "[Vista previa omitida: límite de archivos sin seguimiento]",
                            "[Preview skipped: untracked files limit]",
                        )
                        .to_string(),
                    )
                } else {
                    (
                        FileDiffKind::TooLarge,
                        t(
                            "[Archivo nuevo demasiado grande para previsualizar (>512 KB)]",
                            "[New file too large to preview (>512 KB)]",
                        )
                        .to_string(),
                    )
                };
                let rows = vec![SideBySideRow {
                    left_num: None,
                    left_text: String::new(),
                    left_type: RowType::Empty,
                    left_parts: None,
                    right_num: Some(1),
                    right_text: msg,
                    right_type: RowType::Add,
                    right_parts: None,
                }];
                let max_col_chars = compute_max_col_chars(&rows);
                let (unified_rows, max_unified_chars, _, _) = build_unified_rows_and_stats(&rows);
                return FileDiff {
                    file_path: file.path.clone(),
                    status: "??".to_string(),
                    is_staged: false,
                    kind,
                    rows,
                    unified_rows,
                    max_col_chars,
                    max_unified_chars,
                    additions: 0,
                    deletions: 0,
                };
            }

            let rows: Vec<SideBySideRow> = file
                .content
                .lines()
                .enumerate()
                .map(|(idx, text)| SideBySideRow {
                    left_num: None,
                    left_text: String::new(),
                    left_type: RowType::Empty,
                    left_parts: None,
                    right_num: Some(idx + 1),
                    right_text: text.to_string(),
                    right_type: RowType::Add,
                    right_parts: None,
                })
                .collect();

            finalize_file_diff(FileDiff {
                file_path: file.path.clone(),
                status: "??".to_string(),
                is_staged: false,
                kind: FileDiffKind::Text,
                rows,
                unified_rows: Vec::new(),
                max_col_chars: 0,
                max_unified_chars: 0,
                additions: 0,
                deletions: 0,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_side_by_side_with_inline_and_max_col_chars() {
        let raw = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,2 +1,2 @@
 fn hello() {
-    let x = 1;
+    let x = 42000;
";
        let mut status = HashMap::new();
        status.insert("src/lib.rs".to_string(), "M".to_string());

        let diffs = parse_side_by_side_diff(raw, &status, false);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].status, "M");
        assert!(!diffs[0].is_staged);
        assert_eq!(diffs[0].additions, 1);
        assert_eq!(diffs[0].deletions, 1);
        assert_eq!(diffs[0].max_col_chars, "    let x = 42000;".chars().count());
        let mod_row = &diffs[0].rows[2];
        assert!(mod_row.left_parts.is_some());
        assert!(mod_row.right_parts.is_some());
        assert_eq!(diffs[0].unified_rows.len(), 4);
        assert_eq!(diffs[0].unified_rows[2].row_type, RowType::Del);
        assert_eq!(diffs[0].unified_rows[3].row_type, RowType::Add);
        assert_eq!(diffs[0].count_text_matches("let x"), 2);
        assert_eq!(diffs[0].count_text_matches("42000"), 1);
    }

    #[test]
    fn unified_groups_multiple_deletions_before_additions() {
        let raw = "\
diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,3 @@
 keep
-old1
-old2
+new1
+new2
";
        let diffs = parse_side_by_side_diff(raw, &HashMap::new(), false);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].additions, 2);
        assert_eq!(diffs[0].deletions, 2);
        let types: Vec<RowType> = diffs[0].unified_rows.iter().map(|r| r.row_type).collect();
        assert_eq!(
            types,
            vec![
                RowType::Hunk,
                RowType::Ctx,
                RowType::Del,
                RowType::Del,
                RowType::Add,
                RowType::Add,
            ]
        );
    }

    #[test]
    fn untracked_handles_skipped_limit() {
        let files = vec![UntrackedFile {
            path: "extra.txt".to_string(),
            content: String::new(),
            too_large: false,
            is_binary: false,
            skipped_limit: true,
            read_error: None,
        }];
        let diffs = untracked_to_file_diffs(&files);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].status, "??");
        assert_eq!(diffs[0].additions, 0);
        assert_eq!(diffs[0].deletions, 0);
        assert!(diffs[0].rows[0].right_text.contains("Vista previa omitida"));
        assert!(diffs[0].max_col_chars > 0);
    }
}
