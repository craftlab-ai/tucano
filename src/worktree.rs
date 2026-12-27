//! Isolated Git worktree management for parallel agent tasks (Orca-style).

use std::path::{Path, PathBuf};
use std::process::Stdio;

use chrono::Local;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub branch: String,
    pub base_branch: String,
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

/// Parses `git worktree list --porcelain` into `(path, optional branch)` entries.
#[cfg(test)]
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

async fn run_git(cwd: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.output()
        .await
        .map_err(|e| format!("Falha ao executar git {}: {}", args.join(" "), e))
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

    let stamp = Local::now().format("%H%M%S").to_string();
    let slug = format!("{}-{}", sanitize_slug(&task_name), stamp);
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

    Ok(WorktreeInfo {
        path: dest,
        branch,
        base_branch,
    })
}

pub async fn merge_worktree(repo_path: PathBuf, branch: String) -> Result<String, String> {
    let out = run_git(&repo_path, &["merge", "--no-ff", &branch]).await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!(
            "Conflito ou erro ao mesclar '{}': {}",
            branch, detail
        ));
    }
    Ok(format!("Branch '{}' mesclada com sucesso.", branch))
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
}
