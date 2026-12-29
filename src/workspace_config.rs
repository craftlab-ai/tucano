//! Configuração por repositório para worktrees "quentes" (`.tucano.json`).
//!
//! Complementa o `.worktreeinclude` (em `src/worktree.rs`), permitindo:
//! - Copiar arquivos adicionais (`include_files`) com proteção anti-path-traversal.
//! - Compartilhar diretórios pesados (`shared_dirs`, ex.: `node_modules`) via junction/symlink.
//! - Definir `setup_command` executado automaticamente no ConPTY do novo worktree.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandPolicy {
    AutoApprove,
    AskUser,
    Block,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceConfig {
    pub setup_command: Option<String>,
    pub shared_dirs: Vec<String>,
    pub include_files: Vec<String>,
    pub auto_approve_commands: Vec<String>,
    pub blocked_commands: Vec<String>,
}

impl WorkspaceConfig {
    /// Avalia a política de autonomia para um comando ou título de permissão.
    /// `blocked_commands` sempre tem prioridade sobre `auto_approve_commands`.
    pub fn evaluate_command_policy(&self, cmd: &str) -> CommandPolicy {
        let normalized = cmd.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return CommandPolicy::AskUser;
        }
        if self.blocked_commands.iter().any(|rule| {
            let r = rule.trim().to_ascii_lowercase();
            !r.is_empty() && normalized.contains(&r)
        }) {
            return CommandPolicy::Block;
        }
        if self.auto_approve_commands.iter().any(|rule| {
            let r = rule.trim().to_ascii_lowercase();
            !r.is_empty() && normalized.starts_with(&r)
        }) {
            return CommandPolicy::AutoApprove;
        }
        CommandPolicy::AskUser
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeBootstrapReport {
    pub copied_files: usize,
    pub linked_dirs: usize,
    pub setup_command: Option<String>,
    pub warnings: Vec<String>,
}

impl WorktreeBootstrapReport {
    pub fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.copied_files > 0 {
            let label = if self.copied_files == 1 {
                "1 arquivo copiado".into()
            } else {
                format!("{} arquivos copiados", self.copied_files)
            };
            parts.push(label);
        }
        if self.linked_dirs > 0 {
            let label = if self.linked_dirs == 1 {
                "1 pasta compartilhada".into()
            } else {
                format!("{} pastas compartilhadas", self.linked_dirs)
            };
            parts.push(label);
        }
        if self.setup_command.is_some() {
            parts.push("setup iniciado".into());
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }
}

/// Valida que o caminho relativo não escapa da raiz do repositório (anti-path-traversal).
pub fn is_safe_relative_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return false;
    }
    let normalized = trimmed.replace('\\', "/");
    if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        return false;
    }
    let path = Path::new(&normalized);
    if path.is_absolute() {
        return false;
    }
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

/// Carrega `.tucano.json` da raiz do repositório, se existir.
pub fn load_workspace_config(repo_root: &Path) -> WorkspaceConfig {
    let cfg_path = repo_root.join(".tucano.json");
    let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
        return WorkspaceConfig::default();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return WorkspaceConfig::default();
    };
    let get_str = |k: &str| {
        val.get(k)
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let get_vec = |k: &str| {
        val.get(k)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    WorkspaceConfig {
        setup_command: get_str("setup_command"),
        shared_dirs: get_vec("shared_dirs"),
        include_files: get_vec("include_files"),
        auto_approve_commands: get_vec("auto_approve_commands"),
        blocked_commands: get_vec("blocked_commands"),
    }
}

fn create_dir_link(src: &Path, dst: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &dst.to_string_lossy(),
                &src.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Falha ao criar junction: {}", e))?;
        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "mklink /J retornou erro".into()
            } else {
                err
            })
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::os::unix::fs::symlink(src, dst)
            .map_err(|e| format!("Falha ao criar symlink: {}", e))
    }
}

