use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const IGNORED_DIRS: &[&str] = &[
    "target",
    ".git",
    "node_modules",
    ".next",
    "dist",
    ".venv",
    "__pycache__",
    "build",
    "out",
    "vendor",
];
const MAX_TEXT_FILE_BYTES: u64 = 512 * 1024;
const BINARY_SNIFF_BYTES: usize = 512;
const MAX_LINE_CHARS: usize = 120;

#[derive(Default)]
struct IgnoreRules {
    bare_dirs: HashSet<String>,
    bare_names: HashSet<String>,
    dir_globs: Vec<String>,
    name_globs: Vec<String>,
    path_rules: Vec<(bool, String)>,
}

impl IgnoreRules {
    fn from_root(root: &Path) -> Self {
        let mut rules = Self::default();
        let Ok(raw) = fs::read_to_string(root.join(".gitignore")) else {
            return rules;
        };
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
                continue;
            }
            let normalized = trimmed.replace('\\', "/");
            let dir_only = normalized.ends_with('/');
            let pat = normalized.trim_end_matches('/');
            if pat.is_empty() {
                continue;
            }
            let anchored = pat.starts_with('/') || pat.contains('/');
            let pat_low = pat.trim_start_matches('/').to_lowercase();
            if pat_low.is_empty() {
                continue;
            }
            if anchored {
                rules.path_rules.push((dir_only, pat_low));
            } else {
                let is_glob = pat_low.contains('*') || pat_low.contains('?');
                if dir_only {
                    if is_glob {
                        rules.dir_globs.push(pat_low);
                    } else {
                        rules.bare_dirs.insert(pat_low);
                    }
                } else if is_glob {
                    rules.name_globs.push(pat_low);
                } else {
                    rules.bare_names.insert(pat_low);
                }
            }
        }
        rules
    }

    fn is_ignored(&self, name: &str, rel_path: &str, is_dir: bool) -> bool {
        if is_dir && is_ignored_dir(name) {
            return true;
        }
        let name_low = name.to_lowercase();
        if self.bare_names.contains(&name_low) {
            return true;
        }
        if is_dir && self.bare_dirs.contains(&name_low) {
            return true;
        }
        if self
            .name_globs
            .iter()
            .any(|g| simple_glob_match(g, &name_low))
        {
            return true;
        }
        if is_dir
            && self
                .dir_globs
                .iter()
                .any(|g| simple_glob_match(g, &name_low))
        {
            return true;
        }
        if !self.path_rules.is_empty() {
            let rel_low = rel_path.to_lowercase();
            for (dir_only, pat) in &self.path_rules {
                if *dir_only && !is_dir {
                    continue;
                }
                if rel_low == *pat || simple_glob_match(pat, &rel_low) {
                    return true;
                }
            }
        }
        false
    }
}

fn simple_glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn is_likely_binary(path: &Path) -> std::io::Result<bool> {
    use std::io::Read as _;
    let mut file = fs::File::open(path)?;
    let mut buf = [0u8; BINARY_SNIFF_BYTES];
    let n = file.read(&mut buf)?;
    Ok(buf[..n].contains(&0u8))
}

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
    let ignore = IgnoreRules::from_root(root);
    collect_tree_rows(root, "", 0, expanded, &ignore, max_entries, &mut rows);
    rows
}

fn collect_tree_rows(
    dir: &Path,
    prefix: &str,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    ignore: &IgnoreRules,
    max_entries: usize,
    rows: &mut Vec<TreeRow>,
) {
    if rows.len() >= max_entries {
        return;
    }

    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    let mut entries: Vec<(String, String, PathBuf, bool, u64)> = Vec::new();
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
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if ignore.is_ignored(&name, &rel, is_dir) {
            continue;
        }
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        entries.push((name, rel, path, is_dir, size));
    }

    entries.sort_by(|a, b| {
        b.3.cmp(&a.3)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
            .then_with(|| a.0.cmp(&b.0))
    });

    for (name, rel, path, is_dir, size) in entries {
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
            collect_tree_rows(&path, &rel, depth + 1, expanded, ignore, max_entries, rows);
        }
    }
}

