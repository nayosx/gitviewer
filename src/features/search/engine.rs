use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

#[cfg(test)]
use crate::features::changes::parser::FileDiff;
use crate::features::changes::parser::{
    DiffParseSection, RowType, parse_diff_file_header_path, parse_diff_git_header_paths,
    parse_hunk_range, unescape_git_c_path,
};
use crate::git::executor::{CancelToken, GitCommandSpec, GitError, GitExecutor, GitOpKind};
use crate::git::paths::{PathSecurityError, resolve_existing_repo_file};
use crate::i18n;

pub const MAX_SEARCH_RESULTS: usize = 500;
pub const MAX_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
pub const SEARCH_MAX_STREAM_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_UNTRACKED_SEARCH_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STORED_MATCH_LINE_CHARS: usize = 1024;
const BINARY_SNIFF_BYTES: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilePreviewContent {
    Lines {
        lines: Vec<String>,
        truncated_bytes: bool,
    },
    Binary {
        byte_len: u64,
    },
    Missing,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct FilePreviewData {
    pub repo_path: String,
    pub rel_path: String,
    pub content: FilePreviewContent,
}

impl FilePreviewData {
    pub fn estimated_heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let content_bytes = match &self.content {
            FilePreviewContent::Lines { lines, .. } => {
                lines.capacity() * size_of::<String>()
                    + lines.iter().map(|s| s.capacity()).sum::<usize>()
            }
            FilePreviewContent::Binary { .. } | FilePreviewContent::Missing => 0,
            FilePreviewContent::Error(e) => e.capacity(),
        };
        size_of::<Self>() + self.repo_path.capacity() + self.rel_path.capacity() + content_bytes
    }
}

/// Safely loads a read-only file preview up to `MAX_PREVIEW_BYTES`, preventing path traversal and binary dumps.
pub fn load_file_preview(repo_path: &str, rel_path: &str) -> FilePreviewData {
    let make_res = |content: FilePreviewContent| FilePreviewData {
        repo_path: repo_path.to_string(),
        rel_path: rel_path.to_string(),
        content,
    };

    let canon_full = match resolve_existing_repo_file(repo_path, rel_path) {
        Ok(p) => p,
        Err(PathSecurityError::NotFound) => return make_res(FilePreviewContent::Missing),
        Err(err) => return make_res(FilePreviewContent::Error(err.to_string())),
    };

    let file = match File::open(&canon_full) {
        Ok(f) => f,
        Err(e) => return make_res(FilePreviewContent::Error(e.to_string())),
    };
    let byte_len = file.metadata().map(|m| m.len()).unwrap_or(0);

    let mut buf = Vec::with_capacity(byte_len.min(MAX_PREVIEW_BYTES as u64) as usize + 1);
    if let Err(e) = file
        .take((MAX_PREVIEW_BYTES + 1) as u64)
        .read_to_end(&mut buf)
    {
        return make_res(FilePreviewContent::Error(e.to_string()));
    }

    let sniff_len = buf.len().min(BINARY_SNIFF_BYTES);
    if buf[..sniff_len].contains(&0u8) {
        return make_res(FilePreviewContent::Binary { byte_len });
    }

    let truncated_bytes = buf.len() > MAX_PREVIEW_BYTES;
    if truncated_bytes {
        buf.truncate(MAX_PREVIEW_BYTES);
    }

    let text = String::from_utf8_lossy(&buf);
    let lines = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();

    make_res(FilePreviewContent::Lines {
        lines,
        truncated_bytes,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SearchScope {
    #[default]
    DiffOnly,
    WholeRepo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum DiffLineFilter {
    #[default]
    All,
    AddedOnly,
    DeletedOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SearchOptions {
    pub scope: SearchScope,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub diff_line_filter: DiffLineFilter,
    pub exclude_patterns: String,
    pub exclude_enabled: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            scope: SearchScope::DiffOnly,
            case_sensitive: false,
            whole_word: false,
            diff_line_filter: DiffLineFilter::All,
            exclude_patterns: String::new(),
            exclude_enabled: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlobToken {
    Literal(char),
    AnyNonSlash,
    StarNonSlash,
    DoubleStar,
    DoubleStarSlash,
}

fn compile_glob_tokens(pattern: &str) -> Vec<GlobToken> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    while i + 1 < chars.len() && chars[i + 1] == '*' {
                        i += 1;
                    }
                    if i + 1 < chars.len() && chars[i + 1] == '/' {
                        tokens.push(GlobToken::DoubleStarSlash);
                        i += 2;
                    } else {
                        tokens.push(GlobToken::DoubleStar);
                        i += 1;
                    }
                } else {
                    tokens.push(GlobToken::StarNonSlash);
                    i += 1;
                }
            }
            '?' => {
                tokens.push(GlobToken::AnyNonSlash);
                i += 1;
            }
            ch => {
                tokens.push(GlobToken::Literal(ch));
                i += 1;
            }
        }
    }
    tokens
}

/// Iterative O(P * T) glob matcher supporting `*`, `?`, `**`, and `**/`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let tokens = compile_glob_tokens(pattern);
    let t: Vec<char> = text.chars().collect();
    let pn = tokens.len();
    let tn = t.len();

    let mut dp = vec![vec![false; tn + 1]; pn + 1];
    dp[0][0] = true;

    for pi in 0..pn {
        let tok = tokens[pi];
        for ti in 0..=tn {
            if !dp[pi][ti] {
                continue;
            }
            match tok {
                GlobToken::DoubleStarSlash => {
                    dp[pi + 1][ti] = true;
                    for (k, &ch) in t.iter().enumerate().skip(ti) {
                        if ch == '/' {
                            dp[pi + 1][k + 1] = true;
                        }
                    }
                }
                GlobToken::DoubleStar => {
                    dp[pi + 1][ti] = true;
                    if ti < tn {
                        dp[pi][ti + 1] = true;
                    }
                }
                GlobToken::StarNonSlash => {
                    dp[pi + 1][ti] = true;
                    if ti < tn && t[ti] != '/' {
                        dp[pi][ti + 1] = true;
                    }
                }
                GlobToken::AnyNonSlash => {
                    if ti < tn && t[ti] != '/' {
                        dp[pi + 1][ti + 1] = true;
                    }
                }
                GlobToken::Literal(ch) => {
                    if ti < tn && t[ti] == ch {
                        dp[pi + 1][ti + 1] = true;
                    }
                }
            }
        }
    }

    dp[pn][tn]
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExcludeRule {
    DirSegment(String),
    DirSubpath { dir: String, anchored: bool },
    GlobPath(Vec<String>),
    GlobName(String),
    PathFragment { path: String, anchored: bool },
    Extension(String),
    DottedSuffix(String),
    SmartKeyword(String),
}

#[derive(Clone, Debug, Default)]
pub struct ExcludeMatcher {
    rules: Vec<ExcludeRule>,
}

fn normalize_rel_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    s.trim_start_matches('/').to_string()
}

