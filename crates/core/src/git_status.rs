//! Parsing of `git status --porcelain=v1 -z` output for sidebar badges.
//!
//! Kept free of process execution: the app runs `git` off the UI thread and
//! hands the raw bytes to [`parse_git_status`]. Only the two states the
//! sidebar shows are modelled — modified (tracked change of any kind) and
//! untracked — so the parser and index stay small and cheap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitChange {
    /// Any tracked change: modified, staged, added, deleted, renamed, etc.
    Modified,
    Untracked,
}

impl GitChange {
    fn priority(self) -> u8 {
        match self {
            Self::Modified => 2,
            Self::Untracked => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitEntry {
    /// Path relative to the repository root, as printed by git.
    pub path: String,
    pub change: GitChange,
}

/// Parse NUL-separated `git status --porcelain=v1 -z` output.
///
/// Records look like `XY path`; rename/copy records are followed by one more
/// NUL-separated original path, which is skipped. Ignored (`!!`) entries and
/// malformed fragments are dropped.
pub fn parse_git_status(output: &[u8]) -> Vec<GitEntry> {
    let mut entries = Vec::new();
    let mut records = output.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        if record.len() < 4 || record[2] != b' ' {
            continue;
        }
        let x = record[0];
        let y = record[1];
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            // The original path is the next NUL-terminated field.
            let _ = records.next();
        }
        if x == b'!' && y == b'!' {
            continue;
        }
        let change = if x == b'?' && y == b'?' {
            GitChange::Untracked
        } else if x == b' ' && y == b' ' {
            continue;
        } else {
            GitChange::Modified
        };
        let path = String::from_utf8_lossy(&record[3..]);
        if path.is_empty() {
            continue;
        }
        entries.push(GitEntry {
            path: path.into_owned(),
            change,
        });
    }
    entries
}

/// Path-to-change lookup for the sidebar: dirty files plus every ancestor
/// folder below the opened root. Folder entries aggregate children, with
/// modified taking precedence over untracked when both exist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatusIndex {
    statuses: HashMap<PathBuf, GitChange>,
}

impl GitStatusIndex {
    pub fn from_entries(root: &Path, entries: &[GitEntry]) -> Self {
        let mut statuses: HashMap<PathBuf, GitChange> = HashMap::new();
        for entry in entries {
            let path = root.join(&entry.path);
            let mut current = Some(path.as_path());
            while let Some(candidate) = current {
                if !candidate.starts_with(root) {
                    break;
                }
                let slot = statuses
                    .entry(candidate.to_path_buf())
                    .or_insert(entry.change);
                if entry.change.priority() > slot.priority() {
                    *slot = entry.change;
                }
                current = if candidate == root {
                    None
                } else {
                    candidate.parent()
                };
            }
        }
        Self { statuses }
    }

    pub fn status(&self, path: &Path) -> Option<GitChange> {
        self.statuses.get(path).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modified_untracked_and_skips_ignored() {
        let entries = parse_git_status(b" M src/main.rs\0?? notes.txt\0!! target/\0A  new.txt\0");
        assert_eq!(
            entries,
            vec![
                GitEntry {
                    path: "src/main.rs".to_string(),
                    change: GitChange::Modified,
                },
                GitEntry {
                    path: "notes.txt".to_string(),
                    change: GitChange::Untracked,
                },
                GitEntry {
                    path: "new.txt".to_string(),
                    change: GitChange::Modified,
                },
            ]
        );
        assert!(parse_git_status(b"").is_empty());
    }

    #[test]
    fn parses_rename_without_treating_old_path_as_an_entry() {
        let entries = parse_git_status(b"R  new name.txt\0old name.txt\0?? after.txt\0");
        assert_eq!(
            entries,
            vec![
                GitEntry {
                    path: "new name.txt".to_string(),
                    change: GitChange::Modified,
                },
                GitEntry {
                    path: "after.txt".to_string(),
                    change: GitChange::Untracked,
                },
            ]
        );
    }

    #[test]
    fn parses_utf8_paths_and_ignores_malformed_records() {
        let entries = parse_git_status("?? naïve.txt\0bad\0\n".as_bytes());
        assert_eq!(
            entries,
            vec![GitEntry {
                path: "naïve.txt".to_string(),
                change: GitChange::Untracked,
            }]
        );
    }

    #[test]
    fn index_marks_files_and_ancestor_folders_with_modified_precedence() {
        let root = Path::new("project");
        let entries = vec![
            GitEntry {
                path: "src/lib.rs".to_string(),
                change: GitChange::Modified,
            },
            GitEntry {
                path: "src/new.rs".to_string(),
                change: GitChange::Untracked,
            },
            GitEntry {
                path: "docs/a.md".to_string(),
                change: GitChange::Untracked,
            },
        ];
        let index = GitStatusIndex::from_entries(root, &entries);
        assert_eq!(
            index.status(&root.join("src/lib.rs")),
            Some(GitChange::Modified)
        );
        assert_eq!(
            index.status(&root.join("src/new.rs")),
            Some(GitChange::Untracked)
        );
        assert_eq!(index.status(&root.join("src")), Some(GitChange::Modified));
        assert_eq!(index.status(&root.join("docs")), Some(GitChange::Untracked));
        assert_eq!(
            index.status(&root.join("docs/a.md")),
            Some(GitChange::Untracked)
        );
        assert_eq!(index.status(&root.join("missing")), None);
    }
}
