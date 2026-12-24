use std::collections::HashMap;
use std::mem::size_of;

use crate::git::UntrackedFile;
use crate::i18n::t;
use crate::syntax::{SyntaxLang, detect_language};

pub const NO_LINE: u32 = u32::MAX;
pub const MAX_INLINE_DIFF_BYTES: usize = 4096;
pub const MAX_AUTO_DIFF_LINES: usize = 12_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSegmentRef<'a> {
    pub text: &'a str,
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

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum DiffLoadState {
    #[default]
    NotLoaded,
    #[allow(dead_code)]
    Queued,
    Loading,
    Loaded,
    TooLarge,
    Binary,
    Empty,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct DiffFileMeta {
    pub file_path: String,
    #[allow(dead_code)]
    pub old_path: Option<String>,
    pub status: String,
    pub is_staged: bool,
    pub is_binary: bool,
    pub is_untracked: bool,
    pub is_conflicted: bool,
    pub additions: usize,
    pub deletions: usize,
    pub lang: SyntaxLang,
    pub estimated_lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanonicalLine {
    pub old_num: Option<u32>,
    pub new_num: Option<u32>,
    pub row_type: RowType,
    pub start: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SbsRowRef {
    pub left_idx: u32,
    pub right_idx: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct SideBySideRowView<'a> {
    pub left_num: Option<usize>,
    pub left_text: &'a str,
    pub left_type: RowType,
    pub right_num: Option<usize>,
    pub right_text: &'a str,
    pub right_type: RowType,
}

#[derive(Clone, Copy, Debug)]
pub struct UnifiedRowView<'a> {
    pub old_num: Option<usize>,
    pub new_num: Option<usize>,
    pub prefix: char,
    pub text: &'a str,
    pub row_type: RowType,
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

/// Canonical, zero-duplication representation of a parsed file diff.
/// Each line's text is stored exactly once in `arena`; context and hunk headers
/// are shared between side-by-side and unified views via compact `u32` indices.
#[derive(Clone, Debug)]
pub struct FileDiff {
    pub file_path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub is_staged: bool,
    pub kind: FileDiffKind,
    pub arena: String,
    pub lines: Vec<CanonicalLine>,
    pub sbs_rows: Vec<SbsRowRef>,
    pub max_col_chars: usize,
    pub max_unified_chars: usize,
    pub additions: usize,
    pub deletions: usize,
}

impl FileDiff {
    pub fn empty(file_path: String, status: String, is_staged: bool) -> Self {
        Self {
            file_path,
            old_path: None,
            status,
            is_staged,
            kind: FileDiffKind::Text,
            arena: String::new(),
            lines: Vec::new(),
            sbs_rows: Vec::new(),
            max_col_chars: 0,
            max_unified_chars: 0,
            additions: 0,
            deletions: 0,
        }
    }

    pub fn from_single_message(
        file_path: String,
        status: String,
        is_staged: bool,
        kind: FileDiffKind,
        message: &str,
        row_type: RowType,
        right_num: Option<usize>,
    ) -> Self {
        let mut diff = Self::empty(file_path, status, is_staged);
        diff.kind = kind;
        let idx = diff.push_line(None, right_num, row_type, message);
        let row = match row_type {
            RowType::Hunk | RowType::Ctx => SbsRowRef {
                left_idx: idx,
                right_idx: idx,
            },
            RowType::Add => SbsRowRef {
                left_idx: NO_LINE,
                right_idx: idx,
            },
            RowType::Del => SbsRowRef {
                left_idx: idx,
                right_idx: NO_LINE,
            },
            RowType::Empty => SbsRowRef {
                left_idx: NO_LINE,
                right_idx: NO_LINE,
            },
        };
        diff.sbs_rows.push(row);
        diff.finalize();
        diff
    }

    pub fn push_line(
        &mut self,
        old_num: Option<usize>,
        new_num: Option<usize>,
        row_type: RowType,
        text: &str,
    ) -> u32 {
        let start = self.arena.len();
        let len = text.len();
        let idx = self.lines.len();
        // Saturating guard keeps 32-bit offsets valid even on pathological inputs.
        if start <= u32::MAX as usize && len <= u32::MAX as usize && idx < NO_LINE as usize {
            self.arena.push_str(text);
            self.lines.push(CanonicalLine {
                old_num: old_num.and_then(|n| u32::try_from(n).ok()),
                new_num: new_num.and_then(|n| u32::try_from(n).ok()),
                row_type,
                start: start as u32,
                len: len as u32,
            });
            idx as u32
        } else {
            NO_LINE
        }
    }

    pub fn finalize(&mut self) {
        let mut max_chars = 0usize;
        let mut additions = 0usize;
        let mut deletions = 0usize;
        for line in &self.lines {
            match line.row_type {
                RowType::Add => additions += 1,
                RowType::Del => deletions += 1,
                RowType::Hunk | RowType::Ctx | RowType::Empty => {}
            }
            let txt = self.slice_line(line);
            max_chars = max_chars.max(txt.chars().count());
        }
        self.max_col_chars = max_chars;
        self.max_unified_chars = max_chars;
        self.additions = additions;
        self.deletions = deletions;
        self.arena.shrink_to_fit();
        self.lines.shrink_to_fit();
        self.sbs_rows.shrink_to_fit();
    }

    #[inline]
    pub fn slice_line(&self, line: &CanonicalLine) -> &str {
        let start = line.start as usize;
        let end = start.saturating_add(line.len as usize);
        self.arena.get(start..end).unwrap_or("")
    }

    #[inline]
    pub fn sbs_len(&self) -> usize {
        self.sbs_rows.len()
    }

    #[inline]
    pub fn unified_len(&self) -> usize {
        self.lines.len()
    }

    #[inline]
    pub fn sbs_row(&self, idx: usize) -> SideBySideRowView<'_> {
        let r = self.sbs_rows[idx];
        let (left_num, left_text, left_type) = if r.left_idx == NO_LINE {
            (None, "", RowType::Empty)
        } else {
            let l = &self.lines[r.left_idx as usize];
            let lnum = if l.row_type == RowType::Hunk {
                None
            } else {
                l.old_num.map(|n| n as usize)
            };
            (lnum, self.slice_line(l), l.row_type)
        };
        let (right_num, right_text, right_type) = if r.right_idx == NO_LINE {
            (None, "", RowType::Empty)
        } else {
            let l = &self.lines[r.right_idx as usize];
            let rnum = if l.row_type == RowType::Hunk {
                None
            } else {
                l.new_num.map(|n| n as usize)
            };
            (rnum, self.slice_line(l), l.row_type)
        };
        SideBySideRowView {
            left_num,
            left_text,
            left_type,
            right_num,
            right_text,
            right_type,
        }
    }

    #[inline]
    pub fn unified_row(&self, idx: usize) -> UnifiedRowView<'_> {
        let l = &self.lines[idx];
        let prefix = match l.row_type {
            RowType::Add => '+',
            RowType::Del => '-',
            RowType::Ctx | RowType::Hunk | RowType::Empty => ' ',
        };
        UnifiedRowView {
            old_num: l.old_num.map(|n| n as usize),
            new_num: l.new_num.map(|n| n as usize),
            prefix,
            text: self.slice_line(l),
            row_type: l.row_type,
        }
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        let err_bytes = match &self.kind {
            FileDiffKind::Error(s) => s.capacity(),
            _ => 0,
        };
        size_of::<Self>()
            + self.file_path.capacity()
            + self.status.capacity()
            + self.arena.capacity()
            + self.lines.capacity() * size_of::<CanonicalLine>()
            + self.sbs_rows.capacity() * size_of::<SbsRowRef>()
            + err_bytes
    }

    #[cfg(test)]
    pub fn count_text_matches(&self, query_lower: &str) -> usize {
        if query_lower.is_empty() {
            return 0;
        }
        (0..self.unified_len())
            .map(|i| {
                let row = self.unified_row(i);
                crate::features::search::engine::count_matches(row.text, query_lower, false, false)
            })
            .sum()
    }
}

pub fn build_meta_from_working_summary(summary: &crate::git::WorkingSummary) -> Vec<DiffFileMeta> {
    let mut metas = Vec::with_capacity(summary.files.len() + 8);
    let mut conflicts = Vec::new();
    let mut unstaged = Vec::new();
    let mut staged = Vec::new();

    for f in &summary.files {
        let lang = detect_language(&f.path);
        if f.is_conflicted() {
            conflicts.push(DiffFileMeta {
                file_path: f.path.clone(),
                old_path: f.old_path.clone(),
                status: f.status.clone(),
                is_staged: false,
                is_binary: false,
                is_untracked: false,
                is_conflicted: true,
                additions: 0,
                deletions: 0,
                lang,
                estimated_lines: 1,
            });
            continue;
        }
        if f.index_status == '?' && f.worktree_status == '?' {
            unstaged.push(DiffFileMeta {
                file_path: f.path.clone(),
                old_path: None,
                status: "??".to_string(),
                is_staged: false,
                is_binary: false,
                is_untracked: true,
                is_conflicted: false,
                additions: 0,
                deletions: 0,
                lang,
                estimated_lines: 0,
            });
            continue;
        }
        if f.worktree_status != ' ' && f.worktree_status != '!' {
            let st = summary.unstaged_stats.get(&f.path);
            let additions = st.and_then(|s| s.additions).unwrap_or(0);
            let deletions = st.and_then(|s| s.deletions).unwrap_or(0);
            let is_binary = st.is_some_and(|s| s.is_binary);
            let unstaged_old_path = if f.worktree_status == 'R' || f.worktree_status == 'C' {
                f.old_path.clone()
            } else {
                None
            };
            unstaged.push(DiffFileMeta {
                file_path: f.path.clone(),
                old_path: unstaged_old_path,
                status: f.unstaged_status_label(),
                is_staged: false,
                is_binary,
                is_untracked: false,
                is_conflicted: false,
                additions,
                deletions,
                lang,
                estimated_lines: additions.saturating_add(deletions),
            });
        }
        if f.is_staged() {
            let st = summary.staged_stats.get(&f.path);
            let additions = st.and_then(|s| s.additions).unwrap_or(0);
            let deletions = st.and_then(|s| s.deletions).unwrap_or(0);
            let is_binary = st.is_some_and(|s| s.is_binary);
            let staged_old_path = if f.index_status == 'R' || f.index_status == 'C' {
                f.old_path.clone()
            } else {
                None
            };
            staged.push(DiffFileMeta {
                file_path: f.path.clone(),
                old_path: staged_old_path,
                status: f.staged_status_label(),
                is_staged: true,
                is_binary,
                is_untracked: false,
                is_conflicted: false,
                additions,
                deletions,
                lang,
                estimated_lines: additions.saturating_add(deletions),
            });
        }
    }

    metas.extend(conflicts);
    metas.extend(unstaged);
    metas.extend(staged);
    metas
}

/// Zero-copy token slice splitter for on-demand inline diff highlighting.
fn tokenize_slices(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some((start, c)) = iter.next() {
        let mut end = start + c.len_utf8();
        if c.is_alphanumeric() || c == '_' {
            while let Some(&(ni, nc)) = iter.peek() {
                if nc.is_alphanumeric() || nc == '_' {
                    end = ni + nc.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
        } else if c.is_whitespace() {
            while let Some(&(ni, nc)) = iter.peek() {
                if nc.is_whitespace() {
                    end = ni + nc.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
        } else {
            while let Some(&(ni, nc)) = iter.peek() {
                if !nc.is_alphanumeric() && nc != '_' && !nc.is_whitespace() {
                    end = ni + nc.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
        }
        tokens.push(&text[start..end]);
    }
    tokens
}

/// Computes inline changed segments on demand without allocating per-token `String`s.
/// Skips extreme lines (> `MAX_INLINE_DIFF_BYTES`) safely to keep UI responsive.
pub fn compute_inline_segments_borrowed<'a>(
    left: &'a str,
    right: &'a str,
) -> (Vec<DiffSegmentRef<'a>>, Vec<DiffSegmentRef<'a>>) {
    if left.len() > MAX_INLINE_DIFF_BYTES || right.len() > MAX_INLINE_DIFF_BYTES {
        return (
            vec![DiffSegmentRef {
                text: left,
                changed: false,
            }],
            vec![DiffSegmentRef {
                text: right,
                changed: false,
            }],
        );
    }

    let a = tokenize_slices(left);
    let b = tokenize_slices(right);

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

    let build_parts =
        |src: &'a str, tokens: &[&'a str], end_idx: isize| -> Vec<DiffSegmentRef<'a>> {
            let end_pos = if end_idx + 1 >= start as isize {
                (end_idx + 1) as usize
            } else {
                start
            };
            let prefix_len: usize = tokens[..start].iter().map(|s| s.len()).sum();
            let mid_len: usize = tokens[start..end_pos].iter().map(|s| s.len()).sum();
            let mut parts = Vec::with_capacity(3);
            if prefix_len > 0 {
                parts.push(DiffSegmentRef {
                    text: &src[..prefix_len],
                    changed: false,
                });
            }
            if mid_len > 0 {
                parts.push(DiffSegmentRef {
                    text: &src[prefix_len..prefix_len + mid_len],
                    changed: true,
                });
            }
            if prefix_len + mid_len < src.len() {
                parts.push(DiffSegmentRef {
                    text: &src[prefix_len + mid_len..],
                    changed: false,
                });
            }
            if parts.is_empty() {
                parts.push(DiffSegmentRef {
                    text: "",
                    changed: false,
                });
            }
            parts
        };

    (build_parts(left, &a, end_a), build_parts(right, &b, end_b))
}

/// Decodes a Git C-quoted path (`"..."` with `\"`, `\\`, `\t`, `\n`, `\r`, `\a`, `\b`, `\f`,
/// `\v`, and 3-digit octal UTF-8 escapes `\ooo`) or returns unquoted paths unchanged.
pub(crate) fn unescape_git_c_path(raw: &str) -> String {
    let trimmed = raw.trim_end_matches('\r');
    if !(trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"')) {
        return trimmed.to_string();
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            match next {
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                }
                b'"' => {
                    out.push(b'"');
                    i += 2;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                }
                b'a' => {
                    out.push(0x07);
                    i += 2;
                }
                b'b' => {
                    out.push(0x08);
                    i += 2;
                }
                b'f' => {
                    out.push(0x0c);
                    i += 2;
                }
                b'v' => {
                    out.push(0x0b);
                    i += 2;
                }
                b'0'..=b'7'
                    if i + 3 < bytes.len()
                        && matches!(bytes[i + 2], b'0'..=b'7')
                        && matches!(bytes[i + 3], b'0'..=b'7') =>
                {
                    let val = ((next - b'0') as u16) * 64
                        + ((bytes[i + 2] - b'0') as u16) * 8
                        + ((bytes[i + 3] - b'0') as u16);
                    out.push((val & 0xFF) as u8);
                    i += 4;
                }
                _ => {
                    out.push(next);
                    i += 2;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn parse_one_git_token(s: &str) -> (&str, &str) {
    if let Some(after_open) = s.strip_prefix('"') {
        let bytes = after_open.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                let end = 1 + i + 1;
                return (&s[..end], &s[end..]);
            }
            i += 1;
        }
        (s, "")
    } else if let Some(sp) = s.find(' ') {
        (&s[..sp], &s[sp..])
    } else {
        (s, "")
    }
}

fn strip_ab_prefix(path: &str, expected: char) -> String {
    let prefix = if expected == 'a' { "a/" } else { "b/" };
    path.strip_prefix(prefix).unwrap_or(path).to_string()
}

/// Parses the remainder of a `diff --git <old> <new>` header line into `(old_path, new_path)`,
/// handling C-quoted paths, mixed quoted/unquoted paths, spaces, Unicode, and paths containing
/// `" b/"`.
pub(crate) fn parse_diff_git_header_paths(rest: &str) -> (String, String) {
    let trimmed = rest.trim_end_matches('\r');
    if trimmed.starts_with('"') {
        let (tok1, after1) = parse_one_git_token(trimmed);
        let after1 = after1.trim_start_matches(' ');
        let (tok2, _) = if after1.starts_with('"') {
            parse_one_git_token(after1)
        } else {
            (after1, "")
        };
        let old_p = strip_ab_prefix(&unescape_git_c_path(tok1), 'a');
        let new_p = strip_ab_prefix(&unescape_git_c_path(tok2), 'b');
        return (old_p, new_p);
    }

    // Fast exact match for identical unquoted paths: `a/<P> b/<P>` even if `<P>` contains ` b/`.
    if trimmed.len() >= 5 && trimmed.len() % 2 == 1 {
        let mid = trimmed.len() / 2;
        if trimmed.is_char_boundary(mid)
            && trimmed.as_bytes()[mid] == b' '
            && let Some(left) = trimmed[..mid].strip_prefix("a/")
            && let Some(right) = trimmed[mid + 1..].strip_prefix("b/")
            && left == right
        {
            return (left.to_string(), right.to_string());
        }
    }

    // Mixed unquoted old path + quoted new path: `a/<old> "b/<new>"`
    if let Some((left, right)) = trimmed.rsplit_once(" \"b/")
        && let Some(old_raw) = left.strip_prefix("a/")
    {
        let quoted_new = format!("\"b/{right}");
        let (tok2, _) = parse_one_git_token(&quoted_new);
        return (
            old_raw.to_string(),
            strip_ab_prefix(&unescape_git_c_path(tok2), 'b'),
        );
    }

    if let Some(after_a) = trimmed.strip_prefix("a/")
        && let Some((old_raw, new_raw)) = after_a.rsplit_once(" b/")
        && !new_raw.is_empty()
    {
        return (old_raw.to_string(), new_raw.to_string());
    }

    if let Some((old_raw, new_raw)) = trimmed.rsplit_once(" b/") {
        return (
            strip_ab_prefix(&unescape_git_c_path(old_raw), 'a'),
            unescape_git_c_path(new_raw),
        );
    }

    let fallback = unescape_git_c_path(trimmed);
    (fallback.clone(), fallback)
}

/// Parses a `--- ` or `+++ ` unified diff header line, handling C-quoted paths, trailing `\t`
/// appended by Git for filenames with spaces, and `/dev/null`.
pub(crate) fn parse_diff_file_header_path(line: &str, prefix: &str) -> Option<String> {
    let rest = line.strip_prefix(prefix)?.trim_end_matches('\r');
    let unescaped = if rest.starts_with('"') {
        let (quoted, _) = parse_one_git_token(rest);
        unescape_git_c_path(quoted)
    } else {
        rest.trim_end_matches('\t').to_string()
    };
    if unescaped.is_empty() || unescaped == "/dev/null" {
        return None;
    }
    let expected = if prefix.starts_with('+') { 'b' } else { 'a' };
    Some(strip_ab_prefix(&unescaped, expected))
}

fn finalize_parsed_file_diff(mut diff: FileDiff) -> FileDiff {
    if diff.lines.is_empty()
        && diff.kind == FileDiffKind::Text
        && (diff.status == "R" || diff.status == "C" || diff.old_path.is_some())
    {
        let old = diff.old_path.as_deref().unwrap_or("");
        let msg = if diff.status == "C" {
            format!(
                "[{}]: {old} → {}",
                t(
                    "Copiado sin cambios de contenido",
                    "Copied without content changes"
                ),
                diff.file_path
            )
        } else {
            format!(
                "[{}]: {old} → {}",
                t(
                    "Renombrado sin cambios de contenido",
                    "Renamed without content changes"
                ),
                diff.file_path
            )
        };
        let idx = diff.push_line(None, None, RowType::Hunk, &msg);
        if idx != NO_LINE {
            diff.sbs_rows.push(SbsRowRef {
                left_idx: idx,
                right_idx: idx,
            });
        }
    }
    diff.finalize();
    diff
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HunkRange {
    pub(crate) old_start: usize,
    pub(crate) old_count: usize,
    pub(crate) new_start: usize,
    pub(crate) new_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffParseSection {
    FileHeader,
    InHunk {
        old_remaining: usize,
        new_remaining: usize,
    },
    BetweenHunks,
}

impl DiffParseSection {
    pub(crate) fn from_hunk_range(range: HunkRange) -> Self {
        if range.old_count == 0 && range.new_count == 0 {
            Self::BetweenHunks
        } else {
            Self::InHunk {
                old_remaining: range.old_count,
                new_remaining: range.new_count,
            }
        }
    }
}

fn parse_hunk_span(part: &str) -> Option<(usize, usize)> {
    match part.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((part.parse().ok()?, 1)),
    }
}

pub(crate) fn parse_hunk_range(line: &str) -> Option<HunkRange> {
    let rest = line.strip_prefix("@@ -")?;
    let mut parts = rest.split_whitespace();
    let left_part = parts.next()?;
    let right_part = parts.next()?.strip_prefix('+')?;
    let (old_start, old_count) = parse_hunk_span(left_part)?;
    let (new_start, new_count) = parse_hunk_span(right_part)?;
    Some(HunkRange {
        old_start,
        old_count,
        new_start,
        new_count,
    })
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
    let mut section = DiffParseSection::FileHeader;
    let mut left_line = 0usize;
    let mut right_line = 0usize;
    let mut pending_del_indices: Vec<u32> = Vec::new();
    let mut pending_add_indices: Vec<u32> = Vec::new();

    let flush_pending = |current: &mut Option<FileDiff>,
                         pending_dels: &mut Vec<u32>,
                         pending_adds: &mut Vec<u32>| {
        let Some(cur) = current.as_mut() else {
            return;
        };
        let count = pending_dels.len().max(pending_adds.len());
        for i in 0..count {
            cur.sbs_rows.push(SbsRowRef {
                left_idx: pending_dels.get(i).copied().unwrap_or(NO_LINE),
                right_idx: pending_adds.get(i).copied().unwrap_or(NO_LINE),
            });
        }
        pending_dels.clear();
        pending_adds.clear();
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_pending(
                &mut current,
                &mut pending_del_indices,
                &mut pending_add_indices,
            );
            if let Some(prev) = current.take() {
                files.push(finalize_parsed_file_diff(prev));
            }
            let (old_path, new_path) = parse_diff_git_header_paths(rest);
            let status = status_by_path
                .get(&new_path)
                .cloned()
                .unwrap_or_else(|| "M".to_string());
            let mut diff = FileDiff::empty(new_path, status, is_staged);
            if old_path != diff.file_path {
                diff.old_path = Some(old_path);
            }
            current = Some(diff);
            section = DiffParseSection::FileHeader;
            left_line = 0;
            right_line = 0;
            continue;
        }

        let Some(cur) = current.as_mut() else {
            continue;
        };

        match section {
            DiffParseSection::FileHeader => {
                if line.starts_with("Binary files ") && line.ends_with(" differ")
                    || line == "GIT binary patch"
                {
                    cur.kind = FileDiffKind::Binary;
                    if cur.lines.is_empty() {
                        let msg = t("[Archivo binario modificado]", "[Binary file changed]");
                        let idx = cur.push_line(None, None, RowType::Hunk, msg);
                        cur.sbs_rows.push(SbsRowRef {
                            left_idx: idx,
                            right_idx: idx,
                        });
                    }
                    continue;
                }

                if let Some(rf) = line.strip_prefix("rename from ") {
                    cur.old_path = Some(unescape_git_c_path(rf));
                    cur.status = status_by_path
                        .get(&cur.file_path)
                        .cloned()
                        .unwrap_or_else(|| "R".to_string());
                    continue;
                }
                if let Some(rt) = line.strip_prefix("rename to ") {
                    cur.file_path = unescape_git_c_path(rt);
                    cur.status = status_by_path
                        .get(&cur.file_path)
                        .cloned()
                        .unwrap_or_else(|| "R".to_string());
                    continue;
                }
                if let Some(cf) = line.strip_prefix("copy from ") {
                    cur.old_path = Some(unescape_git_c_path(cf));
                    cur.status = status_by_path
                        .get(&cur.file_path)
                        .cloned()
                        .unwrap_or_else(|| "C".to_string());
                    continue;
                }
                if let Some(ct) = line.strip_prefix("copy to ") {
                    cur.file_path = unescape_git_c_path(ct);
                    cur.status = status_by_path
                        .get(&cur.file_path)
                        .cloned()
                        .unwrap_or_else(|| "C".to_string());
                    continue;
                }

                if line.starts_with("+++ ") {
                    if let Some(plus_path) = parse_diff_file_header_path(line, "+++ ")
                        && plus_path != cur.file_path
                    {
                        cur.file_path = plus_path;
                        if let Some(st) = status_by_path.get(&cur.file_path) {
                            cur.status = st.clone();
                        }
                    }
                    continue;
                }
                if line.starts_with("--- ") {
                    if let Some(minus_path) = parse_diff_file_header_path(line, "--- ")
                        && minus_path != cur.file_path
                        && cur.old_path.is_none()
                    {
                        cur.old_path = Some(minus_path);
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
                if line.starts_with("@@")
                    && let Some(range) = parse_hunk_range(line)
                {
                    flush_pending(
                        &mut current,
                        &mut pending_del_indices,
                        &mut pending_add_indices,
                    );
                    left_line = range.old_start;
                    right_line = range.new_start;
                    section = DiffParseSection::from_hunk_range(range);
                    if let Some(cur) = current.as_mut() {
                        let idx = cur.push_line(None, None, RowType::Hunk, line);
                        cur.sbs_rows.push(SbsRowRef {
                            left_idx: idx,
                            right_idx: idx,
                        });
                    }
                }
            }
            DiffParseSection::BetweenHunks => {
                if line.starts_with("@@")
                    && let Some(range) = parse_hunk_range(line)
                {
                    flush_pending(
                        &mut current,
                        &mut pending_del_indices,
                        &mut pending_add_indices,
                    );
                    left_line = range.old_start;
                    right_line = range.new_start;
                    section = DiffParseSection::from_hunk_range(range);
                    if let Some(cur) = current.as_mut() {
                        let idx = cur.push_line(None, None, RowType::Hunk, line);
                        cur.sbs_rows.push(SbsRowRef {
                            left_idx: idx,
                            right_idx: idx,
                        });
                    }
                }
            }
            DiffParseSection::InHunk {
                mut old_remaining,
                mut new_remaining,
            } => {
                if line.starts_with("@@")
                    && let Some(range) = parse_hunk_range(line)
                {
                    flush_pending(
                        &mut current,
                        &mut pending_del_indices,
                        &mut pending_add_indices,
                    );
                    left_line = range.old_start;
                    right_line = range.new_start;
                    section = DiffParseSection::from_hunk_range(range);
                    if let Some(cur) = current.as_mut() {
                        let idx = cur.push_line(None, None, RowType::Hunk, line);
                        cur.sbs_rows.push(SbsRowRef {
                            left_idx: idx,
                            right_idx: idx,
                        });
                    }
                    continue;
                }
                if line.starts_with('\\') {
                    continue;
                }

                if let Some(stripped) = line.strip_prefix('-')
                    && old_remaining > 0
                {
                    let idx = cur.push_line(Some(left_line), None, RowType::Del, stripped);
                    if idx != NO_LINE {
                        pending_del_indices.push(idx);
                    }
                    left_line += 1;
                    old_remaining -= 1;
                } else if let Some(stripped) = line.strip_prefix('+')
                    && new_remaining > 0
                {
                    let idx = cur.push_line(None, Some(right_line), RowType::Add, stripped);
                    if idx != NO_LINE {
                        pending_add_indices.push(idx);
                    }
                    right_line += 1;
                    new_remaining -= 1;
                } else if let Some(stripped) = line.strip_prefix(' ')
                    && old_remaining > 0
                    && new_remaining > 0
                {
                    flush_pending(
                        &mut current,
                        &mut pending_del_indices,
                        &mut pending_add_indices,
                    );
                    if let Some(cur) = current.as_mut() {
                        let idx = cur.push_line(
                            Some(left_line),
                            Some(right_line),
                            RowType::Ctx,
                            stripped,
                        );
                        cur.sbs_rows.push(SbsRowRef {
                            left_idx: idx,
                            right_idx: idx,
                        });
                    }
                    left_line += 1;
                    right_line += 1;
                    old_remaining -= 1;
                    new_remaining -= 1;
                } else {
                    continue;
                }

                section = if old_remaining == 0 && new_remaining == 0 {
                    DiffParseSection::BetweenHunks
                } else {
                    DiffParseSection::InHunk {
                        old_remaining,
                        new_remaining,
                    }
                };
            }
        }
    }

    flush_pending(
        &mut current,
        &mut pending_del_indices,
        &mut pending_add_indices,
    );
    if let Some(last) = current.take() {
        files.push(finalize_parsed_file_diff(last));
    }

    files
}

pub fn untracked_to_file_diff(file: &UntrackedFile) -> FileDiff {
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
        let mut d = FileDiff::from_single_message(
            file.path.clone(),
            "??".to_string(),
            false,
            kind,
            &msg,
            RowType::Add,
            Some(1),
        );
        d.additions = 0;
        d.deletions = 0;
        return d;
    }

    let mut diff = FileDiff::empty(file.path.clone(), "??".to_string(), false);
    diff.arena.reserve(file.content.len());
    for (idx, text) in file.content.lines().enumerate() {
        let line_idx = diff.push_line(None, Some(idx + 1), RowType::Add, text);
        if line_idx != NO_LINE {
            diff.sbs_rows.push(SbsRowRef {
                left_idx: NO_LINE,
                right_idx: line_idx,
            });
        }
    }
    diff.finalize();
    diff
}

#[cfg(test)]
pub fn untracked_to_file_diffs(untracked: &[UntrackedFile]) -> Vec<FileDiff> {
    untracked.iter().map(untracked_to_file_diff).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_side_by_side_with_canonical_arena_and_inline_segments() {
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
        let mod_row = diffs[0].sbs_row(2);
        let (lp, rp) = compute_inline_segments_borrowed(mod_row.left_text, mod_row.right_text);
        assert!(lp.iter().any(|s| s.changed && s.text == "1"));
        assert!(rp.iter().any(|s| s.changed && s.text == "42000"));
        assert_eq!(diffs[0].unified_len(), 4);
        assert_eq!(diffs[0].unified_row(2).row_type, RowType::Del);
        assert_eq!(diffs[0].unified_row(3).row_type, RowType::Add);
        assert_eq!(diffs[0].count_text_matches("let x"), 2);
        assert_eq!(diffs[0].count_text_matches("42000"), 1);
    }

    #[test]
    fn unified_groups_multiple_deletions_before_additions() {
        let raw = "\
diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ a/a.txt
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
        let types: Vec<RowType> = (0..diffs[0].unified_len())
            .map(|i| diffs[0].unified_row(i).row_type)
            .collect();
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
        assert!(
            diffs[0]
                .sbs_row(0)
                .right_text
                .contains("Vista previa omitida")
        );
        assert!(diffs[0].max_col_chars > 0);
    }

    #[test]
    fn inline_diff_skips_extreme_lines_safely() {
        let left = "a".repeat(MAX_INLINE_DIFF_BYTES + 10);
        let right = "b".repeat(MAX_INLINE_DIFF_BYTES + 10);
        let (lp, rp) = compute_inline_segments_borrowed(&left, &right);
        assert_eq!(lp.len(), 1);
        assert!(!lp[0].changed);
        assert_eq!(rp.len(), 1);
        assert!(!rp[0].changed);
    }

    #[test]
    fn hunk_range_and_first_line_header_like_content() {
        assert_eq!(
            parse_hunk_range("@@ -1 +1 @@"),
            Some(HunkRange {
                old_start: 1,
                old_count: 1,
                new_start: 1,
                new_count: 1,
            })
        );
        assert_eq!(
            parse_hunk_range("@@ -0,0 +1,2 @@"),
            Some(HunkRange {
                old_start: 0,
                old_count: 0,
                new_start: 1,
                new_count: 2,
            })
        );
        assert_eq!(
            parse_hunk_range("@@ -1,2 +0,0 @@"),
            Some(HunkRange {
                old_start: 1,
                old_count: 2,
                new_start: 0,
                new_count: 0,
            })
        );

        let raw = "\
diff --git a/sql/sample.sql b/sql/sample.sql
index 1111111..2222222 100644
--- a/sql/sample.sql
+++ b/sql/sample.sql
@@ -1,2 +1,2 @@
--- first deleted comment
+++ first added marker
 keep
";
        let diffs = parse_side_by_side_diff(raw, &HashMap::new(), false);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].file_path, "sql/sample.sql");
        assert_eq!(diffs[0].old_path, None);
        assert_eq!(diffs[0].additions, 1);
        assert_eq!(diffs[0].deletions, 1);
        let del = diffs[0].unified_row(1);
        assert_eq!(del.row_type, RowType::Del);
        assert_eq!(del.old_num, Some(1));
        assert_eq!(del.text, "-- first deleted comment");
        let add = diffs[0].unified_row(2);
        assert_eq!(add.row_type, RowType::Add);
        assert_eq!(add.new_num, Some(1));
        assert_eq!(add.text, "++ first added marker");
    }
}
