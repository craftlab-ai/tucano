//! Official Google Antigravity CLI (`agy`) helper.
//!
//! Covers binary discovery, quota checks (`agy usage`), fallback model list
//! (`agy models`), and interactive Google OAuth login/logout (`agy login`/`logout`).
//! Interactive streaming conversations run over ACP in `src/acp.rs`.

use std::path::{Path, PathBuf};
use std::process::Stdio;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyModel {
    pub id: String,
    pub label: String,
    pub family: String,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyModelFamily {
    pub name: String,
    pub acp_value: String,
    pub variants: Vec<AgyModel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyQuota {
    pub bucket: String,
    pub window: String,
    pub remaining: String,
    pub resets_at: String,
}

pub fn effort_label_pt(effort: &str) -> &'static str {
    match effort.to_ascii_lowercase().as_str() {
        "low" => "Baixo",
        "medium" => "Médio",
        "high" => "Alto",
        "xhigh" => "Extra",
        _ => "Padrão",
    }
}

fn effort_rank(effort: Option<&str>) -> usize {
    match effort.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("low") => 0,
        Some("medium") => 1,
        Some("high") => 2,
        Some("xhigh") => 3,
        Some(_) => 4,
        None => 5,
    }
}

pub fn find_agy_binary() -> Option<PathBuf> {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data)
            .join("agy")
            .join("bin")
            .join("agy.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["agy.exe", "agy.cmd", "agy"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

fn split_family_and_effort(label: &str) -> (String, Option<String>) {
    for effort in ["Low", "Medium", "High", "XHigh"] {
        let suffix = format!(" ({})", effort);
        if let Some(family) = label.strip_suffix(&suffix) {
            return (family.trim().to_string(), Some(effort.to_string()));
        }
    }
    (label.trim().to_string(), None)
}

fn derive_acp_value(model_id: &str, effort: Option<&str>) -> String {
    if let Some(eff) = effort {
        let suffix = format!("-{}", eff.to_ascii_lowercase());
        if let Some(base) = model_id.strip_suffix(&suffix) {
            return base.to_string();
        }
    }
    model_id.to_string()
}

pub fn parse_models(raw: &str) -> Vec<AgyModelFamily> {
    let mut families: Vec<AgyModelFamily> = Vec::new();

    for line in raw.lines() {
        let line = line.trim();
        let Some((id, label)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        let label = label.trim();
        if id.is_empty() || label.is_empty() {
            continue;
        }

        let (family, effort) = split_family_and_effort(label);
        let acp_value = derive_acp_value(id, effort.as_deref());
        let model = AgyModel {
            id: id.to_string(),
            label: label.to_string(),
            family: family.clone(),
            effort,
        };

        if let Some(existing) = families.iter_mut().find(|f| f.name == family) {
            existing.variants.push(model);
        } else {
            families.push(AgyModelFamily {
                name: family,
                acp_value,
                variants: vec![model],
            });
        }
    }

    for fam in &mut families {
        fam.variants
            .sort_by_key(|m| effort_rank(m.effort.as_deref()));
    }

    families
}

pub fn parse_usage(raw: &str) -> Vec<AgyQuota> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains('\t') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').map(str::trim).collect();
        if cols.len() >= 3 && !cols[0].is_empty() {
            out.push(AgyQuota {
                bucket: cols[0].to_string(),
                window: cols[1].to_string(),
                remaining: cols[2].to_string(),
                resets_at: cols.get(3).copied().unwrap_or("").to_string(),
            });
        }
    }
    out
}

