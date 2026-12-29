//! Isolated Git worktree management for parallel agent tasks (Orca-style).

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::Local;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_HYDRATE_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_WORKTREEINCLUDE_BYTES: u64 = 1024 * 1024;
const DEFAULT_ENV_INCLUDES: [&str; 2] = [".env", ".env.local"];

static WORKTREE_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub branch: String,
    pub base_branch: String,
    pub bootstrap: crate::workspace_config::WorktreeBootstrapReport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalWorktree {
    pub path: PathBuf,
    pub branch: Option<String>,
}

/// Converts a free-form task name into a safe Git branch/folder slug.
pub fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        let mapped = match ch {
            'a'..='z' | '0'..='9' => Some(ch),
            'A'..='Z' => Some(ch.to_ascii_lowercase()),
            'á' | 'à' | 'ã' | 'â' | 'Á' | 'À' | 'Ã' | 'Â' => Some('a'),
            'é' | 'è' | 'ê' | 'É' | 'È' | 'Ê' => Some('e'),
            'í' | 'ì' | 'î' | 'Í' | 'Ì' | 'Î' => Some('i'),
            'ó' | 'ò' | 'õ' | 'ô' | 'Ó' | 'Ò' | 'Õ' | 'Ô' => Some('o'),
            'ú' | 'ù' | 'û' | 'Ú' | 'Ù' | 'Û' => Some('u'),
            'ç' | 'Ç' => Some('c'),
            '-' | '_' | ' ' | '/' | '\\' | '.' => None,
            _ => None,
        };
        if let Some(c) = mapped {
            out.push(c);
            last_dash = false;
        } else if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "tarefa".into()
    } else {
        trimmed
    }
}

fn short_fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08x}", (hash & 0xffff_ffff) as u32)
}

/// Returns the external base directory where Tucano keeps worktrees for `repo_path`.
pub fn worktree_base_dir(repo_path: &Path) -> PathBuf {
    let root = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("Tucano").join("worktrees"))
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(|v| PathBuf::from(v).join(".tucano").join("worktrees"))
        })
        .unwrap_or_else(|| std::env::temp_dir().join("tucano-worktrees"));

    let repo_name = repo_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_slug)
        .unwrap_or_else(|| "repo".into());
    let key = repo_path.to_string_lossy().to_ascii_lowercase();
    let hash = short_fnv1a_hex(&key);
    root.join(format!("{}-{}", repo_name, hash))
}

/// Generates a collision-resistant worktree slug with date, time and atomic sequence.
fn next_worktree_slug(task_name: &str) -> String {
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let seq = WORKTREE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{}", sanitize_slug(task_name), stamp, seq)
}

pub fn normalize_path_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(target_os = "windows")]
    {
        let mut s = resolved.to_string_lossy().replace('/', "\\");
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            s = stripped.to_string();
        }
        s = s.to_ascii_lowercase();
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        s
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut s = resolved.to_string_lossy().into_owned();
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
        s
    }
}

/// Parses `git worktree list --porcelain` into `(path, optional branch)` entries.
#[allow(dead_code)]
pub fn parse_worktree_list_porcelain(raw: &str) -> Vec<(PathBuf, Option<String>)> {
    let mut out = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_branch: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(path) = cur_path.take() {
                out.push((path, cur_branch.take()));
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("worktree ") {
            if let Some(path) = cur_path.take() {
                out.push((path, cur_branch.take()));
            }
            cur_path = Some(PathBuf::from(rest.trim()));
            cur_branch = None;
        } else if let Some(rest) = trimmed.strip_prefix("branch ") {
            let short = rest
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(rest.trim())
                .to_string();
            cur_branch = Some(short);
        }
    }
    if let Some(path) = cur_path.take() {
        out.push((path, cur_branch.take()));
    }
    out
}