pub fn search_files(root: &Path, query: &str, limit: usize) -> Vec<FileMatch> {
    if limit == 0 || !root.is_dir() {
        return Vec::new();
    }

    let q = query.trim().replace('\\', "/").to_lowercase();
    let ignore = IgnoreRules::from_root(root);
    let mut files = Vec::new();
    collect_files(root, "", &ignore, &mut files);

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
    let query_norm = query_lower.replace('\\', "/");
    let rel_lower = rel_path.to_lowercase();
    if !rel_lower.contains(&query_norm) {
        return None;
    }

    let file_name = rel_lower.rsplit('/').next().unwrap_or(&rel_lower);
    let mut score = 50;
    if file_name == query_norm {
        score += 1000;
    } else if file_name.starts_with(&query_norm) {
        score += 500;
    } else if file_name.contains(&query_norm) {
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

    let ignore = IgnoreRules::from_root(root);
    let mut files = Vec::new();
    collect_files(root, "", &ignore, &mut files);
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
        if is_likely_binary(&path).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };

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

fn collect_files(
    dir: &Path,
    prefix: &str,
    ignore: &IgnoreRules,
    out: &mut Vec<(PathBuf, String)>,
) {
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
        let is_dir = file_type.is_dir();
        if ignore.is_ignored(&name, &rel, is_dir) {
            continue;
        }
        if is_dir {
            collect_files(&path, &rel, ignore, out);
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

    #[test]
    fn gitignore_filters_dirs_globs_and_names_plus_extra_defaults() {
        let tmp = TempDir::new("gitignore");
        tmp.write(
            ".gitignore",
            b"# comentario\nlogs/\n*.log\nsecret.txt\n/onlyroot.txt\n",
        );
        tmp.write("src/main.rs", b"fn main() {}\n");
        tmp.write("logs/app.txt", b"log\n");
        tmp.write("src/debug.log", b"log\n");
        tmp.write("secret.txt", b"shh\n");
        tmp.write("src/secret.txt", b"shh\n");
        tmp.write("onlyroot.txt", b"ignored\n");
        tmp.write("src/onlyroot.txt", b"kept\n");
        tmp.write(".venv/lib/site.py", b"x\n");
        tmp.write("__pycache__/mod.pyc", b"x\n");
        tmp.write("build/out.o", b"x\n");
        tmp.write("out/app.js", b"x\n");
        tmp.write("vendor/pkg.go", b"x\n");

        let files = search_files(&tmp.path, "", 50);
        let rels: Vec<&str> = files.iter().map(|m| m.rel_path.as_str()).collect();
        assert_eq!(rels, vec![".gitignore", "src/main.rs", "src/onlyroot.txt"]);

        let tree = build_visible_tree(&tmp.path, &HashSet::new(), 50);
        let names: Vec<&str> = tree.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["src", ".gitignore"]);
    }

    #[test]
    fn search_text_skips_binary_files_via_header_sniff() {
        let tmp = TempDir::new("binary_sniff");
        let text_path = tmp.write("ok.txt", b"needle in text\n");
        let mut bin = vec![b'x'; 200];
        bin[..6].copy_from_slice(b"needle");
        bin[100] = 0;
        let bin_path = tmp.write("blob.bin", &bin);
        let empty_path = tmp.write("empty.txt", b"");

        assert!(is_likely_binary(&bin_path).unwrap());
        assert!(!is_likely_binary(&text_path).unwrap());
        assert!(!is_likely_binary(&empty_path).unwrap());

        let matches = search_text(&tmp.path, "needle", 10);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].rel_path, "ok.txt");
    }

    #[test]
    fn search_files_normalizes_backslash_queries() {
        let tmp = TempDir::new("backslash");
        tmp.write("src/main.rs", b"fn main() {}\n");
        tmp.write("src/lib.rs", b"pub fn lib() {}\n");

        let matches = search_files(&tmp.path, r"src\main.rs", 10);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].rel_path, "src/main.rs");
    }
}