fn extract_smart_tokens(original_path: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = original_path.chars().collect();

    for (idx, &ch) in chars.iter().enumerate() {
        if matches!(ch, '/' | '\\' | '.' | '-' | '_' | ' ') {
            if !cur.is_empty() {
                tokens.push(cur.to_lowercase());
                cur.clear();
            }
            continue;
        }

        if !cur.is_empty() {
            let prev = chars[idx - 1];
            let next = chars.get(idx + 1).copied();
            let is_lower_or_digit_to_upper =
                (prev.is_lowercase() || prev.is_numeric()) && ch.is_uppercase();
            let is_acronym_end =
                prev.is_uppercase() && ch.is_uppercase() && next.is_some_and(char::is_lowercase);
            if is_lower_or_digit_to_upper || is_acronym_end {
                tokens.push(cur.to_lowercase());
                cur.clear();
            }
        }
        cur.push(ch);
    }

    if !cur.is_empty() {
        tokens.push(cur.to_lowercase());
    }
    tokens
}

impl ExcludeMatcher {
    pub fn compile(raw: &str) -> Self {
        let mut rules = Vec::new();
        for piece in raw.split([',', ';', '\n']) {
            let normalized = piece.trim().replace('\\', "/").to_lowercase();
            if normalized.is_empty() {
                continue;
            }

            if let Some(dir_raw) = normalized.strip_suffix('/') {
                let mut d = dir_raw;
                while let Some(rest) = d.strip_prefix("./") {
                    d = rest;
                }
                let anchored = d.starts_with('/');
                let d = d.trim_matches('/');
                if d.is_empty() {
                    continue;
                }
                if d.contains('*') || d.contains('?') {
                    let pats = if anchored {
                        vec![format!("{d}/**")]
                    } else {
                        vec![format!("{d}/**"), format!("**/{d}/**")]
                    };
                    rules.push(ExcludeRule::GlobPath(pats));
                } else if d.contains('/') {
                    rules.push(ExcludeRule::DirSubpath {
                        dir: d.to_string(),
                        anchored,
                    });
                } else {
                    rules.push(ExcludeRule::DirSegment(d.to_string()));
                }
                continue;
            }

            let mut pat = normalized.as_str();
            while let Some(rest) = pat.strip_prefix("./") {
                pat = rest;
            }
            if pat.is_empty() {
                continue;
            }

            if pat.contains('*') || pat.contains('?') {
                if pat.contains('/') {
                    let anchored = pat.starts_with('/');
                    let cleaned = pat.trim_start_matches('/');
                    if cleaned.is_empty() {
                        continue;
                    }
                    let pats = if anchored {
                        vec![cleaned.to_string()]
                    } else {
                        vec![cleaned.to_string(), format!("**/{cleaned}")]
                    };
                    rules.push(ExcludeRule::GlobPath(pats));
                } else {
                    rules.push(ExcludeRule::GlobName(pat.to_string()));
                }
                continue;
            }

            if pat.contains('/') {
                let anchored = pat.starts_with('/');
                let cleaned = pat.trim_matches('/');
                if cleaned.is_empty() {
                    continue;
                }
                rules.push(ExcludeRule::PathFragment {
                    path: cleaned.to_string(),
                    anchored,
                });
                continue;
            }

            if pat.starts_with('.') {
                rules.push(ExcludeRule::Extension(pat.to_string()));
            } else if pat.contains('.') {
                rules.push(ExcludeRule::DottedSuffix(pat.to_string()));
            } else {
                rules.push(ExcludeRule::SmartKeyword(pat.to_string()));
            }
        }
        Self { rules }
    }

