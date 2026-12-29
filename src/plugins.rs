//! Descoberta, filtragem, ordenação e scaffold real de plugins do Tucano.
//!
//! Zero dados falsos: todos os itens retornados vêm de diretórios reais
//! (`~/.gemini/config/plugins`, `%APPDATA%\Tucano\plugins`, `.tucano/plugins`,
//! `.agents/plugins`), ou dos servidores MCP configurados pelo usuário.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::mcp::{McpServerConfig, McpTransport};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluginCategory {
    #[default]
    All,
    Themes,
    Skills,
    Rules,
    Agents,
    Mcp,
    Integrations,
}

impl PluginCategory {
    pub const FILTERS: [Self; 7] = [
        Self::All,
        Self::Themes,
        Self::Skills,
        Self::Rules,
        Self::Agents,
        Self::Mcp,
        Self::Integrations,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Todos",
            Self::Themes => "Temas",
            Self::Skills => "Skills",
            Self::Rules => "Regras",
            Self::Agents => "Agentes",
            Self::Mcp => "MCP",
            Self::Integrations => "Integrações",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Themes => "themes",
            Self::Skills => "skills",
            Self::Rules => "rules",
            Self::Agents => "agents",
            Self::Mcp => "mcp",
            Self::Integrations => "integrations",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginScope {
    Global,
    Project,
    Tucano,
    Mcp,
}

impl PluginScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Project => "Projeto",
            Self::Tucano => "Local",
            Self::Mcp => "MCP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluginInstallFilter {
    #[default]
    All,
    Installed,
    NotInstalled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluginSort {
    #[default]
    Name,
    Category,
    Scope,
}

impl PluginSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Nome (A-Z)",
            Self::Category => "Categoria",
            Self::Scope => "Origem",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Name => Self::Category,
            Self::Category => Self::Scope,
            Self::Scope => Self::Name,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: Option<String>,
    pub category: PluginCategory,
    pub scope: PluginScope,
    pub installed: bool,
    pub enabled: bool,
    pub verified: bool,
    pub source_label: String,
    pub source_path: Option<PathBuf>,
    pub readme_path: Option<PathBuf>,
    pub skill_count: usize,
    pub rule_count: usize,
    pub agent_count: usize,
    pub mcp_count: usize,
}

impl PluginEntry {
    pub fn stats_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.skill_count > 0 {
            parts.push(if self.skill_count == 1 {
                "1 skill".to_string()
            } else {
                format!("{} skills", self.skill_count)
            });
        }
        if self.rule_count > 0 {
            parts.push(if self.rule_count == 1 {
                "1 regra".to_string()
            } else {
                format!("{} regras", self.rule_count)
            });
        }
        if self.agent_count > 0 {
            parts.push(if self.agent_count == 1 {
                "1 agente".to_string()
            } else {
                format!("{} agentes", self.agent_count)
            });
        }
        if self.mcp_count > 0 {
            parts.push(if self.mcp_count == 1 {
                "1 MCP".to_string()
            } else {
                format!("{} MCPs", self.mcp_count)
            });
        }
        parts.join(" · ")
    }
}

/// Diretório de plugins instalados localmente pelo Tucano (`%APPDATA%\Tucano\plugins`).
pub fn tucano_plugins_dir() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("Tucano").join("plugins"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join(".config").join("tucano").join("plugins"));
        }
    }
    None
}

/// Escaneia todos os plugins reais do ambiente (global, Tucano, workspace e MCP).
pub fn scan_plugins(
    project_root: &Path,
    user_home: Option<&Path>,
    local_plugins_dir: Option<&Path>,
    mcp_servers: &[McpServerConfig],
    disabled_ids: &[String],
) -> Vec<PluginEntry> {
    let mut entries = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    let disabled_set: HashSet<&str> = disabled_ids.iter().map(|s| s.as_str()).collect();

    // 1. Plugins locais do projeto (.tucano/plugins e .agents/plugins)
    for rel in [".tucano/plugins", ".agents/plugins"] {
        scan_plugin_dir(
            &project_root.join(rel),
            rel,
            PluginScope::Project,
            false,
            &disabled_set,
            &mut entries,
            &mut seen_ids,
        );
    }

    // 2. Plugins instalados localmente no Tucano (%APPDATA%\Tucano\plugins)
    if let Some(dir) = local_plugins_dir {
        scan_plugin_dir(
            dir,
            "Tucano/plugins",
            PluginScope::Tucano,
            false,
            &disabled_set,
            &mut entries,
            &mut seen_ids,
        );
    }

    // 3. Plugins globais do Antigravity (~/.gemini/config/plugins)
    if let Some(home) = user_home {
        scan_plugin_dir(
            &home.join(".gemini").join("config").join("plugins"),
            "~/.gemini/config/plugins",
            PluginScope::Global,
            true,
            &disabled_set,
            &mut entries,
            &mut seen_ids,
        );
    }

    // 4. Servidores MCP configurados no próprio Tucano
    for srv in mcp_servers {
        let id = format!("mcp:{}", srv.name.to_ascii_lowercase().replace(' ', "-"));
        if !seen_ids.insert(id.clone()) {
            continue;
        }
        let kind_desc = match &srv.transport {
            McpTransport::Stdio { command, .. } => {
                format!("Servidor MCP stdio ({})", command)
            }
            McpTransport::Http { url, .. } => {
                format!("Servidor MCP HTTP ({})", url)
            }
        };
        entries.push(PluginEntry {
            id,
            name: srv.name.clone(),
            description: kind_desc,
            author: "MCP".to_string(),
            version: None,
            category: PluginCategory::Mcp,
            scope: PluginScope::Mcp,
            installed: true,
            enabled: srv.enabled,
            verified: false,
            source_label: "Configurações · MCP".to_string(),
            source_path: None,
            readme_path: None,
            skill_count: 0,
            rule_count: 0,
            agent_count: 0,
            mcp_count: 1,
        });
    }

    entries.sort_by_key(|a| a.name.to_lowercase());
    entries
}

