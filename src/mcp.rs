//! Model Context Protocol (MCP) server configuration, validation,
//! persistence helpers, and ACP `mcpServers` payload serialization.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McpCapabilities {
    pub http: bool,
    pub sse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpKeyValue {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<McpKeyValue>,
    },
    Http {
        url: String,
        headers: Vec<McpKeyValue>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerConfig {
    pub id: usize,
    pub name: String,
    pub enabled: bool,
    pub transport: McpTransport,
}

impl McpServerConfig {
    pub fn transport_label(&self) -> &'static str {
        match self.transport {
            McpTransport::Stdio { .. } => "Stdio",
            McpTransport::Http { .. } => "HTTP",
        }
    }

    pub fn summary(&self) -> String {
        match &self.transport {
            McpTransport::Stdio { command, args, .. } => {
                if args.is_empty() {
                    command.clone()
                } else {
                    format!("{} {}", command, args.join(" "))
                }
            }
            McpTransport::Http { url, .. } => url.clone(),
        }
    }

    pub fn is_supported_by(&self, caps: McpCapabilities) -> bool {
        match self.transport {
            McpTransport::Stdio { .. } => true,
            McpTransport::Http { .. } => caps.http,
        }
    }
}

pub fn validate_server(cfg: &McpServerConfig) -> Result<(), String> {
    if cfg.name.trim().is_empty() {
        return Err("Informe um nome para o servidor MCP.".into());
    }
    match &cfg.transport {
        McpTransport::Stdio { command, .. } => {
            if command.trim().is_empty() {
                return Err("Informe o comando executável do servidor Stdio.".into());
            }
        }
        McpTransport::Http { url, .. } => {
            let trimmed = url.trim();
            if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
                return Err("A URL HTTP deve começar com http:// ou https://.".into());
            }
        }
    }
    Ok(())
}

/// Converts active and supported MCP servers into the JSON array expected by
/// ACP `session/new`, `session/load`, and `session/fork` (`params.mcpServers`).
pub fn build_acp_mcp_servers(servers: &[McpServerConfig], caps: McpCapabilities) -> Vec<Value> {
    let mut out = Vec::new();
    for srv in servers {
        if !srv.enabled || validate_server(srv).is_err() || !srv.is_supported_by(caps) {
            continue;
        }
        match &srv.transport {
            McpTransport::Stdio { command, args, env } => {
                let env_json: Vec<Value> = env
                    .iter()
                    .filter(|kv| !kv.name.trim().is_empty())
                    .map(|kv| {
                        json!({
                            "name": kv.name.trim(),
                            "value": kv.value,
                        })
                    })
                    .collect();
                out.push(json!({
                    "name": srv.name.trim(),
                    "command": command.trim(),
                    "args": args,
                    "env": env_json,
                }));
            }
            McpTransport::Http { url, headers } => {
                let headers_json: Vec<Value> = headers
                    .iter()
                    .filter(|kv| !kv.name.trim().is_empty())
                    .map(|kv| {
                        json!({
                            "name": kv.name.trim(),
                            "value": kv.value,
                        })
                    })
                    .collect();
                out.push(json!({
                    "type": "http",
                    "name": srv.name.trim(),
                    "url": url.trim(),
                    "headers": headers_json,
                }));
            }
        }
    }
    out
}

/// Parses `KEY=VALUE` (or `Header: Value` when `=` is absent) entries separated by
/// newlines or `;`, ignoring blanks and `#` comments.
pub fn parse_kv_lines(raw: &str) -> Vec<McpKeyValue> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        for segment in trimmed.split(';') {
            let seg = segment.trim();
            if seg.is_empty() {
                continue;
            }
            let pair = seg.split_once('=').or_else(|| seg.split_once(':'));
            if let Some((k, v)) = pair {
                let key = k.trim();
                if !key.is_empty() {
                    out.push(McpKeyValue {
                        name: key.to_string(),
                        value: v.trim().to_string(),
                    });
                }
            }
        }
    }
    out
}