/// Filters parsed `git worktree list --porcelain` entries to orphan Tucano worktrees
/// (branch `tucano/*` or located under `base_dir`) that are not present in `known_paths`.
#[allow(dead_code)]
pub fn filter_orphan_tucano_worktrees(
    entries: &[(PathBuf, Option<String>)],
    base_dir: &Path,
    known_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let known: HashSet<String> = known_paths.iter().map(|p| normalize_path_key(p)).collect();
    let base_key = normalize_path_key(base_dir);
    let sep = std::path::MAIN_SEPARATOR;
    let base_prefix = if base_key.ends_with('\\') || base_key.ends_with('/') {
        base_key
    } else {
        format!("{}{}", base_key, sep)
    };

    entries
        .iter()
        .filter_map(|(path, branch)| {
            let is_tucano_branch = branch.as_deref().is_some_and(|b| b.starts_with("tucano/"));
            let key = normalize_path_key(path);
            let is_under_base = key.starts_with(&base_prefix);
            if (is_tucano_branch || is_under_base) && !known.contains(&key) {
                Some(path.clone())
            } else {
                None
            }
        })
        .collect()
}

/// Lists orphan Tucano worktrees reported by Git for `repo_root` that are not tracked in `known_paths`.
#[allow(dead_code)]
pub async fn list_orphan_tucano_worktrees(
    repo_root: &Path,
    known_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let Ok(out) = run_git(repo_root, &["worktree", "list", "--porcelain"]).await else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let entries = parse_worktree_list_porcelain(&raw);
    let base_dir = worktree_base_dir(repo_root);
    filter_orphan_tucano_worktrees(&entries, &base_dir, known_paths)
}

fn sanitize_relative_include_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    if trimmed.contains('\0') || trimmed.contains(':') {
        return None;
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                if seg.to_string_lossy() == ".." {
                    return None;
                }
                normalized.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    if normalized.as_os_str().is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn has_symlink_component(base: &Path, rel: &Path) -> bool {
    let mut cur = base.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

/// Copies safe untracked env files (`.env`, `.env.local`) and valid entries from
/// `<repo_path>/.worktreeinclude` into a newly created worktree.
/// Strictly rejects absolute/traversal paths, symlinks, files > 5 MiB, and existing targets.
pub fn hydrate_worktree_files(repo_path: &Path, wt_path: &Path) -> usize {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    for default_entry in DEFAULT_ENV_INCLUDES {
        if let Some(rel) = sanitize_relative_include_path(default_entry) {
            if seen.insert(rel.clone()) {
                candidates.push(rel);
            }
        }
    }

    let include_path = repo_path.join(".worktreeinclude");
    if let Ok(meta) = std::fs::symlink_metadata(&include_path) {
        if meta.is_file() && meta.len() <= MAX_WORKTREEINCLUDE_BYTES {
            if let Ok(raw) = std::fs::read_to_string(&include_path) {
                for line in raw.lines() {
                    if let Some(rel) = sanitize_relative_include_path(line) {
                        if seen.insert(rel.clone()) {
                            candidates.push(rel);
                        }
                    }
                }
            }
        }
    }

    let mut copied = 0usize;
    for rel in candidates {
        if has_symlink_component(repo_path, &rel) || has_symlink_component(wt_path, &rel) {
            continue;
        }
        let src = repo_path.join(&rel);
        let dst = wt_path.join(&rel);
        // Never overwrite an existing tracked or pre-existing file in the worktree.
        if dst.symlink_metadata().is_ok() {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&src) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_HYDRATE_FILE_BYTES {
            continue;
        }
        if let Some(parent) = dst.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                continue;
            }
        }
        if std::fs::copy(&src, &dst).is_ok() {
            copied += 1;
        }
    }
    copied
}

async fn run_git(cwd: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    tokio::time::timeout(GIT_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("Timeout (30s) ao executar git {}.", args.join(" ")))?
        .map_err(|e| format!("Falha ao executar git {}: {}", args.join(" "), e))
}