fn scan_plugin_dir(
    dir: &Path,
    prefix: &str,
    scope: PluginScope,
    verified_default: bool,
    disabled_set: &HashSet<&str>,
    out: &mut Vec<PluginEntry>,
    seen_ids: &mut HashSet<String>,
) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };

    let mut dirs: Vec<_> = rd.flatten().collect();
    dirs.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());

    for entry in dirs.into_iter().take(200) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().into_owned();
        if folder.starts_with('.') {
            continue;
        }

        let scope_tag = match scope {
            PluginScope::Global => "global",
            PluginScope::Project => "project",
            PluginScope::Tucano => "local",
            PluginScope::Mcp => "mcp",
        };
        let id = format!("{}:{}", scope_tag, folder.to_ascii_lowercase());
        if !seen_ids.insert(id.clone()) {
            continue;
        }

        let manifest = read_plugin_manifest(&path);
        let skill_count = count_subdir_items(&path.join("skills"));
        let rule_count = count_subdir_items(&path.join("rules"));
        let agent_count = count_subdir_items(&path.join("agents"));
        let mcp_count = count_mcp_entries(&path);

        let category = infer_category(
            manifest.category.as_deref(),
            &folder,
            manifest.description.as_deref(),
            skill_count,
            rule_count,
            agent_count,
            mcp_count,
        );

        let name = manifest.name.unwrap_or_else(|| humanize_slug(&folder));
        let author = manifest.author.unwrap_or_else(|| scope.label().to_string());
        let readme_path = find_readme(&path);

        let description = manifest
            .description
            .filter(|d| !d.trim().is_empty())
            .or_else(|| readme_path.as_deref().and_then(extract_readme_summary))
            .unwrap_or_else(|| {
                let stats = format_counts(skill_count, rule_count, agent_count, mcp_count);
                if stats.is_empty() {
                    format!("Plugin {} carregado de {}/{}", scope.label().to_lowercase(), prefix, folder)
                } else {
                    format!("Pacote com {}", stats)
                }
            });

        let enabled = !disabled_set.contains(id.as_str());

        out.push(PluginEntry {
            id,
            name,
            description,
            author,
            version: manifest.version,
            category,
            scope,
            installed: true,
            enabled,
            verified: verified_default,
            source_label: format!("{}/{}", prefix, folder),
            source_path: Some(path),
            readme_path,
            skill_count,
            rule_count,
            agent_count,
            mcp_count,
        });
    }
}

struct ParsedManifest {
    name: Option<String>,
    description: Option<String>,
    author: Option<String>,
    version: Option<String>,
    category: Option<String>,
}

fn read_plugin_manifest(plugin_dir: &Path) -> ParsedManifest {
    let candidates = [
        plugin_dir.join("plugin.json"),
        plugin_dir.join(".claude-plugin").join("plugin.json"),
        plugin_dir.join("manifest.json"),
    ];
    for candidate in candidates {
        if let Ok(raw) = std::fs::read_to_string(&candidate) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                let name = val.get("name").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let description = val.get("description").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let version = val.get("version").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let category = val.get("category").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let author = match val.get("author") {
                    Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
                    Some(Value::Object(map)) => map
                        .get("name")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    _ => None,
                };
                return ParsedManifest {
                    name,
                    description,
                    author,
                    version,
                    category,
                };
            }
        }
    }
    ParsedManifest {
        name: None,
        description: None,
        author: None,
        version: None,
        category: None,
    }
}

