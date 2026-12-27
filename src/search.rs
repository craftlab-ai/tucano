use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const IGNORED_DIRS: &[&str] = &["target", ".git", "node_modules", ".next", "dist"];
const MAX_TEXT_FILE_BYTES: u64 = 512 * 1024;
const BINARY_SNIFF_BYTES: usize = 512;
const MAX_LINE_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMatch {
    pub path: PathBuf,
    pub rel_path: String,
    pub score: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    pub path: PathBuf,
    pub rel_path: String,
    pub line_no: usize,
    pub line_text: String,
}

fn is_ignored_dir(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

pub fn build_visible_tree(
    root: &Path,
    expanded: &HashSet<PathBuf>,
    max_entries: usize,
) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    if max_entries == 0 || !root.is_dir() {
        return rows;
    }
    collect_tree_rows(root, 0, expanded, max_entries, &mut rows);
    rows
}

fn collect_tree_rows(
    dir: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    max_entries: usize,
    rows: &mut Vec<TreeRow>,
) {
    if rows.len() >= max_entries {
        return;
    }

    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    let mut entries: Vec<(String, PathBuf, bool, u64)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let is_dir = file_type.is_dir();
        if is_dir && is_ignored_dir(&name) {
            continue;
        }
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        entries.push((name, path, is_dir, size));
    }

    entries.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
            .then_with(|| a.0.cmp(&b.0))
    });

    for (name, path, is_dir, size) in entries {
        if rows.len() >= max_entries {
            break;
        }
        let is_expanded = is_dir && expanded.contains(&path);
        rows.push(TreeRow {
            path: path.clone(),
            name,
            depth,
            is_dir,
            expanded: is_expanded,
            size,
        });
        if is_expanded {
            collect_tree_rows(&path, depth + 1, expanded, max_entries, rows);
        }
    }
}

pub fn search_files(root: &Path, query: &str, limit: usize) -> Vec<FileMatch> {
    if limit == 0 || !root.is_dir() {
        return Vec::new();
    }

    let q = query.trim().to_lowercase();
    let mut files = Vec::new();
    collect_files(root, "", &mut files);

    if q.is_empty() {
        files.sort_by(|a, b| a.1.cmp(&b.1));
        files.truncate(limit);
        return files
            .into_iter()
            .map(|(path, rel_path)| FileMatch {
                path,
                rel_path,
                score: 0,
            })
            .collect();
    }

    let mut matches: Vec<FileMatch> = files
        .into_iter()
        .filter_map(|(path, rel_path)| {
            let score = score_file_match(&rel_path, &q)?;
            Some(FileMatch {
                path,
                rel_path,
                score,
            })
        })
        .collect();

    matches.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.rel_path.cmp(&b.rel_path)));
    matches.truncate(limit);
    matches
}

fn score_file_match(rel_path: &str, query_lower: &str) -> Option<i32> {
    let rel_lower = rel_path.to_lowercase();
    if !rel_lower.contains(query_lower) {
        return None;
    }

    let file_name = rel_lower.rsplit('/').next().unwrap_or(&rel_lower);
    let mut score = 50;
    if file_name == query_lower {
        score += 1000;
    } else if file_name.starts_with(query_lower) {
        score += 500;
    } else if file_name.contains(query_lower) {
        score += 200;
    }

    let len_penalty = rel_lower.len().min(200) as i32;
    Some(score - len_penalty)
}

pub fn search_text(root: &Path, query: &str, limit: usize) -> Vec<TextMatch> {
    let q = query.trim().to_lowercase();
    if limit == 0 || q.is_empty() || !root.is_dir() {
        return Vec::new();
    }

    let mut files = Vec::new();
    collect_files(root, "", &mut files);
    files.sort_by(|a, b| a.1.cmp(&b.1));

    let mut matches = Vec::new();
    for (path, rel_path) in files {
        if matches.len() >= limit {
            break;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_TEXT_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let sniff_len = bytes.len().min(BINARY_SNIFF_BYTES);
        if bytes[..sniff_len].contains(&0u8) {
            continue;
        }

        let content = String::from_utf8_lossy(&bytes);
        for (idx, line) in content.lines().enumerate() {
            if matches.len() >= limit {
                break;
            }
            if line.to_lowercase().contains(&q) {
                matches.push(TextMatch {
                    path: path.clone(),
                    rel_path: rel_path.clone(),
                    line_no: idx + 1,
                    line_text: truncate_line(line, MAX_LINE_CHARS),
                });
            }
        }
    }

    matches
}

fn collect_files(dir: &Path, prefix: &str, out: &mut Vec<(PathBuf, String)>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if file_type.is_dir() {
            if is_ignored_dir(&name) {
                continue;
            }
            collect_files(&path, &rel, out);
        } else if file_type.is_file() {
            out.push((path, rel));
        }
    }
}