/// Lists non-main Git worktrees attached to `repo_path`.
pub async fn list_external_worktrees(repo_path: PathBuf) -> Result<Vec<ExternalWorktree>, String> {
    let out = run_git(&repo_path, &["worktree", "list", "--porcelain"]).await?;
    if !out.status.success() {
        return Ok(Vec::new());
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let main_key = normalize_path_key(&repo_path);
    let items = parse_worktree_list_porcelain(&raw)
        .into_iter()
        .filter(|(p, _)| normalize_path_key(p) != main_key)
        .map(|(path, branch)| ExternalWorktree { path, branch })
        .collect();
    Ok(items)
}

pub async fn current_branch(repo_path: PathBuf) -> Result<String, String> {
    let out = run_git(&repo_path, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "Não foi possível obter a branch atual.".into()
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub async fn create_worktree(repo_path: PathBuf, task_name: String) -> Result<WorktreeInfo, String> {
    let check = run_git(&repo_path, &["rev-parse", "--verify", "HEAD"]).await?;
    if !check.status.success() {
        return Err("O repositório precisa ser um Git válido com pelo menos 1 commit para criar worktree.".into());
    }

    let base_branch = current_branch(repo_path.clone())
        .await
        .unwrap_or_else(|_| "HEAD".into());

    let slug = next_worktree_slug(&task_name);
    let branch = format!("tucano/{}", slug);
    let base_dir = worktree_base_dir(&repo_path);
    std::fs::create_dir_all(&base_dir)
        .map_err(|e| format!("Falha ao criar diretório de worktrees '{}': {}", base_dir.display(), e))?;
    let dest = base_dir.join(&slug);
    let dest_str = dest.to_string_lossy().into_owned();

    let out = run_git(&repo_path, &["worktree", "add", "-b", &branch, &dest_str, "HEAD"]).await?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("Falha ao criar worktree: {}", err));
    }

    let repo_for_hydrate = repo_path.clone();
    let dest_for_hydrate = dest.clone();
    let bootstrap = tokio::task::spawn_blocking(move || {
        let copied = hydrate_worktree_files(&repo_for_hydrate, &dest_for_hydrate);
        crate::workspace_config::bootstrap_workspace_config(
            &repo_for_hydrate,
            &dest_for_hydrate,
            copied,
        )
    })
    .await
    .unwrap_or_default();

    Ok(WorktreeInfo {
        path: dest,
        branch,
        base_branch,
        bootstrap,
    })
}

pub fn parse_conflict_files(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub async fn merge_worktree(repo_path: PathBuf, branch: String) -> Result<String, String> {
    merge_worktree_into(repo_path, branch, None).await
}

#[allow(dead_code)]
pub async fn merge_worktree_into(
    repo_path: PathBuf,
    branch: String,
    base_branch: Option<String>,
) -> Result<String, String> {
    let status = run_git(&repo_path, &["status", "--porcelain"]).await?;
    if !status.status.success() {
        let err = String::from_utf8_lossy(&status.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "Não foi possível verificar o estado do repositório antes da mesclagem.".into()
        } else {
            format!("Falha ao verificar status do repositório: {}", err)
        });
    }
    if !String::from_utf8_lossy(&status.stdout).trim().is_empty() {
        return Err(
            "O repositório principal possui alterações não commitadas. Faça commit ou stash antes de mesclar."
                .into(),
        );
    }

    if let Some(expected) = base_branch.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let current = current_branch(repo_path.clone()).await?;
        if current != expected {
            return Err(format!(
                "A branch atual ('{}') difere da branch base esperada ('{}'). Volte para '{}' antes de mesclar.",
                current, expected, expected
            ));
        }
    }

    let out = run_git(&repo_path, &["merge", "--no-ff", &branch]).await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        let merge_head = run_git(&repo_path, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).await;
        let (conflict_note, aborted_note) = if merge_head.is_ok_and(|o| o.status.success()) {
            let conflicts = run_git(&repo_path, &["diff", "--name-only", "--diff-filter=U"])
                .await
                .ok()
                .filter(|o| o.status.success())
                .map(|o| parse_conflict_files(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            let c_note = if conflicts.is_empty() {
                String::new()
            } else {
                format!(" Conflitos em: {}.", conflicts.join(", "))
            };
            let abort = run_git(&repo_path, &["merge", "--abort"]).await;
            let a_note = if abort.is_ok_and(|o| o.status.success()) {
                " Mesclagem abortada automaticamente para preservar o repositório."
            } else {
                " Não foi possível executar git merge --abort automaticamente."
            };
            (c_note, a_note)
        } else {
            (String::new(), "")
        };
        return Err(format!(
            "Conflito ou erro ao mesclar '{}': {}{}{}",
            branch, detail, conflict_note, aborted_note
        ));
    }
    Ok(format!("Branch '{}' mesclada com sucesso.", branch))
}

/// Extrai checks que falharam a partir da saída tabulada de `gh pr checks`.
pub fn parse_failed_pr_checks(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| {
            let lower = l.to_ascii_lowercase();
            lower.contains("\tfail\t")
                || lower.ends_with("\tfail")
                || lower.contains("fail")
        })
        .map(ToString::to_string)
        .collect()
}