/// Aplica `.tucano.json` sobre o worktree recém-criado, somando aos arquivos já hidratados.
pub fn bootstrap_workspace_config(
    repo_root: &Path,
    worktree_path: &Path,
    already_copied: usize,
) -> WorktreeBootstrapReport {
    let mut report = WorktreeBootstrapReport {
        copied_files: already_copied,
        ..WorktreeBootstrapReport::default()
    };
    let cfg = load_workspace_config(repo_root);

    let mut include_set = HashSet::new();
    for entry in &cfg.include_files {
        let norm = entry.trim().replace('\\', "/");
        if !is_safe_relative_path(&norm) || !include_set.insert(norm.clone()) {
            continue;
        }
        let src = repo_root.join(&norm);
        let dst = worktree_path.join(&norm);
        if !src.is_file() || dst.symlink_metadata().is_ok() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                report
                    .warnings
                    .push(format!("Falha ao preparar pasta para {}: {}", norm, e));
                continue;
            }
        }
        match std::fs::copy(&src, &dst) {
            Ok(_) => report.copied_files += 1,
            Err(e) => report
                .warnings
                .push(format!("Falha ao copiar {}: {}", norm, e)),
        }
    }

    let mut linked_set = HashSet::new();
    for dir in &cfg.shared_dirs {
        let norm = dir.trim().replace('\\', "/");
        if !is_safe_relative_path(&norm) || !linked_set.insert(norm.clone()) {
            continue;
        }
        let src: PathBuf = repo_root.join(&norm);
        let dst: PathBuf = worktree_path.join(&norm);
        if !src.is_dir() || dst.exists() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match create_dir_link(&src, &dst) {
            Ok(()) => report.linked_dirs += 1,
            Err(e) => report
                .warnings
                .push(format!("Falha ao compartilhar {}: {}", norm, e)),
        }
    }

    report.setup_command = cfg
        .setup_command
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        assert!(!is_safe_relative_path("../secret"));
        assert!(!is_safe_relative_path("a/../../b"));
        assert!(!is_safe_relative_path("C:/Windows/System32"));
        assert!(!is_safe_relative_path("/etc/passwd"));
        assert!(is_safe_relative_path("sub/dir/.env.local"));
    }

    #[test]
    fn bootstrap_reads_tucano_json_copies_files_and_exposes_setup_command() {
        let base = std::env::temp_dir().join(format!(
            "tucano-ws-cfg-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let repo = base.join("repo");
        let wt = base.join("wt");
        std::fs::create_dir_all(repo.join("config")).expect("create repo");
        std::fs::create_dir_all(&wt).expect("create wt");

        std::fs::write(repo.join("config/.env.local"), "DEBUG=1\n").expect("write nested env");
        std::fs::write(
            repo.join(".tucano.json"),
            r#"{"setup_command":"cargo check","include_files":["config/.env.local","../escape.txt"]}"#,
        )
        .expect("write tucano.json");

        let report = bootstrap_workspace_config(&repo, &wt, 1);
        assert_eq!(report.copied_files, 2);
        assert_eq!(report.setup_command.as_deref(), Some("cargo check"));
        assert_eq!(
            std::fs::read_to_string(wt.join("config/.env.local")).expect("copied nested"),
            "DEBUG=1\n"
        );
        assert!(report
            .summary()
            .as_deref()
            .is_some_and(|s| s.contains("2 arquivos copiados") && s.contains("setup iniciado")));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn command_policy_prioritizes_block_over_auto_approve() {
        let cfg = WorkspaceConfig {
            auto_approve_commands: vec!["cargo check".into(), "git push".into()],
            blocked_commands: vec!["git push --force".into(), "rm -rf".into()],
            ..Default::default()
        };
        assert_eq!(
            cfg.evaluate_command_policy("cargo check --all-targets"),
            CommandPolicy::AutoApprove
        );
        assert_eq!(
            cfg.evaluate_command_policy("git push --force origin main"),
            CommandPolicy::Block
        );
        assert_eq!(
            cfg.evaluate_command_policy("rm -rf target"),
            CommandPolicy::Block
        );
        assert_eq!(
            cfg.evaluate_command_policy("cargo publish"),
            CommandPolicy::AskUser
        );
    }
}