pub fn format_kv_lines(items: &[McpKeyValue]) -> String {
    items
        .iter()
        .map(|kv| format!("{}={}", kv.name, kv.value))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Splits shell-like argument strings respecting single and double quotes.
pub fn split_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.contains(' ') || a.contains('\t') {
                format!("\"{}\"", a)
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn server_to_storage_json(srv: &McpServerConfig) -> Value {
    match &srv.transport {
        McpTransport::Stdio { command, args, env } => {
            let env_arr: Vec<Value> = env
                .iter()
                .map(|kv| json!({ "name": kv.name, "value": kv.value }))
                .collect();
            json!({
                "id": srv.id,
                "name": srv.name,
                "enabled": srv.enabled,
                "transport": "stdio",
                "command": command,
                "args": args,
                "env": env_arr,
            })
        }
        McpTransport::Http { url, headers } => {
            let headers_arr: Vec<Value> = headers
                .iter()
                .map(|kv| json!({ "name": kv.name, "value": kv.value }))
                .collect();
            json!({
                "id": srv.id,
                "name": srv.name,
                "enabled": srv.enabled,
                "transport": "http",
                "url": url,
                "headers": headers_arr,
            })
        }
    }
}

pub fn server_from_storage_json(item: &Value, idx: usize) -> Result<McpServerConfig, String> {
    let obj = item
        .as_object()
        .ok_or_else(|| format!("Servidor MCP no índice {} deve ser um objeto.", idx))?;
    let id_u64 = obj
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("Servidor MCP {} sem campo 'id' válido.", idx))?;
    let id = usize::try_from(id_u64)
        .map_err(|_| format!("Campo 'id' de servidor MCP fora do intervalo usize: {}", id_u64))?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Servidor MCP {} sem campo 'name' válido.", idx))?
        .to_string();
    let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let transport_kind = obj
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("stdio");

    let transport = match transport_kind {
        "stdio" => {
            let command = obj
                .get("command")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("Servidor MCP '{}' sem campo 'command'.", name))?
                .to_string();
            let args = obj
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let env = parse_kv_array(obj.get("env"));
            McpTransport::Stdio { command, args, env }
        }
        "http" => {
            let url = obj
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("Servidor MCP '{}' sem campo 'url'.", name))?
                .to_string();
            let headers = parse_kv_array(obj.get("headers"));
            McpTransport::Http { url, headers }
        }
        other => {
            return Err(format!(
                "Transporte MCP desconhecido '{}' no servidor '{}'.",
                other, name
            ));
        }
    };

    Ok(McpServerConfig {
        id,
        name,
        enabled,
        transport,
    })
}

fn parse_kv_array(val: Option<&Value>) -> Vec<McpKeyValue> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let name = obj.get("name").and_then(Value::as_str)?.to_string();
            let value = obj.get("value").and_then(Value::as_str)?.to_string();
            Some(McpKeyValue { name, value })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_acp_payload_filters_disabled_and_unsupported_transports() {
        let servers = vec![
            McpServerConfig {
                id: 1,
                name: "fs".into(),
                enabled: true,
                transport: McpTransport::Stdio {
                    command: "npx".into(),
                    args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into()],
                    env: vec![McpKeyValue {
                        name: "DEBUG".into(),
                        value: "1".into(),
                    }],
                },
            },
            McpServerConfig {
                id: 2,
                name: "remote".into(),
                enabled: true,
                transport: McpTransport::Http {
                    url: "https://mcp.example.com/mcp".into(),
                    headers: vec![McpKeyValue {
                        name: "Authorization".into(),
                        value: "Bearer tok".into(),
                    }],
                },
            },
            McpServerConfig {
                id: 3,
                name: "disabled".into(),
                enabled: false,
                transport: McpTransport::Stdio {
                    command: "node".into(),
                    args: vec![],
                    env: vec![],
                },
            },
        ];

        // Without HTTP capability, only Stdio is serialized
        let only_stdio = build_acp_mcp_servers(&servers, McpCapabilities { http: false, sse: false });
        assert_eq!(only_stdio.len(), 1);
        assert_eq!(only_stdio[0]["name"], "fs");
        assert_eq!(only_stdio[0]["command"], "npx");
        assert_eq!(only_stdio[0]["env"][0]["name"], "DEBUG");
        assert!(only_stdio[0].get("type").is_none());

        // With HTTP capability, both Stdio and HTTP are serialized
        let both = build_acp_mcp_servers(&servers, McpCapabilities { http: true, sse: false });
        assert_eq!(both.len(), 2);
        assert_eq!(both[1]["type"], "http");
        assert_eq!(both[1]["name"], "remote");
        assert_eq!(both[1]["url"], "https://mcp.example.com/mcp");
        assert_eq!(both[1]["headers"][0]["name"], "Authorization");
        assert_eq!(both[1]["headers"][0]["value"], "Bearer tok");
    }

    #[test]
    fn kv_and_args_parsing_roundtrips() {
        let kvs = parse_kv_lines("# comment\nAPI_KEY=abc=123\nAuthorization: Bearer xyz\n\n");
        assert_eq!(kvs.len(), 2);
        assert_eq!(kvs[0].name, "API_KEY");
        assert_eq!(kvs[0].value, "abc=123");
        assert_eq!(kvs[1].name, "Authorization");
        assert_eq!(kvs[1].value, "Bearer xyz");
        assert_eq!(format_kv_lines(&kvs), "API_KEY=abc=123; Authorization=Bearer xyz");

        let args = split_args(r#"-y "@scope/pkg" "C:\My Path\dir" --flag"#);
        assert_eq!(args, vec!["-y", "@scope/pkg", r"C:\My Path\dir", "--flag"]);
        assert_eq!(join_args(&args), r#"-y @scope/pkg "C:\My Path\dir" --flag"#);
    }

    #[test]
    fn validation_catches_missing_fields_and_bad_url() {
        let bad_name = McpServerConfig {
            id: 1,
            name: "  ".into(),
            enabled: true,
            transport: McpTransport::Stdio {
                command: "npx".into(),
                args: vec![],
                env: vec![],
            },
        };
        assert!(validate_server(&bad_name).is_err());

        let bad_url = McpServerConfig {
            id: 2,
            name: "rem".into(),
            enabled: true,
            transport: McpTransport::Http {
                url: "ftp://invalid".into(),
                headers: vec![],
            },
        };
        assert!(validate_server(&bad_url).is_err());
    }
}
