use std::collections::HashSet;

use crate::git::LogCommit;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedRef {
    HeadBranch(String),
    DetachedHead,
    LocalBranch(String),
    RemoteBranch(String),
    Tag(String),
}

pub fn parse_full_refs(raw_refs: &[String]) -> Vec<ParsedRef> {
    let mut out = Vec::new();
    for raw in raw_refs {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(target) = trimmed.strip_prefix("HEAD -> ") {
            let name = target
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(target.trim())
                .to_string();
            if !name.is_empty() {
                out.push(ParsedRef::HeadBranch(name));
            }
            continue;
        }
        if trimmed == "HEAD" {
            out.push(ParsedRef::DetachedHead);
            continue;
        }
        if let Some(tag_rest) = trimmed.strip_prefix("tag: ") {
            let tag_name = tag_rest
                .trim()
                .strip_prefix("refs/tags/")
                .unwrap_or(tag_rest.trim())
                .to_string();
            if !tag_name.is_empty() {
                out.push(ParsedRef::Tag(tag_name));
            }
            continue;
        }
        if let Some(remote) = trimmed.strip_prefix("refs/remotes/") {
            if remote == "HEAD" || remote.ends_with("/HEAD") {
                continue;
            }
            out.push(ParsedRef::RemoteBranch(remote.to_string()));
            continue;
        }
        if let Some(local) = trimmed.strip_prefix("refs/heads/") {
            out.push(ParsedRef::LocalBranch(local.to_string()));
            continue;
        }
        if let Some(tag_name) = trimmed.strip_prefix("refs/tags/") {
            out.push(ParsedRef::Tag(tag_name.to_string()));
            continue;
        }
        out.push(ParsedRef::LocalBranch(trimmed.to_string()));
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct GraphRow {
    pub commit_col: usize,
    pub commit_color: usize,
    pub has_top_stem: bool,
    pub has_bottom_stem: bool,
    pub pass_through: Vec<(usize, usize)>,
    pub incoming_curves: Vec<(usize, usize)>,
    pub outgoing_curves: Vec<(usize, usize)>,
    pub parsed_refs: Vec<ParsedRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchBookmark {
    pub name: String,
    pub is_head: bool,
    pub is_remote: bool,
    pub commit_hash: String,
    pub color_idx: usize,
}

#[derive(Clone, Debug, Default)]
pub struct GraphLayout {
    pub rows: Vec<GraphRow>,
    pub max_lanes: usize,
    pub bookmarks: Vec<BranchBookmark>,
}

pub fn compute_graph_layout(commits: &[LogCommit]) -> GraphLayout {
    let mut rows = Vec::with_capacity(commits.len());
    let mut active_lanes: Vec<Option<(String, usize)>> = Vec::new();
    let mut next_color = 0usize;
    let mut max_lanes = 1usize;

    let mut seen_bookmarks: HashSet<(bool, String)> = HashSet::new();
    let mut bookmarks: Vec<BranchBookmark> = Vec::new();

    for commit in commits {
        // 1. Find all lanes currently pointing to this commit
        let mut matching_cols = Vec::new();
        for (col, slot) in active_lanes.iter().enumerate() {
            if let Some((hash, _)) = slot
                && hash == &commit.full_hash
            {
                matching_cols.push(col);
            }
        }

        let (commit_col, commit_color, has_top_stem) =
            if let Some(&first_col) = matching_cols.first() {
                let col_color = active_lanes[first_col]
                    .as_ref()
                    .map(|(_, c)| *c)
                    .unwrap_or(0);
                (first_col, col_color, true)
            } else {
                let color_idx = next_color;
                next_color = next_color.wrapping_add(1);
                let col = if let Some(free_idx) = active_lanes.iter().position(|s| s.is_none()) {
                    active_lanes[free_idx] = Some((commit.full_hash.clone(), color_idx));
                    free_idx
                } else {
                    active_lanes.push(Some((commit.full_hash.clone(), color_idx)));
                    active_lanes.len() - 1
                };
                (col, color_idx, false)
            };

        let mut incoming_curves = Vec::new();
        for &col in matching_cols.iter().skip(1) {
            if let Some((_, lane_color)) = active_lanes[col].take() {
                incoming_curves.push((col, lane_color));
            }
        }

        let row_lanes_before = active_lanes
            .iter()
            .rposition(|s| s.is_some())
            .map(|i| i + 1)
            .unwrap_or(0)
            .max(commit_col + 1);

        // 2. Collect pass-through lanes that do not terminate at this commit
        let mut pass_through = Vec::new();
        for (col, slot) in active_lanes.iter().enumerate() {
            if col == commit_col {
                continue;
            }
            if let Some((_, lane_color)) = slot {
                pass_through.push((col, *lane_color));
            }
        }

        // 3. Route parents down into the next row's active_lanes
        let mut outgoing_curves = Vec::new();
        let has_bottom_stem;
        if commit.parents.is_empty() {
            active_lanes[commit_col] = None;
            has_bottom_stem = false;
        } else {
            let first_parent = &commit.parents[0];
            let existing_p0 = active_lanes.iter().enumerate().find_map(|(col, slot)| {
                if col == commit_col {
                    return None;
                }
                match slot {
                    Some((h, _)) if h == first_parent => Some(col),
                    _ => None,
                }
            });

            if let Some(target_col) = existing_p0 {
                outgoing_curves.push((target_col, commit_color));
                active_lanes[commit_col] = None;
                has_bottom_stem = false;
            } else {
                active_lanes[commit_col] = Some((first_parent.clone(), commit_color));
                has_bottom_stem = true;
            }

            for parent_hash in commit.parents.iter().skip(1) {
                let existing_pk =
                    active_lanes
                        .iter()
                        .enumerate()
                        .find_map(|(col, slot)| match slot {
                            Some((h, lane_c)) if h == parent_hash => Some((col, *lane_c)),
                            _ => None,
                        });

                if let Some((target_col, target_color)) = existing_pk {
                    outgoing_curves.push((target_col, target_color));
                } else {
                    let branch_color = next_color;
                    next_color = next_color.wrapping_add(1);
                    let target_col =
                        if let Some(free_idx) = active_lanes.iter().position(|s| s.is_none()) {
                            active_lanes[free_idx] = Some((parent_hash.clone(), branch_color));
                            free_idx
                        } else {
                            active_lanes.push(Some((parent_hash.clone(), branch_color)));
                            active_lanes.len() - 1
                        };
                    outgoing_curves.push((target_col, branch_color));
                }
            }
        }

        // Trim trailing None slots cleanly
        while active_lanes.last().is_some_and(|s| s.is_none()) {
            active_lanes.pop();
        }
        let row_lanes_after = active_lanes.len().max(commit_col + 1);
        max_lanes = max_lanes.max(row_lanes_before).max(row_lanes_after);

        // 4. Parse refs & bookmarks
        let parsed_refs = parse_full_refs(&commit.refs);
        for pr in &parsed_refs {
            match pr {
                ParsedRef::HeadBranch(name) => {
                    if seen_bookmarks.insert((false, name.clone())) {
                        bookmarks.push(BranchBookmark {
                            name: name.clone(),
                            is_head: true,
                            is_remote: false,
                            commit_hash: commit.full_hash.clone(),
                            color_idx: commit_color,
                        });
                    }
                }
                ParsedRef::LocalBranch(name) => {
                    if seen_bookmarks.insert((false, name.clone())) {
                        bookmarks.push(BranchBookmark {
                            name: name.clone(),
                            is_head: false,
                            is_remote: false,
                            commit_hash: commit.full_hash.clone(),
                            color_idx: commit_color,
                        });
                    }
                }
                ParsedRef::RemoteBranch(name) => {
                    if seen_bookmarks.insert((true, name.clone())) {
                        bookmarks.push(BranchBookmark {
                            name: name.clone(),
                            is_head: false,
                            is_remote: true,
                            commit_hash: commit.full_hash.clone(),
                            color_idx: commit_color,
                        });
                    }
                }
                ParsedRef::DetachedHead | ParsedRef::Tag(_) => {}
            }
        }

        rows.push(GraphRow {
            commit_col,
            commit_color,
            has_top_stem,
            has_bottom_stem,
            pass_through,
            incoming_curves,
            outgoing_curves,
            parsed_refs,
        });
    }

    // Order bookmarks cleanly: HEAD branch first, then local branches, then remote branches
    bookmarks.sort_by_key(|b| (!b.is_head, b.is_remote));

    GraphLayout {
        rows,
        max_lanes,
        bookmarks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_commit(hash: &str, parents: &[&str], refs: &[&str], is_head: bool) -> LogCommit {
        LogCommit {
            full_hash: hash.to_string(),
            short_hash: hash.chars().take(7).collect(),
            subject: format!("commit {hash}"),
            body: String::new(),
            author_name: "Test".to_string(),
            author_email: "test@example.com".to_string(),
            date_relative: "now".to_string(),
            date_iso: "2026-12-16 12:00".to_string(),
            refs: refs.iter().map(|s| s.to_string()).collect(),
            parents: parents.iter().map(|s| s.to_string()).collect(),
            is_head,
            is_merge: parents.len() > 1,
        }
    }

    #[test]
    fn linear_history_uses_single_lane_with_connected_stems() {
        let commits = vec![
            mk_commit("c3", &["c2"], &["HEAD -> refs/heads/main"], true),
            mk_commit("c2", &["c1"], &[], false),
            mk_commit("c1", &[], &[], false),
        ];
        let layout = compute_graph_layout(&commits);
        assert_eq!(layout.max_lanes, 1);
        assert_eq!(layout.rows.len(), 3);

        assert!(!layout.rows[0].has_top_stem);
        assert!(layout.rows[0].has_bottom_stem);
        assert_eq!(layout.rows[0].commit_col, 0);

        assert!(layout.rows[1].has_top_stem);
        assert!(layout.rows[1].has_bottom_stem);
        assert_eq!(layout.rows[1].commit_col, 0);

        assert!(layout.rows[2].has_top_stem);
        assert!(!layout.rows[2].has_bottom_stem);
        assert_eq!(layout.rows[2].commit_col, 0);
    }

    #[test]
    fn fork_and_merge_diamond_allocates_second_lane_and_collapses() {
        // Merge M (c2, b1) -> c2 -> b1 -> c1(base)
        let commits = vec![
            mk_commit("m1", &["c2", "b1"], &["HEAD -> refs/heads/main"], true),
            mk_commit("c2", &["c1"], &[], false),
            mk_commit("b1", &["c1"], &["refs/heads/feat/ui"], false),
            mk_commit("c1", &[], &[], false),
        ];
        let layout = compute_graph_layout(&commits);
        assert_eq!(layout.max_lanes, 2);

        // Merge commit routes second parent b1 onto col 1
        assert_eq!(layout.rows[0].commit_col, 0);
        assert_eq!(layout.rows[0].outgoing_curves.len(), 1);
        assert_eq!(layout.rows[0].outgoing_curves[0].0, 1);

        // c2 passes through col 1 (for b1)
        assert_eq!(layout.rows[1].commit_col, 0);
        assert_eq!(layout.rows[1].pass_through.len(), 1);
        assert_eq!(layout.rows[1].pass_through[0].0, 1);

        // b1 converges back into c1 on col 0 via outgoing_curves
        assert_eq!(layout.rows[2].commit_col, 1);
        assert!(!layout.rows[2].has_bottom_stem);
        assert_eq!(layout.rows[2].outgoing_curves.len(), 1);
        assert_eq!(layout.rows[2].outgoing_curves[0].0, 0);

        // Root commit c1 sits back on col 0
        assert_eq!(layout.rows[3].commit_col, 0);
        assert!(layout.rows[3].has_top_stem);
        assert!(!layout.rows[3].has_bottom_stem);
    }

    #[test]
    fn parse_full_refs_handles_heads_remotes_tags_and_skips_remote_head() {
        let raw = vec![
            "HEAD -> refs/heads/main".to_string(),
            "refs/heads/feat/login".to_string(),
            "refs/remotes/origin/main".to_string(),
            "refs/remotes/origin/HEAD".to_string(),
            "tag: refs/tags/v1.0.0".to_string(),
        ];
        let parsed = parse_full_refs(&raw);
        assert_eq!(
            parsed,
            vec![
                ParsedRef::HeadBranch("main".to_string()),
                ParsedRef::LocalBranch("feat/login".to_string()),
                ParsedRef::RemoteBranch("origin/main".to_string()),
                ParsedRef::Tag("v1.0.0".to_string()),
            ]
        );
    }
}