fn apply_hidden_window(cmd: &mut tokio::process::Command) {
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

fn interpret_models_output(
    success: bool,
    stdout: &str,
    stderr: &str,
) -> Result<Vec<AgyModelFamily>, String> {
    let families = parse_models(stdout);

    if families.is_empty() || !success {
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else if !success {
            "`agy models` encerrou com erro sem detalhes.".into()
        } else {
            "Nenhum modelo retornado. Verifique sua sessão com 'Entrar com Google'.".into()
        };
        return Err(detail);
    }

    Ok(families)
}

fn interpret_usage_output(
    success: bool,
    stdout: &str,
    stderr: &str,
) -> Result<Vec<AgyQuota>, String> {
    let quotas = parse_usage(stdout);

    if quotas.is_empty() || !success {
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else if !success {
            "`agy usage` encerrou com erro sem detalhes.".into()
        } else {
            "Cota indisponível (verifique se está conectado via `agy login`).".into()
        };
        return Err(detail);
    }

    Ok(quotas)
}

pub async fn fetch_models() -> Result<Vec<AgyModelFamily>, String> {
    let Some(bin) = find_agy_binary() else {
        return Err(
            "CLI oficial 'agy' não encontrada. Instale o Antigravity CLI para usar sua assinatura."
                .into(),
        );
    };

    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("models")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_hidden_window(&mut cmd);

    let out = cmd
        .output()
        .await
        .map_err(|e| format!("Falha ao executar `agy models`: {}", e))?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    interpret_models_output(out.status.success(), &stdout, &stderr)
}

pub async fn fetch_usage() -> Result<Vec<AgyQuota>, String> {
    let Some(bin) = find_agy_binary() else {
        return Err("CLI 'agy' não encontrada.".into());
    };

    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("usage")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_hidden_window(&mut cmd);

    let out = cmd
        .output()
        .await
        .map_err(|e| format!("Falha ao executar `agy usage`: {}", e))?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    interpret_usage_output(out.status.success(), &stdout, &stderr)
}

pub fn launch_login() -> Result<(), String> {
    let bin = find_agy_binary().ok_or_else(|| "CLI 'agy' não encontrada.".to_string())?;
    launch_interactive(&bin, "login")
}

pub fn launch_logout() -> Result<(), String> {
    let bin = find_agy_binary().ok_or_else(|| "CLI 'agy' não encontrada.".to_string())?;
    launch_interactive(&bin, "logout")
}

pub fn build_launch_interactive_script(bin: &Path, subcommand: &str) -> String {
    let escaped_bin = bin.to_string_lossy().replace('\'', "''");
    let escaped_sub = subcommand.replace('\'', "''");
    format!("& '{}' '{}'", escaped_bin, escaped_sub)
}

fn encode_powershell_command(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = String::with_capacity(((bytes.len() + 2) / 3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

fn launch_interactive(bin: &Path, subcommand: &str) -> Result<(), String> {
    let script = build_launch_interactive_script(bin, subcommand);
    let encoded = encode_powershell_command(&script);
    std::process::Command::new("cmd")
        .args([
            "/C",
            "start",
            "Antigravity CLI",
            "powershell",
            "-NoExit",
            "-EncodedCommand",
            &encoded,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Falha ao abrir janela para `agy {}`: {}", subcommand, e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_groups_models() {
        let sample = "\
Fetching available models...
gemini-4-neon-high\tGemini Neon (High)
gemini-4-neon-xhigh\tGemini Neon (XHigh)
gemini-4-neon-medium\tGemini Neon (Medium)
gemini-4-neon-low\tGemini Neon (Low)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
claude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)
";
        let families = parse_models(sample);
        assert_eq!(families.len(), 3);
        assert_eq!(families[0].name, "Gemini Neon");
        assert_eq!(families[0].acp_value, "gemini-4-neon");
        let efforts: Vec<Option<&str>> = families[0]
            .variants
            .iter()
            .map(|m| m.effort.as_deref())
            .collect();
        assert_eq!(
            efforts,
            vec![Some("Low"), Some("Medium"), Some("High"), Some("XHigh")]
        );
        assert_eq!(families[1].name, "Orchestrator (Neon)");
        assert_eq!(families[1].acp_value, "gemini-pro-orchestrator-neon");
        assert_eq!(families[1].variants[0].effort, None);
        assert_eq!(families[2].name, "Claude Sonnet 5.5");
        assert_eq!(families[2].acp_value, "claude-sonnet-5-5");
    }

    #[test]
    fn parses_usage_tsv() {
        let sample = "\
Gemini Models\tWeekly Limit Remaining\t66%\t2026-12-26T22:08:10Z
Gemini Models\tFive Hour Limit Remaining\t92%\t2026-12-26T12:06:41Z
Claude and GPT models\tWeekly Limit Remaining\t0%\t2026-12-31T19:16:00Z
Claude and GPT models\tFive Hour Limit Remaining\tdisabled\t
";
        let quotas = parse_usage(sample);
        assert_eq!(quotas.len(), 4);
        assert_eq!(quotas[0].bucket, "Gemini Models");
        assert_eq!(quotas[0].remaining, "66%");
        assert_eq!(quotas[1].remaining, "92%");
        assert_eq!(quotas[3].remaining, "disabled");
        assert_eq!(quotas[3].resets_at, "");
    }

    #[test]
    fn builds_escaped_launch_interactive_script_and_encoded_command() {
        let bin = Path::new(r"C:\Users\O'Connor\App Data\%TEMP%\a&b\agy.exe");
        let script = build_launch_interactive_script(bin, "login");
        assert_eq!(
            script,
            r"& 'C:\Users\O''Connor\App Data\%TEMP%\a&b\agy.exe' 'login'"
        );
        let encoded = encode_powershell_command(&script);
        assert!(!encoded.is_empty());
        assert!(encoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='));
    }

    #[test]
    fn interprets_cli_errors_and_stdout_diagnostics() {
        let err_usage = interpret_usage_output(false, "Erro: sessão expirada", "").unwrap_err();
        assert_eq!(err_usage, "Erro: sessão expirada");

        let err_usage_empty = interpret_usage_output(false, "", "").unwrap_err();
        assert!(err_usage_empty.contains("erro"));

        let err_models_failed =
            interpret_models_output(false, "id\tlabel", "falha de rede").unwrap_err();
        assert_eq!(err_models_failed, "falha de rede");
    }
}
