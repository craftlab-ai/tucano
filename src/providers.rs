//! Detecção e metadados de provedores CLI oficiais BYOS (Bring Your Own Subscription).
//!
//! Usa exclusivamente caminhos oficiais no `PATH` (nunca lê credenciais internas).
//! O motor padrão completo é `Antigravity` (`agy acp --stdio`); demais CLIs
//! oficiais (`claude`, `codex`, `gemini`) são detectadas em tempo real.

use std::path::PathBuf;

use crate::agy::find_agy_binary;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentProvider {
    Antigravity,
    ClaudeCode,
    Codex,
    GeminiCli,
}

impl AgentProvider {
    pub const ALL: [Self; 4] = [
        Self::Antigravity,
        Self::ClaudeCode,
        Self::Codex,
        Self::GeminiCli,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Antigravity => "Google Antigravity (ACP)",
            Self::ClaudeCode => "Claude Code CLI",
            Self::Codex => "OpenAI Codex CLI",
            Self::GeminiCli => "Gemini CLI",
        }
    }

    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini",
        }
    }

    pub fn execution_supported(&self) -> bool {
        matches!(self, Self::Antigravity)
    }

    pub fn status_badge(&self, installed: bool) -> &'static str {
        if !installed {
            "Não encontrado"
        } else if self.execution_supported() {
            "Ativo · ACP oficial"
        } else {
            "Detectado · execução em breve"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    pub provider: AgentProvider,
    pub binary_path: Option<PathBuf>,
}

impl ProviderStatus {
    pub fn is_installed(&self) -> bool {
        self.binary_path.is_some()
    }
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(target_os = "windows") {
        &["exe", "cmd", "bat", ""]
    } else {
        &[""]
    };
    for dir in std::env::split_paths(&path_var) {
        for ext in exts {
            let candidate = if ext.is_empty() {
                dir.join(bin)
            } else {
                dir.join(format!("{}.{}", bin, ext))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn detect_provider(provider: AgentProvider) -> ProviderStatus {
    let binary_path = match provider {
        AgentProvider::Antigravity => find_agy_binary(),
        other => find_in_path(other.binary_name()),
    };
    ProviderStatus {
        provider,
        binary_path,
    }
}

pub fn detect_installed_providers() -> Vec<ProviderStatus> {
    AgentProvider::ALL.into_iter().map(detect_provider).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_metadata_is_consistent() {
        assert_eq!(AgentProvider::ALL.len(), 4);
        assert_eq!(AgentProvider::Antigravity.binary_name(), "agy");
        assert_eq!(AgentProvider::ClaudeCode.binary_name(), "claude");
        assert_eq!(AgentProvider::Codex.binary_name(), "codex");
        assert_eq!(AgentProvider::GeminiCli.binary_name(), "gemini");
    }

    #[test]
    fn detect_installed_providers_returns_all_entries() {
        let list = detect_installed_providers();
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].provider, AgentProvider::Antigravity);
    }

    #[test]
    fn provider_execution_support_and_badges_are_honest() {
        assert!(AgentProvider::Antigravity.execution_supported());
        assert!(!AgentProvider::ClaudeCode.execution_supported());
        assert!(!AgentProvider::Codex.execution_supported());
        assert!(!AgentProvider::GeminiCli.execution_supported());

        assert_eq!(
            AgentProvider::Antigravity.status_badge(true),
            "Ativo · ACP oficial"
        );
        assert_eq!(
            AgentProvider::Antigravity.status_badge(false),
            "Não encontrado"
        );
        assert_eq!(
            AgentProvider::ClaudeCode.status_badge(true),
            "Detectado · execução em breve"
        );
        assert_eq!(
            AgentProvider::Codex.status_badge(false),
            "Não encontrado"
        );
    }
}
