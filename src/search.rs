use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::time::Instant;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::diff_parser::{FileDiff, RowType};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const MAX_SEARCH_RESULTS: usize = 500;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct SearchOptions {
    pub scope: SearchScope,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub diff_line_filter: DiffLineFilter,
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
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[inline]
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[inline]
fn passes_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let prev_is_word = text[..start]
        .chars()
        .next_back()
        .is_some_and(is_word_char);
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
            if tb[i..i + n_len].eq_ignore_ascii_case(nb) {
                if !whole_word || passes_word_boundary(text, i, i + n_len) {
                    on_match(i, i + n_len);
                    i += n_len;
                    continue;
                }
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
pub fn search_in_diffs(
    diffs: &[FileDiff],
    query: &str,
    options: &SearchOptions,
) -> (TextSearchResults, HashMap<(bool, String), usize>) {
    let started = Instant::now();
    let trimmed_query = query.trim();
    let mut per_file_counts: HashMap<(bool, String), usize> = HashMap::new();
    let mut results = TextSearchResults {
        query: trimmed_query.to_string(),
        options: *options,
        ..Default::default()
    };

    if trimmed_query.is_empty() {
        return (results, per_file_counts);
    }

    for file in diffs {
        let mut file_total = 0usize;
        let mut group_matches = Vec::new();

        for row in &file.unified_rows {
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
                &row.text,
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
                line_text: row.text.clone(),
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
pub fn search_in_repo(
    repo_path: &str,
    query: &str,
    options: &SearchOptions,
    diff_files: &HashMap<String, bool>,
) -> TextSearchResults {
    let started = Instant::now();
    let trimmed_query = query.trim();
    let mut results = TextSearchResults {
        query: trimmed_query.to_string(),
        options: *options,
        ..Default::default()
    };

    if trimmed_query.is_empty() {
        return results;
    }

    let mut cmd = Command::new("git");
    cmd.current_dir(repo_path)
        .args([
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
        ]);
    if !options.case_sensitive {
        cmd.arg("-i");
    }
    if options.whole_word {
        cmd.arg("-w");
    }
    cmd.arg("--").arg(trimmed_query);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            results.error = Some(format!("No se pudo ejecutar 'git grep': {e}"));
            results.elapsed_ms = started.elapsed().as_millis() as u64;
            return results;
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let mut group_map: HashMap<String, usize> = HashMap::new();
    let mut buf = Vec::with_capacity(512);

    if let Some(out) = stdout {
        let mut reader = BufReader::new(out);
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    let line_str = String::from_utf8_lossy(&buf);
                    let Some((file_path, line_num, col_num, line_text)) =
                        parse_git_grep_z_line(&line_str)
                    else {
                        continue;
                    };

                    if results.total_matches >= MAX_SEARCH_RESULTS {
                        results.truncated = true;
                        break;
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
                        line_text,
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
                }
                Err(_) => break,
            }
        }
    }

    if results.truncated {
        let _ = child.kill();
        let _ = child.wait();
    } else {
        let mut stderr_text = String::new();
        if let Some(mut err_pipe) = stderr {
            let _ = err_pipe.read_to_string(&mut stderr_text);
        }
        match child.wait() {
            Ok(status) => {
                // git grep exits with 1 when zero lines match (normal empty result).
                if !status.success() && status.code() != Some(1) {
                    let msg = stderr_text.trim();
                    results.error = Some(if msg.is_empty() {
                        format!("'git grep' falló con código {:?}", status.code())
                    } else {
                        msg.to_string()
                    });
                }
            }
            Err(e) => {
                results.error = Some(format!("Error esperando a 'git grep': {e}"));
            }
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
    use crate::diff_parser::parse_side_by_side_diff;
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
        let raw = "src/my file.rs\042\015\0let url = \"https://example.com:8080\";\r\n";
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
}