    pub fn from_options(options: &SearchOptions) -> Self {
        if !options.exclude_enabled {
            return Self::default();
        }
        Self::compile(&options.exclude_patterns)
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn is_excluded(&self, rel_path: &str) -> bool {
        if self.rules.is_empty() {
            return false;
        }
        let norm_orig = normalize_rel_path(rel_path);
        if norm_orig.is_empty() {
            return false;
        }
        let path_lower = norm_orig.to_lowercase();
        let file_name = path_lower.rsplit('/').next().unwrap_or(path_lower.as_str());
        let mut smart_tokens: Option<Vec<String>> = None;

        for rule in &self.rules {
            let matched = match rule {
                ExcludeRule::DirSegment(dir) => {
                    if let Some((parent, _)) = path_lower.rsplit_once('/') {
                        parent.split('/').any(|seg| seg == dir)
                    } else {
                        false
                    }
                }
                ExcludeRule::DirSubpath { dir, anchored } => {
                    let prefix = format!("{dir}/");
                    path_lower.starts_with(&prefix)
                        || (!anchored && path_lower.contains(&format!("/{dir}/")))
                }
                ExcludeRule::GlobPath(pats) => pats.iter().any(|p| glob_match(p, &path_lower)),
                ExcludeRule::GlobName(pat) => glob_match(pat, file_name),
                ExcludeRule::PathFragment { path, anchored } => {
                    if *anchored {
                        path_lower == *path || path_lower.starts_with(&format!("{path}/"))
                    } else {
                        path_lower == *path
                            || path_lower.starts_with(&format!("{path}/"))
                            || path_lower.contains(&format!("/{path}/"))
                            || path_lower.ends_with(&format!("/{path}"))
                    }
                }
                ExcludeRule::Extension(ext) => file_name.ends_with(ext),
                ExcludeRule::DottedSuffix(sfx) => {
                    file_name == *sfx
                        || file_name.ends_with(&format!(".{sfx}"))
                        || file_name.ends_with(&format!("_{sfx}"))
                        || file_name.ends_with(&format!("-{sfx}"))
                }
                ExcludeRule::SmartKeyword(kw) => {
                    if file_name == *kw {
                        true
                    } else {
                        let toks =
                            smart_tokens.get_or_insert_with(|| extract_smart_tokens(&norm_orig));
                        let plural = (kw.len() >= 3).then(|| format!("{kw}s"));
                        toks.iter()
                            .any(|tok| tok == kw || plural.as_deref().is_some_and(|p| tok == p))
                    }
                }
            };
            if matched {
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchOrigin {
    DiffAdd,
    DiffDel,
    DiffCtx,
    RepoFile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSearchMatch {
    pub file_path: String,
    pub is_staged: bool,
    pub in_diff: bool,
    pub line_number: Option<usize>,
    pub column: Option<usize>,
    pub origin: MatchOrigin,
    pub line_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSearchGroup {
    pub file_path: String,
    pub is_staged: bool,
    pub in_diff: bool,
    pub matches: Vec<TextSearchMatch>,
}

#[derive(Clone, Debug, Default)]
pub struct TextSearchResults {
    pub query: String,
    pub options: SearchOptions,
    pub groups: Vec<FileSearchGroup>,
    pub total_matches: usize,
    pub total_files: usize,
    pub truncated: bool,
    pub cancelled: bool,
    pub incomplete_notice: Option<String>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[inline]
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[inline]
fn passes_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let prev_is_word = text[..start].chars().next_back().is_some_and(is_word_char);
    if prev_is_word {
        return false;
    }
    let next_is_word = text[end..].chars().next().is_some_and(is_word_char);
    !next_is_word
}

fn for_each_match_range(
    text: &str,
    needle: &str,
    case_sensitive: bool,
    whole_word: bool,
    mut on_match: impl FnMut(usize, usize),
) {
    if needle.is_empty() || text.is_empty() {
        return;
    }

    if case_sensitive {
        let mut search_from = 0usize;
        while search_from <= text.len() {
            let Some(rel) = text[search_from..].find(needle) else {
                break;
            };
            let start = search_from + rel;
            let end = start + needle.len();
            if !whole_word || passes_word_boundary(text, start, end) {
                on_match(start, end);
                search_from = end;
            } else if let Some(ch) = text[start..].chars().next() {
                search_from = start + ch.len_utf8();
            } else {
                break;
            }
        }
        return;
    }

    if text.is_ascii() && needle.is_ascii() {
        let tb = text.as_bytes();
        let nb = needle.as_bytes();
        let n_len = nb.len();
        if n_len > tb.len() {
            return;
        }
        let mut i = 0usize;
        while i + n_len <= tb.len() {
            if tb[i..i + n_len].eq_ignore_ascii_case(nb)
                && (!whole_word || passes_word_boundary(text, i, i + n_len))
            {
                on_match(i, i + n_len);
                i += n_len;
                continue;
            }
            i += 1;
        }
        return;
    }

    let needle_chars: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle_chars.is_empty() {
        return;
    }

    let mut lower_chars: Vec<(usize, usize, char)> = Vec::with_capacity(text.len());
    for (byte_idx, ch) in text.char_indices() {
        let end_idx = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lower_chars.push((byte_idx, end_idx, lc));
        }
    }

    let n_len = needle_chars.len();
    let mut i = 0usize;
    while i + n_len <= lower_chars.len() {
        let matched = (0..n_len).all(|k| lower_chars[i + k].2 == needle_chars[k]);
        if matched {
            let start = lower_chars[i].0;
            let end = lower_chars[i + n_len - 1].1;
            if !whole_word || passes_word_boundary(text, start, end) {
                on_match(start, end);
                i += n_len;
                continue;
            }
        }
        i += 1;
    }
}

/// Finds non-overlapping byte ranges `[start, end)` in `text` matching `needle`.
pub fn find_match_ranges(
    text: &str,
    needle: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for_each_match_range(text, needle, case_sensitive, whole_word, |s, e| {
        ranges.push((s, e));
    });
    ranges
}

/// Counts non-overlapping matches of `needle` in `text`.
pub fn count_matches(text: &str, needle: &str, case_sensitive: bool, whole_word: bool) -> usize {
    let mut count = 0usize;
    for_each_match_range(text, needle, case_sensitive, whole_word, |_, _| {
        count += 1;
    });
    count
}

/// Trims leading indentation and, for long lines, returns a UTF-8 safe window centered on the
/// first match so minified or very wide lines do not break the search result layout.
pub fn build_centered_snippet(
    line: &str,
    needle: &str,
    case_sensitive: bool,
    whole_word: bool,
    max_chars: usize,
) -> String {
    let trimmed = line.trim_start();
    let max_chars = max_chars.max(24);
    let char_indices: Vec<(usize, char)> = trimmed.char_indices().collect();
    let total_chars = char_indices.len();
    if total_chars <= max_chars {
        return trimmed.to_string();
    }

    let first_match_byte = find_match_ranges(trimmed, needle, case_sensitive, whole_word)
        .into_iter()
        .next()
        .map(|(s, _)| s)
        .unwrap_or(0);

    let match_char_idx = char_indices
        .partition_point(|&(byte_idx, _)| byte_idx < first_match_byte)
        .min(total_chars.saturating_sub(1));

    let lead_context = max_chars / 3;
    let start_char = match_char_idx
        .saturating_sub(lead_context)
        .min(total_chars.saturating_sub(max_chars));
    let end_char = (start_char + max_chars).min(total_chars);

    let start_byte = char_indices[start_char].0;
    let end_byte = if end_char >= total_chars {
        trimmed.len()
    } else {
        char_indices[end_char].0
    };

    let mut out = String::with_capacity(end_byte - start_byte + 8);
    if start_char > 0 {
        out.push('…');
    }
    out.push_str(&trimmed[start_byte..end_byte]);
    if end_char < total_chars {
        out.push('…');
    }
    out
}

/// Searches inside the already-parsed in-memory `FileDiff` list.
/// Returns both the grouped results (capped at `MAX_SEARCH_RESULTS`) and per-file total match counts.
#[cfg(test)]
pub fn search_in_diffs(
    diffs: &[FileDiff],
    query: &str,
    options: &SearchOptions,
) -> (TextSearchResults, HashMap<(bool, String), usize>) {
    let started = Instant::now();
    let trimmed_query = query.trim();
    let exclude = ExcludeMatcher::from_options(options);
    let mut per_file_counts: HashMap<(bool, String), usize> = HashMap::new();
    let mut results = TextSearchResults {
        query: trimmed_query.to_string(),
        options: options.clone(),
        ..Default::default()
    };

    if trimmed_query.is_empty() {
        return (results, per_file_counts);
    }

    for file in diffs {
        if exclude.is_excluded(&file.file_path) {
            continue;
        }
        let mut file_total = 0usize;
        let mut group_matches = Vec::new();

        for idx in 0..file.unified_len() {
            let row = file.unified_row(idx);
            if matches!(row.row_type, RowType::Hunk | RowType::Empty) {
                continue;
            }
            match options.diff_line_filter {
                DiffLineFilter::All => {}
                DiffLineFilter::AddedOnly if row.row_type != RowType::Add => continue,
                DiffLineFilter::DeletedOnly if row.row_type != RowType::Del => continue,
                _ => {}
            }

            let ranges = find_match_ranges(
                row.text,
                trimmed_query,
                options.case_sensitive,
                options.whole_word,
            );
            if ranges.is_empty() {
                continue;
            }

            file_total += ranges.len();
            if results.total_matches >= MAX_SEARCH_RESULTS {
                results.truncated = true;
                continue;
            }

            let origin = match row.row_type {
                RowType::Add => MatchOrigin::DiffAdd,
                RowType::Del => MatchOrigin::DiffDel,
                _ => MatchOrigin::DiffCtx,
            };
            let line_number = match row.row_type {
                RowType::Del => row.old_num.or(row.new_num),
                _ => row.new_num.or(row.old_num),
            };
            let first_col = row.text[..ranges[0].0].chars().count() + 1;

            group_matches.push(TextSearchMatch {
                file_path: file.file_path.clone(),
                is_staged: file.is_staged,
                in_diff: true,
                line_number,
                column: Some(first_col),
                origin,
                line_text: row.text.to_string(),
            });
            results.total_matches += 1;
        }

        if file_total > 0 {
            per_file_counts.insert((file.is_staged, file.file_path.clone()), file_total);
        }
        if !group_matches.is_empty() {
            results.groups.push(FileSearchGroup {
                file_path: file.file_path.clone(),
                is_staged: file.is_staged,
                in_diff: true,
                matches: group_matches,
            });
        }
    }

    results.total_files = results.groups.len();
    results.elapsed_ms = started.elapsed().as_millis() as u64;
    (results, per_file_counts)
}

fn format_incomplete_notice(truncated_lines: usize, skipped_untracked: usize) -> Option<String> {
    if truncated_lines == 0 && skipped_untracked == 0 {
        return None;
    }
    let is_es = i18n::is_es();
    let mut parts = Vec::new();
    if truncated_lines > 0 {
        if is_es {
            parts.push(format!(
                "{truncated_lines} línea(s) > 4 MB escaneada(s) parcialmente"
            ));
        } else {
            parts.push(format!(
                "{truncated_lines} line(s) > 4 MB partially scanned"
            ));
        }
    }
    if skipped_untracked > 0 {
        if is_es {
            parts.push(format!(
                "{skipped_untracked} archivo(s) sin seguimiento omitido(s) (> 16 MB o ilegibles)"
            ));
        } else {
            parts.push(format!(
                "{skipped_untracked} untracked file(s) skipped (> 16 MB or unreadable)"
            ));
        }
    }
    Some(parts.join(" · "))
}

fn compact_match_line(line: &str, needle: &str, case_sensitive: bool, whole_word: bool) -> String {
    if line.len() <= MAX_STORED_MATCH_LINE_CHARS {
        line.to_string()
    } else {
        build_centered_snippet(
            line,
            needle,
            case_sensitive,
            whole_word,
            MAX_STORED_MATCH_LINE_CHARS,
        )
    }
}

/// Streams `git diff` (unstaged), `git diff --cached` (staged), and untracked files
/// line-by-line so `DiffOnly` search covers 100% of working changes even when diffs
/// are unloaded or evicted from the cache.
pub fn search_in_working_diffs_streaming(
    repo_path: &str,
    working_files: &[crate::git::WorkingFile],
    ignore_whitespace: bool,
    query: &str,
    options: &SearchOptions,
    cancel: Option<&CancelToken>,
) -> (TextSearchResults, HashMap<(bool, String), usize>) {
    let started = Instant::now();
    let trimmed_query = query.trim();
    let exclude = ExcludeMatcher::from_options(options);
    let mut per_file_counts: HashMap<(bool, String), usize> = HashMap::new();
    let mut results = TextSearchResults {
        query: trimmed_query.to_string(),
        options: options.clone(),
        ..Default::default()
    };

    if trimmed_query.is_empty() {
        return (results, per_file_counts);
    }

    let mut has_unstaged_tracked = false;
    let mut has_staged = false;
    let mut untracked_paths = Vec::new();
    for f in working_files {
        if f.index_status == '?' && f.worktree_status == '?' {
            if !exclude.is_excluded(&f.path) {
                untracked_paths.push(f.path.clone());
            }
            continue;
        }
        if f.worktree_status != ' ' && f.worktree_status != '!' {
            has_unstaged_tracked = true;
        }
        if f.is_staged() {
            has_staged = true;
        }
    }

    let mut truncated_lines = 0usize;
    let mut skipped_untracked = 0usize;

    let mut stream_one = |staged: bool| -> Result<(), GitError> {
        let mut args = vec!["-c", "core.quotepath=false", "diff", "-M", "-C"];
        if staged {
            args.push("--cached");
        }
        if ignore_whitespace {
            args.push("-w");
        }
        let spec = GitCommandSpec::new(GitOpKind::Read)
            .in_repo(repo_path)
            .args(args)
            .timeout(Duration::from_secs(30));

        let mut cur_file = String::new();
        let mut cur_excluded = true;
        let mut cur_binary = false;
        let mut section = DiffParseSection::FileHeader;
        let mut left_line = 0usize;
        let mut right_line = 0usize;
        let mut group_idx: Option<usize> = None;

        GitExecutor.run_streaming_lines_with_truncation(
            &spec,
            cancel,
            SEARCH_MAX_STREAM_LINE_BYTES,
            |line_bytes, line_truncated| {
                let raw = String::from_utf8_lossy(line_bytes);
                let line = raw.trim_end_matches(['\r', '\n']);

                if let Some(rest) = line.strip_prefix("diff --git ") {
                    let (_, new_path) = parse_diff_git_header_paths(rest);
                    cur_file = new_path;
                    cur_excluded = exclude.is_excluded(&cur_file);
                    cur_binary = false;
                    section = DiffParseSection::FileHeader;
                    group_idx = None;
                    left_line = 0;
                    right_line = 0;
                    return ControlFlow::Continue(());
                }
                if cur_file.is_empty() || cur_excluded || cur_binary {
                    return ControlFlow::Continue(());
                }

                let (row_type, text, line_num) = match section {
                    DiffParseSection::FileHeader => {
                        if (line.starts_with("Binary files ") && line.ends_with(" differ"))
                            || line == "GIT binary patch"
                        {
                            cur_binary = true;
                            return ControlFlow::Continue(());
                        }
                        if let Some(rt) = line.strip_prefix("rename to ") {
                            cur_file = unescape_git_c_path(rt);
                            cur_excluded = exclude.is_excluded(&cur_file);
                            group_idx = None;
                            return ControlFlow::Continue(());
                        }
                        if let Some(ct) = line.strip_prefix("copy to ") {
                            cur_file = unescape_git_c_path(ct);
                            cur_excluded = exclude.is_excluded(&cur_file);
                            group_idx = None;
                            return ControlFlow::Continue(());
                        }
                        if line.starts_with("+++ ") {
                            if let Some(plus_path) = parse_diff_file_header_path(line, "+++ ")
                                && plus_path != cur_file
                            {
                                cur_file = plus_path;
                                cur_excluded = exclude.is_excluded(&cur_file);
                                group_idx = None;
                            }
                            return ControlFlow::Continue(());
                        }
                        if line.starts_with("@@")
                            && let Some(range) = parse_hunk_range(line)
                        {
                            left_line = range.old_start;
                            right_line = range.new_start;
                            section = DiffParseSection::from_hunk_range(range);
                        }
                        return ControlFlow::Continue(());
                    }
                    DiffParseSection::BetweenHunks => {
                        if line.starts_with("@@")
                            && let Some(range) = parse_hunk_range(line)
                        {
                            left_line = range.old_start;
                            right_line = range.new_start;
                            section = DiffParseSection::from_hunk_range(range);
                        }
                        return ControlFlow::Continue(());
                    }
                    DiffParseSection::InHunk {
                        mut old_remaining,
                        mut new_remaining,
                    } => {
                        if line.starts_with("@@")
                            && let Some(range) = parse_hunk_range(line)
                        {
                            left_line = range.old_start;
                            right_line = range.new_start;
                            section = DiffParseSection::from_hunk_range(range);
                            return ControlFlow::Continue(());
                        }
                        if line.starts_with('\\') {
                            return ControlFlow::Continue(());
                        }
                        let parsed = if let Some(stripped) = line.strip_prefix('-')
                            && old_remaining > 0
                        {
                            let n = left_line;
                            left_line += 1;
                            old_remaining -= 1;
                            (RowType::Del, stripped, Some(n))
                        } else if let Some(stripped) = line.strip_prefix('+')
                            && new_remaining > 0
                        {
                            let n = right_line;
                            right_line += 1;
                            new_remaining -= 1;
                            (RowType::Add, stripped, Some(n))
                        } else if let Some(stripped) = line.strip_prefix(' ')
                            && old_remaining > 0
                            && new_remaining > 0
                        {
                            let n = right_line;
                            left_line += 1;
                            right_line += 1;
                            old_remaining -= 1;
                            new_remaining -= 1;
                            (RowType::Ctx, stripped, Some(n))
                        } else {
                            return ControlFlow::Continue(());
                        };
                        section = if old_remaining == 0 && new_remaining == 0 {
                            DiffParseSection::BetweenHunks
                        } else {
                            DiffParseSection::InHunk {
                                old_remaining,
                                new_remaining,
                            }
                        };
                        parsed
                    }
                };

                if line_truncated {
                    truncated_lines += 1;
                }

                match options.diff_line_filter {
                    DiffLineFilter::All => {}
                    DiffLineFilter::AddedOnly if row_type != RowType::Add => {
                        return ControlFlow::Continue(());
                    }
                    DiffLineFilter::DeletedOnly if row_type != RowType::Del => {
                        return ControlFlow::Continue(());
                    }
                    _ => {}
                }

                let ranges = find_match_ranges(
                    text,
                    trimmed_query,
                    options.case_sensitive,
                    options.whole_word,
                );
                if ranges.is_empty() {
                    return ControlFlow::Continue(());
                }

                *per_file_counts
                    .entry((staged, cur_file.clone()))
                    .or_insert(0) += ranges.len();

                if results.total_matches >= MAX_SEARCH_RESULTS {
                    results.truncated = true;
                    return ControlFlow::Continue(());
                }

                let origin = match row_type {
                    RowType::Add => MatchOrigin::DiffAdd,
                    RowType::Del => MatchOrigin::DiffDel,
                    _ => MatchOrigin::DiffCtx,
                };
                let first_col = text[..ranges[0].0].chars().count() + 1;
                let item = TextSearchMatch {
                    file_path: cur_file.clone(),
                    is_staged: staged,
                    in_diff: true,
                    line_number: line_num,
                    column: Some(first_col),
                    origin,
                    line_text: compact_match_line(
                        text,
                        trimmed_query,
                        options.case_sensitive,
                        options.whole_word,
                    ),
                };
                if let Some(idx) = group_idx {
                    results.groups[idx].matches.push(item);
                } else {
                    let idx = results.groups.len();
                    group_idx = Some(idx);
                    results.groups.push(FileSearchGroup {
                        file_path: cur_file.clone(),
                        is_staged: staged,
                        in_diff: true,
                        matches: vec![item],
                    });
                }
                results.total_matches += 1;
                ControlFlow::Continue(())
            },
        )?;
        Ok(())
    };

    if has_unstaged_tracked {
        match stream_one(false) {
            Ok(()) => {}
            Err(GitError::Cancelled) => {
                results.groups.clear();
                results.total_matches = 0;
                results.truncated = false;
                results.cancelled = true;
                per_file_counts.clear();
                results.elapsed_ms = started.elapsed().as_millis() as u64;
                return (results, per_file_counts);
            }
            Err(e) => results.error = Some(e.to_string()),
        }
    }
    if has_staged {
        match stream_one(true) {
            Ok(()) => {}
            Err(GitError::Cancelled) => {
                results.groups.clear();
                results.total_matches = 0;
                results.truncated = false;
                results.cancelled = true;
                per_file_counts.clear();
                results.elapsed_ms = started.elapsed().as_millis() as u64;
                return (results, per_file_counts);
            }
            Err(e) => {
                if results.error.is_none() {
                    results.error = Some(e.to_string());
                }
            }
        }
    }

    if options.diff_line_filter != DiffLineFilter::DeletedOnly && !untracked_paths.is_empty() {
        let canon_root = crate::git::paths::canonicalize_repo_root(repo_path);
        match canon_root {
            Err(e) => {
                if results.error.is_none() {
                    results.error = Some(e.to_string());
                }
                skipped_untracked += untracked_paths.len();
            }
            Ok(root) => {
                for rel_path in untracked_paths {
                    if cancel.is_some_and(CancelToken::is_cancelled) {
                        results.groups.clear();
                        results.total_matches = 0;
                        results.truncated = false;
                        results.cancelled = true;
                        per_file_counts.clear();
                        break;
                    }
                    let Ok(full) =
                        crate::git::paths::resolve_existing_repo_file_with_root(&root, &rel_path)
                    else {
                        skipped_untracked += 1;
                        continue;
                    };
                    let Ok(mut file) = File::open(&full) else {
                        skipped_untracked += 1;
                        continue;
                    };
                    let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
                    if file_len > MAX_UNTRACKED_SEARCH_BYTES {
                        skipped_untracked += 1;
                        continue;
                    }
                    // Sniff first 8 KB for binary bytes without buffering the entire file.
                    let mut sniff = [0u8; BINARY_SNIFF_BYTES];
                    let Ok(sniff_n) = file.read(&mut sniff) else {
                        skipped_untracked += 1;
                        continue;
                    };
                    if sniff[..sniff_n].contains(&0u8) {
                        continue;
                    }
                    if std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(0)).is_err() {
                        skipped_untracked += 1;
                        continue;
                    }

                    let mut reader = BufReader::new(file);
                    let mut line_buf = Vec::new();
                    let mut line_idx = 0usize;
                    let mut group_idx: Option<usize> = None;

                    loop {
                        if cancel.is_some_and(CancelToken::is_cancelled) {
                            results.groups.clear();
                            results.total_matches = 0;
                            results.truncated = false;
                            results.cancelled = true;
                            per_file_counts.clear();
                            break;
                        }
                        line_buf.clear();
                        match reader.read_until(b'\n', &mut line_buf) {
                            Ok(0) => break,
                            Ok(_) => {
                                line_idx += 1;
                                if line_buf.len() > SEARCH_MAX_STREAM_LINE_BYTES {
                                    line_buf.truncate(SEARCH_MAX_STREAM_LINE_BYTES);
                                    truncated_lines += 1;
                                }
                                let raw = String::from_utf8_lossy(&line_buf);
                                let line = raw.trim_end_matches(['\r', '\n']);
                                let ranges = find_match_ranges(
                                    line,
                                    trimmed_query,
                                    options.case_sensitive,
                                    options.whole_word,
                                );
                                if ranges.is_empty() {
                                    continue;
                                }
                                *per_file_counts
                                    .entry((false, rel_path.clone()))
                                    .or_insert(0) += ranges.len();
                                if results.total_matches >= MAX_SEARCH_RESULTS {
                                    results.truncated = true;
                                    continue;
                                }
                                let first_col = line[..ranges[0].0].chars().count() + 1;
                                let item = TextSearchMatch {
                                    file_path: rel_path.clone(),
                                    is_staged: false,
                                    in_diff: true,
                                    line_number: Some(line_idx),
                                    column: Some(first_col),
                                    origin: MatchOrigin::DiffAdd,
                                    line_text: compact_match_line(
                                        line,
                                        trimmed_query,
                                        options.case_sensitive,
                                        options.whole_word,
                                    ),
                                };
                                if let Some(idx) = group_idx {
                                    results.groups[idx].matches.push(item);
                                } else {
                                    let idx = results.groups.len();
                                    group_idx = Some(idx);
                                    results.groups.push(FileSearchGroup {
                                        file_path: rel_path.clone(),
                                        is_staged: false,
                                        in_diff: true,
                                        matches: vec![item],
                                    });
                                }
                                results.total_matches += 1;
                            }
                            Err(_) => {
                                skipped_untracked += 1;
                                break;
                            }
                        }
                    }
                    if results.cancelled {
                        break;
                    }
                }
            }
        }
    }

    if !results.cancelled {
        results.incomplete_notice = format_incomplete_notice(truncated_lines, skipped_untracked);
    }
    results.total_files = results.groups.len();
    results.elapsed_ms = started.elapsed().as_millis() as u64;
    (results, per_file_counts)
}

/// Parses one line of `git grep -n --column -z` output: `<path>\0<line>\0<col>\0<text>`.
pub fn parse_git_grep_z_line(raw_line: &str) -> Option<(String, usize, usize, String)> {
    let trimmed = raw_line.trim_end_matches(['\r', '\n']);
    let mut parts = trimmed.splitn(4, '\0');
    let path = parts.next()?.to_string();
    let line_num = parts.next()?.parse::<usize>().ok()?;
    let col_num = parts.next()?.parse::<usize>().ok()?;
    let text = parts.next()?.to_string();
    if path.is_empty() {
        return None;
    }
    Some((path, line_num, col_num, text))
}

/// Runs `git grep` across tracked and untracked (non-gitignored) repository files.
#[cfg_attr(not(test), allow(dead_code))]
pub fn search_in_repo(
    repo_path: &str,
    query: &str,
    options: &SearchOptions,
    diff_files: &HashMap<String, bool>,
) -> TextSearchResults {
    search_in_repo_cancellable(repo_path, query, options, diff_files, None)
}

/// Runs `git grep` via `GitExecutor::run_streaming_lines` with concurrent stderr draining,
/// per-line memory cap, timeout, macOS PATH support, and cooperative cancellation.
pub fn search_in_repo_cancellable(
    repo_path: &str,
    query: &str,
    options: &SearchOptions,
    diff_files: &HashMap<String, bool>,
    cancel: Option<&CancelToken>,
) -> TextSearchResults {
    let started = Instant::now();
    let trimmed_query = query.trim();
    let exclude = ExcludeMatcher::from_options(options);
    let mut results = TextSearchResults {
        query: trimmed_query.to_string(),
        options: options.clone(),
        ..Default::default()
    };

    if trimmed_query.is_empty() {
        return results;
    }

    let mut args = vec![
        "-c",
        "core.quotepath=false",
        "grep",
        "--no-color",
        "-n",
        "--column",
        "-I",
        "-F",
        "--untracked",
        "-z",
    ];
    if !options.case_sensitive {
        args.push("-i");
    }
    if options.whole_word {
        args.push("-w");
    }
    args.push("--");
    args.push(trimmed_query);

    // git grep exits with 1 when zero lines match (normal empty result).
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .args(args)
        .accepted_exit_codes(vec![0, 1])
        .timeout(Duration::from_secs(30));

    let mut group_map: HashMap<String, usize> = HashMap::new();
    let mut truncated_lines = 0usize;
    let stream_res = GitExecutor.run_streaming_lines_with_truncation(
        &spec,
        cancel,
        SEARCH_MAX_STREAM_LINE_BYTES,
        |line_bytes, line_truncated| {
            let line_str = String::from_utf8_lossy(line_bytes);
            let Some((file_path, line_num, col_num, line_text)) = parse_git_grep_z_line(&line_str)
            else {
                return ControlFlow::Continue(());
            };

            if exclude.is_excluded(&file_path) {
                return ControlFlow::Continue(());
            }

            if line_truncated {
                truncated_lines += 1;
            }

            if results.total_matches >= MAX_SEARCH_RESULTS {
                results.truncated = true;
                return ControlFlow::Break(());
            }

            let in_diff = diff_files.contains_key(&file_path);
            let is_staged = diff_files.get(&file_path).copied().unwrap_or(false);
            let item = TextSearchMatch {
                file_path: file_path.clone(),
                is_staged,
                in_diff,
                line_number: Some(line_num),
                column: Some(col_num),
                origin: MatchOrigin::RepoFile,
                line_text: compact_match_line(
                    &line_text,
                    trimmed_query,
                    options.case_sensitive,
                    options.whole_word,
                ),
            };

            if let Some(&idx) = group_map.get(&file_path) {
                results.groups[idx].matches.push(item);
            } else {
                let idx = results.groups.len();
                group_map.insert(file_path.clone(), idx);
                results.groups.push(FileSearchGroup {
                    file_path,
                    is_staged,
                    in_diff,
                    matches: vec![item],
                });
            }
            results.total_matches += 1;
            ControlFlow::Continue(())
        },
    );

    match stream_res {
        Ok(_) => {
            results.incomplete_notice = format_incomplete_notice(truncated_lines, 0);
        }
        Err(GitError::Cancelled) => {
            results.groups.clear();
            results.total_matches = 0;
            results.truncated = false;
            results.cancelled = true;
        }
        Err(err) => {
            results.error = Some(err.to_string());
        }
    }

    results.total_files = results.groups.len();
    results.elapsed_ms = started.elapsed().as_millis() as u64;
    results
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::features::changes::parser::parse_side_by_side_diff;
    use crate::git::run_git;

    #[test]
    fn find_match_ranges_case_and_whole_word() {
        let text = "OldClass OldClassName oldclass _OldClass";
        assert_eq!(find_match_ranges(text, "OldClass", false, false).len(), 4);
        assert_eq!(find_match_ranges(text, "OldClass", true, false).len(), 3);
        assert_eq!(find_match_ranges(text, "OldClass", false, true).len(), 2);

        let whole_case = find_match_ranges(text, "OldClass", true, true);
        assert_eq!(whole_case.len(), 1);
        assert_eq!(&text[whole_case[0].0..whole_case[0].1], "OldClass");

        let unicode = "Función Árbol y función árbol";
        let uni_ranges = find_match_ranges(unicode, "función", false, true);
        assert_eq!(uni_ranges.len(), 2);
        assert_eq!(&unicode[uni_ranges[0].0..uni_ranges[0].1], "Función");
        assert_eq!(&unicode[uni_ranges[1].0..uni_ranges[1].1], "función");
    }

    #[test]
    fn build_centered_snippet_trims_long_lines_preserving_match() {
        let prefix = "    ".to_string() + &"a".repeat(120);
        let line = format!("{prefix} TargetClass {}", "b".repeat(120));
        let snippet = build_centered_snippet(&line, "TargetClass", true, true, 60);
        assert!(snippet.contains("TargetClass"));
        assert!(snippet.starts_with('…'));
        assert!(snippet.ends_with('…'));
        assert!(snippet.chars().count() <= 62);
    }

    #[test]
    fn parse_git_grep_z_line_handles_colons_and_spaces() {
        let raw = concat!(
            "src/my file.rs",
            "\0",
            "42",
            "\0",
            "15",
            "\0",
            "let url = \"https://example.com:8080\";\r\n"
        );
        let parsed = parse_git_grep_z_line(raw).expect("valid line");
        assert_eq!(parsed.0, "src/my file.rs");
        assert_eq!(parsed.1, 42);
        assert_eq!(parsed.2, 15);
        assert_eq!(parsed.3, "let url = \"https://example.com:8080\";");
    }

    #[test]
    fn search_in_diffs_respects_line_filter_and_counts() {
        let raw = "\
diff --git a/src/app.rs b/src/app.rs
index 1111111..2222222 100644
--- a/src/app.rs
+++ b/src/app.rs
@@ -1,3 +1,3 @@
 struct KeepOld {}
-struct OldService {}
+struct NewService {}
";
        let diffs = parse_side_by_side_diff(raw, &HashMap::new(), false);
        let opts_all = SearchOptions::default();
        let (res_all, counts_all) = search_in_diffs(&diffs, "Service", &opts_all);
        assert_eq!(res_all.total_matches, 2);
        assert_eq!(res_all.total_files, 1);
        assert_eq!(counts_all.get(&(false, "src/app.rs".to_string())), Some(&2));

        let opts_add = SearchOptions {
            diff_line_filter: DiffLineFilter::AddedOnly,
            ..Default::default()
        };
        let (res_add, _) = search_in_diffs(&diffs, "Service", &opts_add);
        assert_eq!(res_add.total_matches, 1);
        assert_eq!(res_add.groups[0].matches[0].origin, MatchOrigin::DiffAdd);

        let opts_del = SearchOptions {
            diff_line_filter: DiffLineFilter::DeletedOnly,
            ..Default::default()
        };
        let (res_del, _) = search_in_diffs(&diffs, "Service", &opts_del);
        assert_eq!(res_del.total_matches, 1);
        assert_eq!(res_del.groups[0].matches[0].origin, MatchOrigin::DiffDel);
    }

    #[test]
    fn search_in_repo_finds_tracked_and_untracked_respecting_options() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(99);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_search_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        fs::write(dir.join(".gitignore"), "ignored.txt\n").expect("gitignore");
        fs::write(
            dir.join("tracked.rs"),
            "struct OldName;\nlet x = OldNameWrapper;\n",
        )
        .expect("tracked");
        fs::write(dir.join("untracked.rs"), "let y = oldname;\n").expect("untracked");
        fs::write(dir.join("ignored.txt"), "OldName should be ignored\n").expect("ignored");

        run_git(&repo, &["add", ".gitignore", "tracked.rs"]).expect("git add");
        run_git(&repo, &["commit", "-m", "init"]).expect("git commit");

        let mut diff_files = HashMap::new();
        diff_files.insert("untracked.rs".to_string(), false);

        let res_ci = search_in_repo(
            &repo,
            "OldName",
            &SearchOptions {
                scope: SearchScope::WholeRepo,
                case_sensitive: false,
                whole_word: false,
                diff_line_filter: DiffLineFilter::All,
                ..Default::default()
            },
            &diff_files,
        );
        assert!(res_ci.error.is_none());
        assert_eq!(res_ci.total_matches, 3);
        assert_eq!(res_ci.total_files, 2);
        assert!(
            res_ci
                .groups
                .iter()
                .all(|g| Path::new(&g.file_path).file_name().unwrap() != "ignored.txt")
        );

        let res_ww = search_in_repo(
            &repo,
            "OldName",
            &SearchOptions {
                scope: SearchScope::WholeRepo,
                case_sensitive: true,
                whole_word: true,
                diff_line_filter: DiffLineFilter::All,
                ..Default::default()
            },
            &diff_files,
        );
        assert_eq!(res_ww.total_matches, 1);
        assert_eq!(res_ww.groups[0].file_path, "tracked.rs");

        let res_zero = search_in_repo(
            &repo,
            "BrandNewMissingSymbolXYZ",
            &SearchOptions {
                scope: SearchScope::WholeRepo,
                ..Default::default()
            },
            &diff_files,
        );
        assert!(res_zero.error.is_none());
        assert_eq!(res_zero.total_matches, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exclude_matcher_handles_keywords_globs_extensions_and_dirs() {
        let matcher = ExcludeMatcher::compile(
            "spec, mock; *.json\n dist/, src/generated/, *.snap, spec.ts; **/internal/**",
        );
        assert_eq!(matcher.rule_count(), 8);
        assert!(!matcher.is_empty());

        // Smart keywords: exact tokens, CamelCase, plurals, but no substring false positives
        assert!(matcher.is_excluded("src/user.spec.ts"));
        assert!(matcher.is_excluded("src/user_spec.rs"));
        assert!(matcher.is_excluded("src/userSpec.ts"));
        assert!(matcher.is_excluded("specs/login.js"));
        assert!(matcher.is_excluded("src/api.mock.ts"));
        assert!(matcher.is_excluded("src/userMockData.ts"));
        assert!(matcher.is_excluded("__mocks__/api.ts"));
        assert!(!matcher.is_excluded("src/inspector.ts"));
        assert!(!matcher.is_excluded("src/aspect.rs"));
        assert!(!matcher.is_excluded("src/hammock.ts"));

        // Globs & extensions & dotted suffixes
        assert!(matcher.is_excluded("package.json"));
        assert!(matcher.is_excluded("config/tsconfig.json"));
        assert!(!matcher.is_excluded("src/json_parser.rs"));
        assert!(matcher.is_excluded("tests/ui.snap"));
        assert!(matcher.is_excluded("src/login.spec.ts"));

        // Directories & glob paths
        assert!(matcher.is_excluded("dist/app.js"));
        assert!(matcher.is_excluded("packages/web/dist/index.js"));
        assert!(!matcher.is_excluded("src/dist.ts"));
        assert!(matcher.is_excluded("src/generated/types.rs"));
        assert!(matcher.is_excluded("app/internal/secret.rs"));
        assert!(!matcher.is_excluded("src/main.rs"));

        // Disabled toggle produces empty matcher
        let paused = ExcludeMatcher::from_options(&SearchOptions {
            exclude_patterns: "spec, mock".to_string(),
            exclude_enabled: false,
            ..Default::default()
        });
        assert!(paused.is_empty());
        assert!(!paused.is_excluded("src/user.spec.ts"));
    }

    #[test]
    fn search_in_diffs_respects_exclude_patterns_and_toggle() {
        let raw = "\
diff --git a/src/app.ts b/src/app.ts
index 1111111..2222222 100644
--- a/src/app.ts
+++ b/src/app.ts
@@ -1 +1 @@
-const old = findTarget();
+const next = findTarget();
diff --git a/src/app.spec.ts b/src/app.spec.ts
index 1111111..2222222 100644
--- a/src/app.spec.ts
+++ b/src/app.spec.ts
@@ -1 +1 @@
-expect(findTarget()).toBe(1);
+expect(findTarget()).toBe(2);
diff --git a/src/api.mock.ts b/src/api.mock.ts
index 1111111..2222222 100644
--- a/src/api.mock.ts
+++ b/src/api.mock.ts
@@ -1 +1 @@
-return findTarget();
+return findTarget();
";
        let diffs = parse_side_by_side_diff(raw, &HashMap::new(), false);

        let opts_excluded = SearchOptions {
            exclude_patterns: "spec, mock".to_string(),
            exclude_enabled: true,
            ..Default::default()
        };
        let (res, counts) = search_in_diffs(&diffs, "findTarget", &opts_excluded);
        assert_eq!(res.total_files, 1);
        assert_eq!(res.total_matches, 2);
        assert_eq!(res.groups[0].file_path, "src/app.ts");
        assert!(counts.contains_key(&(false, "src/app.ts".to_string())));
        assert!(!counts.contains_key(&(false, "src/app.spec.ts".to_string())));

        let opts_paused = SearchOptions {
            exclude_patterns: "spec, mock".to_string(),
            exclude_enabled: false,
            ..Default::default()
        };
        let (res_all, _) = search_in_diffs(&diffs, "findTarget", &opts_paused);
        assert_eq!(res_all.total_files, 3);
        assert_eq!(res_all.total_matches, 6);
    }

    #[test]
    fn search_in_repo_respects_exclude_patterns_and_toggle() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(101);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_search_excl_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        fs::write(dir.join("app.ts"), "export const token = 'needle_xyz';\n").expect("app.ts");
        fs::write(dir.join("app.spec.ts"), "it('needle_xyz', () => {});\n").expect("app.spec.ts");
        fs::write(dir.join("api.mock.ts"), "const m = 'needle_xyz';\n").expect("api.mock.ts");
        fs::write(dir.join("data.json"), "{\"k\": \"needle_xyz\"}\n").expect("data.json");

        run_git(&repo, &["add", "."]).expect("git add");
        run_git(&repo, &["commit", "-m", "init"]).expect("git commit");

        let diff_files = HashMap::new();
        let res_excl = search_in_repo(
            &repo,
            "needle_xyz",
            &SearchOptions {
                scope: SearchScope::WholeRepo,
                exclude_patterns: "spec, mock, *.json".to_string(),
                exclude_enabled: true,
                ..Default::default()
            },
            &diff_files,
        );
        assert!(res_excl.error.is_none());
        assert_eq!(res_excl.total_files, 1);
        assert_eq!(res_excl.total_matches, 1);
        assert_eq!(res_excl.groups[0].file_path, "app.ts");

        let res_paused = search_in_repo(
            &repo,
            "needle_xyz",
            &SearchOptions {
                scope: SearchScope::WholeRepo,
                exclude_patterns: "spec, mock, *.json".to_string(),
                exclude_enabled: false,
                ..Default::default()
            },
            &diff_files,
        );
        assert!(res_paused.error.is_none());
        assert_eq!(res_paused.total_files, 4);
        assert_eq!(res_paused.total_matches, 4);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_file_preview_reads_lines_detects_binary_truncates_and_blocks_traversal() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(202);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_preview_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        fs::write(
            dir.join("hello.txt"),
            "línea uno\r\nlínea dos\nline three\n",
        )
        .expect("hello");
        fs::write(dir.join("bin.dat"), b"PNG\0\x01\x02\x03").expect("bin");
        let big = "abcd1234\n".repeat(300_000); // ~2.7 MB > MAX_PREVIEW_BYTES
        fs::write(dir.join("huge.txt"), &big).expect("huge");

        let ok = load_file_preview(&repo, "hello.txt");
        match ok.content {
            FilePreviewContent::Lines {
                lines,
                truncated_bytes,
            } => {
                assert!(!truncated_bytes);
                assert_eq!(lines, vec!["línea uno", "línea dos", "line three"]);
            }
            other => panic!("expected Lines, got {other:?}"),
        }

        let bin = load_file_preview(&repo, "bin.dat");
        assert!(matches!(
            bin.content,
            FilePreviewContent::Binary { byte_len: 7 }
        ));

        let huge = load_file_preview(&repo, "huge.txt");
        match huge.content {
            FilePreviewContent::Lines {
                lines,
                truncated_bytes,
            } => {
                assert!(truncated_bytes);
                assert!(!lines.is_empty());
            }
            other => panic!("expected truncated Lines, got {other:?}"),
        }

        let missing = load_file_preview(&repo, "does_not_exist.txt");
        assert_eq!(missing.content, FilePreviewContent::Missing);

        let trav = load_file_preview(&repo, "../outside.txt");
        assert!(matches!(trav.content, FilePreviewContent::Error(_)));

        let _ = fs::remove_dir_all(&dir);
    }
}