fn truncate_line(line: &str, max_chars: usize) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let prefix: String = trimmed.chars().take(keep).collect();
    format!("{}...", prefix.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "tucano_search_test_{label}_{}_{}_{}",
                std::process::id(),
                nanos,
                id
            ));
            fs::create_dir_all(&path).expect("failed to create temp dir");
            Self { path }
        }

        fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("failed to create parent dir");
            }
            fs::write(&full, bytes).expect("failed to write file");
            full
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn tree_collapsed_expanded_ignored_sorted_and_capped() {
        let tmp = TempDir::new("tree");
        tmp.write("src/main.rs", b"fn main() {}\n");
        tmp.write("src/nested/helper.rs", b"pub fn help() {}\n");
        tmp.write("alpha/file.txt", b"hello\n");
        tmp.write("target/debug/app.exe", b"bin");
        tmp.write(".git/HEAD", b"ref: refs/heads/main\n");
        tmp.write("node_modules/pkg/index.js", b"module.exports = {};\n");
        tmp.write("dist/bundle.js", b"console.log(1);");
        tmp.write(".next/cache.json", b"{}");
        tmp.write("Cargo.toml", b"[package]\nname = \"demo\"\n");
        tmp.write("README.md", b"# Demo\n");

        // Collapsed: only top-level non-ignored entries, dirs first, case-insensitive alpha.
        let collapsed = build_visible_tree(&tmp.path, &HashSet::new(), 50);
        let names: Vec<&str> = collapsed.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "src", "Cargo.toml", "README.md"]);
        assert!(collapsed[0].is_dir && !collapsed[0].expanded && collapsed[0].depth == 0);
        assert!(collapsed[1].is_dir && !collapsed[1].expanded && collapsed[1].depth == 0);
        assert!(!collapsed[2].is_dir && collapsed[2].size > 0);

        // Expand src only: src/nested stays collapsed.
        let mut expanded = HashSet::new();
        expanded.insert(tmp.path.join("src"));
        let rows = build_visible_tree(&tmp.path, &expanded, 50);
        let summary: Vec<(&str, usize, bool)> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.depth, r.expanded))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("alpha", 0, false),
                ("src", 0, true),
                ("nested", 1, false),
                ("main.rs", 1, false),
                ("Cargo.toml", 0, false),
                ("README.md", 0, false),
            ]
        );

        // max_entries cap.
        let capped = build_visible_tree(&tmp.path, &expanded, 3);
        assert_eq!(capped.len(), 3);
        assert_eq!(capped[2].name, "nested");
    }

    #[test]
    fn search_files_empty_scoring_and_ignored_dirs() {
        let tmp = TempDir::new("files");
        tmp.write("docs/notes.md", b"notes");
        tmp.write("src/app.rs", b"app");
        tmp.write("src/app_utils/config.rs", b"config");
        tmp.write("src/utils/my_app.rs", b"my_app");
        tmp.write("target/app.rs", b"ignored");
        tmp.write(".git/app", b"ignored");

        let all = search_files(&tmp.path, "", 3);
        let all_rels: Vec<&str> = all.iter().map(|m| m.rel_path.as_str()).collect();
        assert_eq!(
            all_rels,
            vec!["docs/notes.md", "src/app.rs", "src/app_utils/config.rs"]
        );

        let scored = search_files(&tmp.path, "app.rs", 10);
        assert_eq!(scored.len(), 2);
        assert_eq!(scored[0].rel_path, "src/app.rs");
        assert_eq!(scored[1].rel_path, "src/utils/my_app.rs");
        assert!(scored[0].score > scored[1].score);

        // Prefix match beats path-only match.
        let prefix = search_files(&tmp.path, "app", 10);
        assert!(prefix.iter().all(|m| !m.rel_path.starts_with("target/")));
        assert!(prefix.iter().all(|m| !m.rel_path.starts_with(".git/")));
        assert_eq!(prefix[0].rel_path, "src/app.rs");
        assert_eq!(prefix[1].rel_path, "src/utils/my_app.rs");
    }

    #[test]
    fn search_text_filtering_line_numbers_and_utf8_truncation() {
        let tmp = TempDir::new("text");
        tmp.write(
            "src/lib.rs",
            "linha um\n  Needle here\nsem nada\nNEEDLE again\n".as_bytes(),
        );
        let long_utf8 = format!("   needle {}   ", "ação".repeat(60));
        tmp.write("src/long.txt", long_utf8.as_bytes());
        tmp.write("src/bin.dat", b"needle\x00\x01\x02binary");
        tmp.write("target/skip.rs", b"needle in target");
        let big = vec![b'a'; (MAX_TEXT_FILE_BYTES as usize) + 10];
        let mut big_with_needle = big;
        big_with_needle[..6].copy_from_slice(b"needle");
        tmp.write("src/huge.txt", &big_with_needle);

        assert!(search_text(&tmp.path, "   ", 10).is_empty());

        let matches = search_text(&tmp.path, "needle", 10);
        assert_eq!(matches.len(), 3);

        assert_eq!(matches[0].rel_path, "src/lib.rs");
        assert_eq!(matches[0].line_no, 2);
        assert_eq!(matches[0].line_text, "Needle here");

        assert_eq!(matches[1].rel_path, "src/lib.rs");
        assert_eq!(matches[1].line_no, 4);
        assert_eq!(matches[1].line_text, "NEEDLE again");

        assert_eq!(matches[2].rel_path, "src/long.txt");
        assert_eq!(matches[2].line_no, 1);
        assert!(matches[2].line_text.ends_with("..."));
        assert!(matches[2].line_text.chars().count() <= MAX_LINE_CHARS);

        // Limit is respected.
        let limited = search_text(&tmp.path, "needle", 2);
        assert_eq!(limited.len(), 2);
    }
}