fn count_subdir_items(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            !name.starts_with('.')
        })
        .take(200)
        .count()
}

fn count_mcp_entries(plugin_dir: &Path) -> usize {
    for rel in ["mcp_config.json", ".mcp.json", "mcp.json"] {
        let p = plugin_dir.join(rel);
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = val.get("mcpServers").and_then(Value::as_object) {
                    return obj.len();
                }
                if let Some(obj) = val.as_object() {
                    if !obj.is_empty() {
                        return 1;
                    }
                }
            }
        }
    }
    0
}

fn find_readme(plugin_dir: &Path) -> Option<PathBuf> {
    for name in ["README.md", "readme.md", "SKILL.md", "plugin.json"] {
        let p = plugin_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn extract_readme_summary(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    for line in raw.lines().take(20) {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with("---") || t.starts_with("```") {
            continue;
        }
        if t.len() >= 12 {
            let truncated = if t.chars().count() > 120 {
                let mut s: String = t.chars().take(117).collect();
                s.push_str("...");
                s
            } else {
                t.to_string()
            };
            return Some(truncated);
        }
    }
    None
}

fn infer_category(
    explicit: Option<&str>,
    folder: &str,
    description: Option<&str>,
    skill_count: usize,
    rule_count: usize,
    agent_count: usize,
    mcp_count: usize,
) -> PluginCategory {
    if let Some(cat) = explicit {
        let c = cat.to_ascii_lowercase();
        if c.contains("theme") || c.contains("tema") {
            return PluginCategory::Themes;
        }
        if c.contains("skill") {
            return PluginCategory::Skills;
        }
        if c.contains("rule") || c.contains("regra") {
            return PluginCategory::Rules;
        }
        if c.contains("agent") || c.contains("agente") {
            return PluginCategory::Agents;
        }
        if c.contains("mcp") {
            return PluginCategory::Mcp;
        }
        if c.contains("integr") {
            return PluginCategory::Integrations;
        }
    }

    let haystack = format!(
        "{} {}",
        folder.to_ascii_lowercase(),
        description.unwrap_or("").to_ascii_lowercase()
    );
    if haystack.contains("theme") || haystack.contains("tema") {
        return PluginCategory::Themes;
    }
    if mcp_count > 0 && skill_count == 0 {
        return PluginCategory::Mcp;
    }
    if agent_count > 0 && skill_count == 0 {
        return PluginCategory::Agents;
    }
    if rule_count > 0 && skill_count == 0 {
        return PluginCategory::Rules;
    }
    if skill_count > 0 {
        return PluginCategory::Skills;
    }
    if mcp_count > 0 {
        return PluginCategory::Integrations;
    }
    PluginCategory::Integrations
}

fn format_counts(skills: usize, rules: usize, agents: usize, mcp: usize) -> String {
    let mut parts = Vec::new();
    if skills > 0 {
        parts.push(if skills == 1 {
            "1 skill".to_string()
        } else {
            format!("{} skills", skills)
        });
    }
    if rules > 0 {
        parts.push(if rules == 1 {
            "1 regra".to_string()
        } else {
            format!("{} regras", rules)
        });
    }
    if agents > 0 {
        parts.push(if agents == 1 {
            "1 agente".to_string()
        } else {
            format!("{} agentes", agents)
        });
    }
    if mcp > 0 {
        parts.push(if mcp == 1 {
            "1 MCP".to_string()
        } else {
            format!("{} MCPs", mcp)
        });
    }
    parts.join(", ")
}

fn humanize_slug(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|p| !p.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn filter_plugins<'a>(
    all: &'a [PluginEntry],
    install_filter: PluginInstallFilter,
    category: PluginCategory,
    query: &str,
    sort: PluginSort,
) -> Vec<&'a PluginEntry> {
    let q = query.trim().to_ascii_lowercase();
    let mut items: Vec<&'a PluginEntry> = all
        .iter()
        .filter(|p| match install_filter {
            PluginInstallFilter::All => true,
            PluginInstallFilter::Installed => p.installed,
            PluginInstallFilter::NotInstalled => !p.installed,
        })
        .filter(|p| category == PluginCategory::All || p.category == category)
        .filter(|p| {
            if q.is_empty() {
                return true;
            }
            p.name.to_ascii_lowercase().contains(&q)
                || p.description.to_ascii_lowercase().contains(&q)
                || p.author.to_ascii_lowercase().contains(&q)
                || p.source_label.to_ascii_lowercase().contains(&q)
        })
        .collect();

    match sort {
        PluginSort::Name => {
            items.sort_by_key(|a| a.name.to_lowercase());
        }
        PluginSort::Category => {
            items.sort_by(|a, b| {
                a.category
                    .label()
                    .cmp(b.category.label())
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        PluginSort::Scope => {
            items.sort_by(|a, b| {
                a.scope
                    .label()
                    .cmp(b.scope.label())
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
    }

    items
}

pub fn slugify_plugin_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Cria um scaffold real de plugin em `.agents/plugins/<slug>/`.
pub fn create_plugin_scaffold(
    project_root: &Path,
    name: &str,
    description: &str,
    category: PluginCategory,
) -> Result<PathBuf, String> {
    let slug = slugify_plugin_name(name);
    if slug.is_empty() {
        return Err("Informe um nome válido para o plugin.".to_string());
    }
    let dir = project_root.join(".agents").join("plugins").join(&slug);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Falha ao criar pasta do plugin: {}", e))?;

    let desc = if description.trim().is_empty() {
        format!("Plugin local {}", name.trim())
    } else {
        description.trim().to_string()
    };

    let manifest = serde_json::json!({
        "name": name.trim(),
        "version": "0.1.0",
        "description": desc,
        "author": "Local",
        "category": category.slug(),
    });
    let manifest_path = dir.join("plugin.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    )
    .map_err(|e| format!("Falha ao gravar plugin.json: {}", e))?;

    let readme_path = dir.join("README.md");
    if !readme_path.exists() {
        let readme = format!(
            "# {}\n\n{}\n\n## Estrutura\n\n- `plugin.json`: metadados do plugin.\n- `skills/`: adicione subpastas com `SKILL.md`.\n- `rules/`: adicione arquivos `.md` de regras.\n",
            name.trim(),
            desc
        );
        std::fs::write(&readme_path, readme)
            .map_err(|e| format!("Falha ao gravar README.md: {}", e))?;
    }

    Ok(manifest_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::McpTransport;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("tucano-plugins-{}-{}", label, ts));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scans_manifest_skills_rules_and_mcp_servers() {
        let root = temp_dir("scan");
        let home = temp_dir("home");

        let proj_plugin = root.join(".agents").join("plugins").join("meu-plugin");
        std::fs::create_dir_all(proj_plugin.join("skills").join("lint")).unwrap();
        std::fs::write(
            proj_plugin.join("plugin.json"),
            r#"{"name":"Meu Plugin","description":"Automação local","version":"1.2.0","author":"Equipe","category":"skills"}"#,
        )
        .unwrap();

        let global_plugin = home.join(".gemini").join("config").join("plugins").join("neon-theme");
        std::fs::create_dir_all(&global_plugin).unwrap();
        std::fs::write(
            global_plugin.join("README.md"),
            "# Neon Theme\n\nPaleta escura de alto contraste para o workspace.\n",
        )
        .unwrap();

        let mcp = vec![McpServerConfig {
            id: 1,
            name: "GitHub".to_string(),
            enabled: true,
            transport: McpTransport::Stdio {
                command: "npx".to_string(),
                args: vec!["@modelcontextprotocol/server-github".to_string()],
                env: vec![],
            },
        }];

        let disabled = vec!["project:meu-plugin".to_string()];
        let list = scan_plugins(&root, Some(&home), None, &mcp, &disabled);
        assert_eq!(list.len(), 3);

        let proj = list.iter().find(|p| p.id == "project:meu-plugin").unwrap();
        assert_eq!(proj.name, "Meu Plugin");
        assert_eq!(proj.category, PluginCategory::Skills);
        assert_eq!(proj.skill_count, 1);
        assert!(!proj.enabled);
        assert_eq!(proj.stats_summary(), "1 skill");

        let theme = list.iter().find(|p| p.id == "global:neon-theme").unwrap();
        assert_eq!(theme.category, PluginCategory::Themes);
        assert!(theme.verified);
        assert!(theme.enabled);

        let gh = list.iter().find(|p| p.scope == PluginScope::Mcp).unwrap();
        assert_eq!(gh.name, "GitHub");
        assert_eq!(gh.category, PluginCategory::Mcp);

        let filtered = filter_plugins(
            &list,
            PluginInstallFilter::Installed,
            PluginCategory::Skills,
            "automação",
            PluginSort::Name,
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "Meu Plugin");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn creates_plugin_scaffold_on_disk() {
        let root = temp_dir("scaffold");
        let manifest_path =
            create_plugin_scaffold(&root, "Review Rápido", "Checklist PR", PluginCategory::Rules)
                .unwrap();
        assert!(manifest_path.is_file());
        assert!(manifest_path.parent().unwrap().join("README.md").is_file());

        let raw = std::fs::read_to_string(&manifest_path).unwrap();
        assert!(raw.contains("\"Review Rápido\""));
        assert!(raw.contains("\"rules\""));

        let _ = std::fs::remove_dir_all(&root);
    }
}