/// Consulta checks de CI que falharam no PR atual via `gh pr checks`.
pub async fn fetch_failed_pr_checks(repo_path: PathBuf) -> Result<Vec<String>, String> {
    let mut cmd = tokio::process::Command::new("gh");
    cmd.args(["pr", "checks"])
        .current_dir(&repo_path)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::process_host::apply_no_window_std(cmd.as_std_mut());
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("Falha ao executar `gh pr checks`: {}", e))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let failed = parse_failed_pr_checks(&stdout);
    if !failed.is_empty() {
        return Ok(failed);
    }
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "Nenhum PR ativo ou falha ao consultar checks.".into()
        } else {
            stderr
        });
    }
    Ok(Vec::new())
}

pub async fn remove_worktree(
    repo_path: PathBuf,
    wt_path: PathBuf,
    branch: Option<String>,
    delete_branch: bool,
) -> Result<(), String> {
    let wt_str = wt_path.to_string_lossy().into_owned();
    let out = run_git(&repo_path, &["worktree", "remove", "--force", &wt_str]).await?;
    if !out.status.success() && wt_path.exists() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("Falha ao remover worktree: {}", err));
    }
    let _ = run_git(&repo_path, &["worktree", "prune"]).await;
    if delete_branch {
        if let Some(br) = branch {
            let _ = run_git(&repo_path, &["branch", "-d", &br]).await;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_slug_safely() {
        assert_eq!(sanitize_slug("Fix Auth / Bug #42!"), "fix-auth-bug-42");
        assert_eq!(sanitize_slug("Refatoração Única"), "refatoracao-unica");
        assert_eq!(sanitize_slug("   ///   "), "tarefa");
        assert!(sanitize_slug(&"a".repeat(80)).len() <= 32);
    }

    #[test]
    fn worktree_base_dir_is_outside_repo() {
        let repo = PathBuf::from(r"C:\Projetos\Tucano");
        let base = worktree_base_dir(&repo);
        assert!(!base.starts_with(&repo));
        assert!(base.to_string_lossy().contains("tucano-"));
        assert_eq!(base, worktree_base_dir(&repo));
    }

    #[test]
    fn parses_git_worktree_list_porcelain() {
        let sample = "\
worktree C:/repo/main
HEAD 1111111111111111111111111111111111111111
branch refs/heads/main

worktree C:/wt/fix-ui-120000
HEAD 2222222222222222222222222222222222222222
branch refs/heads/tucano/fix-ui-120000

worktree C:/wt/detached
HEAD 3333333333333333333333333333333333333333
detached
";
        let list = parse_worktree_list_porcelain(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].1.as_deref(), Some("main"));
        assert_eq!(list[1].1.as_deref(), Some("tucano/fix-ui-120000"));
        assert_eq!(list[2].1, None);
    }

    #[test]
    fn next_worktree_slug_is_unique_with_atomic_counter() {
        let first = next_worktree_slug("Nova Tarefa");
        let second = next_worktree_slug("Nova Tarefa");
        assert_ne!(first, second);
        let first_seq: u64 = first.rsplit('-').next().unwrap().parse().unwrap();
        let second_seq: u64 = second.rsplit('-').next().unwrap().parse().unwrap();
        assert!(second_seq > first_seq);
        assert!(first.starts_with("nova-tarefa-"));
        assert_eq!(first.split('-').count(), 5);
    }

    #[test]
    fn hydrate_worktree_files_copies_safe_entries_and_blocks_traversal_and_oversized() {
        static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);
        let root = std::env::temp_dir().join(format!(
            "tucano-wt-hydrate-test-{}-{}",
            std::process::id(),
            TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let wt = root.join("wt");
        std::fs::create_dir_all(repo.join("config")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();

        // Files outside repo (must never be copied via traversal).
        std::fs::write(root.join("secret.txt"), "TOP_SECRET").unwrap();

        // Default safe env files.
        std::fs::write(repo.join(".env"), "FOO=1\n").unwrap();
        std::fs::write(repo.join(".env.local"), "LOCAL=1\n").unwrap();

        // Tracked file already present in worktree (must not be overwritten).
        std::fs::write(repo.join("tracked.txt"), "repo-version").unwrap();
        std::fs::write(wt.join("tracked.txt"), "wt-version").unwrap();

        // Valid nested include file.
        std::fs::write(repo.join("config").join("local.json"), "{}").unwrap();

        // Oversized file (must be skipped).
        let big = vec![b'x'; (MAX_HYDRATE_FILE_BYTES as usize) + 1];
        std::fs::write(repo.join("big.bin"), big).unwrap();

        // .worktreeinclude with comments, blanks, valid, missing, traversal, absolute, and oversized entries.
        std::fs::write(
            repo.join(".worktreeinclude"),
            "# comment\n\nconfig/local.json\ntracked.txt\nmissing.env\n../secret.txt\nC:\\Windows\\win.ini\nbig.bin\n",
        )
        .unwrap();

        let copied = hydrate_worktree_files(&repo, &wt);
        assert_eq!(copied, 3);
        assert_eq!(std::fs::read_to_string(wt.join(".env")).unwrap(), "FOO=1\n");
        assert_eq!(
            std::fs::read_to_string(wt.join(".env.local")).unwrap(),
            "LOCAL=1\n"
        );
        assert_eq!(
            std::fs::read_to_string(wt.join("config").join("local.json")).unwrap(),
            "{}"
        );
        assert_eq!(
            std::fs::read_to_string(wt.join("tracked.txt")).unwrap(),
            "wt-version"
        );
        assert!(!wt.join("big.bin").exists());
        assert!(!wt.join("missing.env").exists());
        assert!(!wt.join("secret.txt").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn filters_orphan_tucano_worktrees_from_porcelain() {
        let base_dir = PathBuf::from(r"C:\wt");
        let sample = "\
worktree C:/repo/main
HEAD 1111111111111111111111111111111111111111
branch refs/heads/main

worktree C:/wt/known-1
HEAD 2222222222222222222222222222222222222222
branch refs/heads/tucano/known-1

worktree C:/wt/orphan-branch
HEAD 3333333333333333333333333333333333333333
branch refs/heads/tucano/orphan-branch

worktree C:/wt/orphan-detached
HEAD 4444444444444444444444444444444444444444
detached

worktree C:/other/manual-wt
HEAD 5555555555555555555555555555555555555555
branch refs/heads/feat/manual
";
        let entries = parse_worktree_list_porcelain(sample);
        let known = vec![PathBuf::from(r"C:\wt\known-1")];
        let orphans = filter_orphan_tucano_worktrees(&entries, &base_dir, &known);
        assert_eq!(
            orphans,
            vec![
                PathBuf::from("C:/wt/orphan-branch"),
                PathBuf::from("C:/wt/orphan-detached"),
            ]
        );
    }

    #[test]
    fn parses_unmerged_conflict_files() {
        let sample = "src/main.rs\n\n  src/worktree.rs  \r\n";
        assert_eq!(
            parse_conflict_files(sample),
            vec!["src/main.rs".to_string(), "src/worktree.rs".to_string()]
        );
    }

    #[test]
    fn parses_failed_pr_checks_output() {
        let sample = "CI / build\tpass\t1m20s\nCI / test\tfail\t45s\nlint\tpending\t0s\n";
        assert_eq!(
            parse_failed_pr_checks(sample),
            vec!["CI / test\tfail\t45s".to_string()]
        );
    }
}
