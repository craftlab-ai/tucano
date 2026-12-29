//! Official Google Antigravity CLI (`agy`) helper.
//!
//! Covers binary discovery, quota checks (`agy usage`), fallback model list
//! (`agy models`), and interactive Google OAuth login/logout (`agy login`/`logout`).
//! Interactive streaming conversations run over ACP in `src/acp.rs`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use chrono::{DateTime, Utc};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const AGY_CLI_TIMEOUT: Duration = Duration::from_secs(15);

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaStatus {
    /// Percentual restante normalizado em `0..=100`.
    Percentage(u8),
    /// Cota desabilitada pela assinatura ou provedor.
    Disabled,
    /// Formato não reconhecido (fallback seguro preservando o texto original).
    Unknown(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaLevel {
    /// >= 60% restante (saudável / verde)
    Healthy,
    /// 35%..=59% restante (atenção / alerta suave)
    Moderate,
    /// 15%..=34% restante (alerta / accent)
    Warning,
    /// 0%..=14% restante (crítico / vermelho)
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedQuota {
    pub label: String,
    pub status: QuotaStatus,
    pub reset_label: Option<String>,
    pub raw_fallback: String,
}

impl FormattedQuota {
    pub fn level(&self) -> Option<QuotaLevel> {
        match self.status {
            QuotaStatus::Percentage(pct) => Some(quota_level_for_pct(pct)),
            QuotaStatus::Disabled | QuotaStatus::Unknown(_) => None,
        }
    }
}

pub fn quota_level_for_pct(pct: u8) -> QuotaLevel {
    match pct {
        60..=100 => QuotaLevel::Healthy,
        35..=59 => QuotaLevel::Moderate,
        15..=34 => QuotaLevel::Warning,
        _ => QuotaLevel::Critical,
    }
}

pub fn format_quota_label(bucket: &str, window: &str) -> String {
    let b_trim = bucket.trim();
    let b_lower = b_trim.to_ascii_lowercase();
    let bucket_pt = if b_lower.contains("claude") && b_lower.contains("gpt") {
        "Claude / GPT"
    } else if b_lower.contains("gemini") {
        "Gemini"
    } else if b_lower.contains("claude") {
        "Claude"
    } else if b_lower.contains("gpt") || b_lower.contains("openai") {
        "GPT"
    } else {
        b_trim
    };

    let w_trim = window.trim();
    let w_lower = w_trim.to_ascii_lowercase();
    let window_pt = if w_lower.contains("weekly") || w_lower.contains("week") {
        "Semanal"
    } else if w_lower.contains("five hour")
        || w_lower.contains("5 hour")
        || w_lower.contains("5-hour")
        || w_lower == "5h"
        || w_lower.contains("5h ")
    {
        "Janela 5h"
    } else if w_lower.contains("daily") || w_lower.contains("24 hour") || w_lower.contains("24h") {
        "Diária"
    } else if w_lower.contains("hourly") || w_lower.contains("1 hour") || w_lower.contains("one hour")
    {
        "Por hora"
    } else if w_lower.contains("monthly") || w_lower.contains("month") {
        "Mensal"
    } else {
        w_trim
    };

    match (bucket_pt.is_empty(), window_pt.is_empty()) {
        (false, false) => format!("{} · {}", bucket_pt, window_pt),
        (false, true) => bucket_pt.to_string(),
        (true, false) => window_pt.to_string(),
        (true, true) => "Cota".to_string(),
    }
}

pub fn parse_quota_status(remaining: &str) -> QuotaStatus {
    let s = remaining.trim();
    if s.eq_ignore_ascii_case("disabled")
        || s.eq_ignore_ascii_case("desabilitado")
        || s.eq_ignore_ascii_case("desabilitada")
        || s.eq_ignore_ascii_case("desativado")
    {
        return QuotaStatus::Disabled;
    }

    if let Some(num_str) = s.strip_suffix('%') {
        let num_str = num_str.trim();
        if let Ok(pct) = num_str.parse::<u16>() {
            return QuotaStatus::Percentage(pct.min(100) as u8);
        }
        if let Ok(pct) = num_str.parse::<f32>() {
            if pct.is_finite() && pct >= 0.0 {
                return QuotaStatus::Percentage((pct.round() as u32).min(100) as u8);
            }
        }
    }

    QuotaStatus::Unknown(s.to_string())
}

fn strip_reset_prefix(s: &str) -> &str {
    match s.get(..6) {
        Some(prefix) if prefix.eq_ignore_ascii_case("reset ") => s[6..].trim(),
        _ => s,
    }
}

pub fn format_reset_remaining(resets_at: &str, now: DateTime<Utc>) -> Option<String> {
    let raw = resets_at.trim();
    if raw.is_empty() {
        return None;
    }

    let cleaned = raw.trim_matches(|c| c == '(' || c == ')').trim();
    let iso = strip_reset_prefix(cleaned);

    match DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => {
            let target = dt.with_timezone(&Utc);
            let secs = (target - now).num_seconds();
            if secs <= 0 {
                return Some("Reinicia em breve".to_string());
            }
            let days = secs / 86_400;
            let hours = (secs % 86_400) / 3_600;
            let mins = (secs % 3_600) / 60;

            let text = if days > 0 {
                if hours > 0 {
                    format!("Reinicia em {}d {}h", days, hours)
                } else {
                    format!("Reinicia em {}d", days)
                }
            } else if hours > 0 {
                if mins > 0 {
                    format!("Reinicia em {}h {}m", hours, mins)
                } else {
                    format!("Reinicia em {}h", hours)
                }
            } else if mins > 0 {
                format!("Reinicia em {}m", mins)
            } else {
                "Reinicia em <1m".to_string()
            };
            Some(text)
        }
        Err(_) => Some(format!("Reinício: {}", raw)),
    }
}

pub fn format_quota(quota: &AgyQuota, now: DateTime<Utc>) -> FormattedQuota {
    let raw_fallback = if quota.resets_at.trim().is_empty() {
        format!("{} — {}: {}", quota.bucket, quota.window, quota.remaining)
    } else {
        format!(
            "{} — {}: {} (reset {})",
            quota.bucket, quota.window, quota.remaining, quota.resets_at
        )
    };
    FormattedQuota {
        label: format_quota_label(&quota.bucket, &quota.window),
        status: parse_quota_status(&quota.remaining),
        reset_label: format_reset_remaining(&quota.resets_at, now),
        raw_fallback,
    }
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

pub fn parse_usage_line(line: &str) -> Option<AgyQuota> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.contains('\t') {
        let cols: Vec<&str> = trimmed.split('\t').map(str::trim).collect();
        if cols.len() >= 3 && !cols[0].is_empty() {
            return Some(AgyQuota {
                bucket: cols[0].to_string(),
                window: cols[1].to_string(),
                remaining: cols[2].to_string(),
                resets_at: cols.get(3).copied().unwrap_or("").to_string(),
            });
        }
        return None;
    }

    // Fallback para linhas textuais (ex.: "Gemini Models - Weekly Limit Remaining: 63% (reset 2027-01-02T22:08:10Z)")
    let (bucket, rest) = trimmed
        .split_once(" — ")
        .or_else(|| trimmed.split_once(" - "))?;
    let (window, value_part) = rest.split_once(": ")?;
    let bucket = bucket.trim();
    let window = window.trim();
    let value_part = value_part.trim();
    if bucket.is_empty() || window.is_empty() || value_part.is_empty() {
        return None;
    }

    let (remaining, resets_at) = if let Some(idx) = value_part.find('(') {
        let rem = value_part[..idx].trim();
        let paren = value_part[idx..].trim().trim_matches(|c| c == '(' || c == ')').trim();
        let reset_val = strip_reset_prefix(paren);
        (rem, reset_val)
    } else {
        (value_part, "")
    };

    if matches!(parse_quota_status(remaining), QuotaStatus::Unknown(_)) {
        return None;
    }

    Some(AgyQuota {
        bucket: bucket.to_string(),
        window: window.to_string(),
        remaining: remaining.to_string(),
        resets_at: resets_at.to_string(),
    })
}

pub fn parse_usage(raw: &str) -> Vec<AgyQuota> {
    raw.lines().filter_map(parse_usage_line).collect()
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_hidden_window(&mut cmd);

    let out = tokio::time::timeout(AGY_CLI_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "Tempo esgotado executando `agy models` (15s).".to_string())?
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_hidden_window(&mut cmd);

    let out = tokio::time::timeout(AGY_CLI_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "Tempo esgotado executando `agy usage` (15s).".to_string())?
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
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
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

#[cfg(target_os = "windows")]
fn windows_system_exe(relative: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(relative)
}

fn launch_interactive(bin: &Path, subcommand: &str) -> Result<(), String> {
    let script = build_launch_interactive_script(bin, subcommand);
    let encoded = encode_powershell_command(&script);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let cmd_exe = windows_system_exe("cmd.exe");
        let ps_exe = windows_system_exe(r"WindowsPowerShell\v1.0\powershell.exe");
        std::process::Command::new(cmd_exe)
            .args([
                "/C",
                "start",
                "Antigravity CLI",
                &ps_exe.to_string_lossy(),
                "-EncodedCommand",
                &encoded,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Falha ao abrir janela para `agy {}`: {}", subcommand, e))?;
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = encoded;
        Err(format!(
            "Login interativo via janela não suportado nesta plataforma para `agy {}`.",
            subcommand
        ))
    }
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

    #[test]
    fn formats_known_quotas_in_pt_br_with_levels_and_humanized_reset() {
        let now = DateTime::parse_from_rfc3339("2026-12-28T03:08:10Z")
            .unwrap()
            .with_timezone(&Utc);

        let weekly = AgyQuota {
            bucket: "Gemini Models".into(),
            window: "Weekly Limit Remaining".into(),
            remaining: "63%".into(),
            resets_at: "2027-01-02T22:08:10Z".into(),
        };
        let fw = format_quota(&weekly, now);
        assert_eq!(fw.label, "Gemini · Semanal");
        assert_eq!(fw.status, QuotaStatus::Percentage(63));
        assert_eq!(fw.level(), Some(QuotaLevel::Healthy));
        assert_eq!(fw.reset_label.as_deref(), Some("Reinicia em 5d 19h"));

        let five_h = AgyQuota {
            bucket: "Gemini Models".into(),
            window: "Five Hour Limit Remaining".into(),
            remaining: "42%".into(),
            resets_at: "reset 2026-12-28T07:38:10Z".into(),
        };
        let f5 = format_quota(&five_h, now);
        assert_eq!(f5.label, "Gemini · Janela 5h");
        assert_eq!(f5.status, QuotaStatus::Percentage(42));
        assert_eq!(f5.level(), Some(QuotaLevel::Moderate));
        assert_eq!(f5.reset_label.as_deref(), Some("Reinicia em 4h 30m"));

        let warning = AgyQuota {
            bucket: "Claude and GPT models".into(),
            window: "Weekly Limit Remaining".into(),
            remaining: "20%".into(),
            resets_at: "2026-12-28T03:25:10Z".into(),
        };
        let fwarn = format_quota(&warning, now);
        assert_eq!(fwarn.label, "Claude / GPT · Semanal");
        assert_eq!(fwarn.status, QuotaStatus::Percentage(20));
        assert_eq!(fwarn.level(), Some(QuotaLevel::Warning));
        assert_eq!(fwarn.reset_label.as_deref(), Some("Reinicia em 17m"));

        let critical = AgyQuota {
            bucket: "Claude and GPT models".into(),
            window: "Weekly Limit Remaining".into(),
            remaining: "0%".into(),
            resets_at: "2026-12-28T03:08:00Z".into(),
        };
        let fcrit = format_quota(&critical, now);
        assert_eq!(fcrit.status, QuotaStatus::Percentage(0));
        assert_eq!(fcrit.level(), Some(QuotaLevel::Critical));
        assert_eq!(fcrit.reset_label.as_deref(), Some("Reinicia em breve"));
    }

    #[test]
    fn formats_disabled_and_unknown_fallback_safely() {
        let now = DateTime::parse_from_rfc3339("2026-12-28T03:08:10Z")
            .unwrap()
            .with_timezone(&Utc);

        let disabled = AgyQuota {
            bucket: "Claude and GPT models".into(),
            window: "Five Hour Limit Remaining".into(),
            remaining: "disabled".into(),
            resets_at: String::new(),
        };
        let fdis = format_quota(&disabled, now);
        assert_eq!(fdis.label, "Claude / GPT · Janela 5h");
        assert_eq!(fdis.status, QuotaStatus::Disabled);
        assert_eq!(fdis.level(), None);
        assert_eq!(fdis.reset_label, None);

        let unknown = AgyQuota {
            bucket: "Experimental Pool".into(),
            window: "Burst Window".into(),
            remaining: "unlimited".into(),
            resets_at: "next-cycle".into(),
        };
        let funk = format_quota(&unknown, now);
        assert_eq!(funk.label, "Experimental Pool · Burst Window");
        assert_eq!(funk.status, QuotaStatus::Unknown("unlimited".into()));
        assert_eq!(funk.level(), None);
        assert_eq!(funk.reset_label.as_deref(), Some("Reinício: next-cycle"));
        assert_eq!(
            funk.raw_fallback,
            "Experimental Pool — Burst Window: unlimited (reset next-cycle)"
        );

        // Negative percentage must not wrap/panic; falls back safely to Unknown
        assert_eq!(
            parse_quota_status("-5%"),
            QuotaStatus::Unknown("-5%".into())
        );
        // >100% clamps cleanly to 100
        assert_eq!(parse_quota_status("125%"), QuotaStatus::Percentage(100));
        // Multi-byte UTF-8 around byte index 6 must not panic in reset prefix check
        assert_eq!(
            format_reset_remaining("aééé próximo", now).as_deref(),
            Some("Reinício: aééé próximo")
        );
    }

    #[test]
    fn parses_dashed_text_usage_line_fallback() {
        let raw = "\
Gemini Models - Weekly Limit Remaining: 63% (reset 2027-01-02T22:08:10Z)
Claude and GPT models — Five Hour Limit Remaining: disabled
Erro: sessão expirada
";
        let quotas = parse_usage(raw);
        assert_eq!(quotas.len(), 2);
        assert_eq!(quotas[0].bucket, "Gemini Models");
        assert_eq!(quotas[0].window, "Weekly Limit Remaining");
        assert_eq!(quotas[0].remaining, "63%");
        assert_eq!(quotas[0].resets_at, "2027-01-02T22:08:10Z");
        assert_eq!(quotas[1].remaining, "disabled");
        assert_eq!(quotas[1].resets_at, "");
    }
}
