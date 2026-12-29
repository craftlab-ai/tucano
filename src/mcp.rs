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

pub const DPAPI_PREFIX: &str = "dpapi:";

#[cfg(target_os = "windows")]
mod dpapi {
    use std::ffi::c_void;
    use std::ptr;

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let len = u32::try_from(plaintext.len())
            .map_err(|_| "Valor secreto excede o limite suportado pelo DPAPI.".to_string())?;
        let in_blob = DataBlob {
            cb_data: len,
            pb_data: if plaintext.is_empty() {
                ptr::null_mut()
            } else {
                plaintext.as_ptr() as *mut u8
            },
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err("Falha ao criptografar valor com Windows DPAPI.".into());
        }
        let result = if out_blob.pb_data.is_null() || out_blob.cb_data == 0 {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
            }
        };
        if !out_blob.pb_data.is_null() {
            unsafe {
                LocalFree(out_blob.pb_data as *mut c_void);
            }
        }
        Ok(result)
    }

    pub fn unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        let len = u32::try_from(ciphertext.len())
            .map_err(|_| "Valor criptografado excede o limite suportado pelo DPAPI.".to_string())?;
        let in_blob = DataBlob {
            cb_data: len,
            pb_data: if ciphertext.is_empty() {
                ptr::null_mut()
            } else {
                ciphertext.as_ptr() as *mut u8
            },
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err("Falha ao descriptografar valor com Windows DPAPI.".into());
        }
        let result = if out_blob.pb_data.is_null() || out_blob.cb_data == 0 {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
            }
        };
        if !out_blob.pb_data.is_null() {
            unsafe {
                LocalFree(out_blob.pb_data as *mut c_void);
            }
        }
        Ok(result)
    }
}

#[cfg(not(target_os = "windows"))]
mod dpapi {
    pub fn protect(_plaintext: &[u8]) -> Result<Vec<u8>, String> {
        Err("DPAPI indisponível fora do Windows.".into())
    }

    pub fn unprotect(_ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        Err("DPAPI indisponível fora do Windows.".into())
    }
}

pub fn encrypt_secret_value(value: &str) -> String {
    if value.is_empty() || value.starts_with(DPAPI_PREFIX) {
        return value.to_string();
    }
    match dpapi::protect(value.as_bytes()) {
        Ok(cipher) => {
            use base64::Engine;
            let encoded = base64::engine::general_purpose::STANDARD.encode(cipher);
            format!("{}{}", DPAPI_PREFIX, encoded)
        }
        Err(_) => value.to_string(),
    }
}

pub fn decrypt_secret_value(stored: &str) -> Result<String, String> {
    let Some(encoded) = stored.strip_prefix(DPAPI_PREFIX) else {
        return Ok(stored.to_string());
    };
    use base64::Engine;
    let cipher = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| "Base64 DPAPI inválido.".to_string())?;
    let plain = dpapi::unprotect(&cipher)?;
    String::from_utf8(plain).map_err(|_| "UTF-8 inválido após descriptografia DPAPI.".into())
}

fn has_crlf(s: &str) -> bool {
    s.contains('\r') || s.contains('\n')
}

fn has_url_host(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.chars().any(char::is_whitespace) {
        return false;
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        after_open.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    !host.is_empty()
}

pub fn validate_server(cfg: &McpServerConfig) -> Result<(), String> {
    if cfg.name.trim().is_empty() {
        return Err("Informe um nome para o servidor MCP.".into());
    }
    if has_crlf(&cfg.name) {
        return Err("Nome do servidor MCP não pode conter quebras de linha.".into());
    }
    match &cfg.transport {
        McpTransport::Stdio { command, args, env } => {
            if command.trim().is_empty() {
                return Err("Informe o comando executável do servidor Stdio.".into());
            }
            if has_crlf(command) {
                return Err("Comando do servidor MCP não pode conter quebras de linha.".into());
            }
            if args.iter().any(|a| has_crlf(a)) {
                return Err("Argumentos do servidor MCP não podem conter quebras de linha.".into());
            }
            if env.iter().any(|kv| has_crlf(&kv.name) || has_crlf(&kv.value)) {
                return Err("Variáveis de ambiente MCP não podem conter quebras de linha.".into());
            }
        }
        McpTransport::Http { url, headers } => {
            let trimmed = url.trim();
            if has_crlf(trimmed) {
                return Err("A URL HTTP não pode conter quebras de linha.".into());
            }
            if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
                return Err("A URL HTTP deve começar com http:// ou https://.".into());
            }
            if !has_url_host(trimmed) {
                return Err("A URL HTTP deve informar um host válido.".into());
            }
            if headers.iter().any(|kv| has_crlf(&kv.name) || has_crlf(&kv.value)) {
                return Err("Cabeçalhos HTTP MCP não podem conter quebras de linha.".into());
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

/// Parses `KEY=VALUE` or `Header: Value` entries separated by newlines,
/// ignoring blanks and `#` comments while preserving `;` inside values.
pub fn parse_kv_lines(raw: &str) -> Vec<McpKeyValue> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let eq_pos = trimmed.find('=');
        let colon_pos = trimmed.find(':');
        let split_at = match (eq_pos, colon_pos) {
            (Some(e), Some(c)) => Some(e.min(c)),
            (Some(e), None) => Some(e),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };
        if let Some(idx) = split_at {
            let key = trimmed[..idx].trim();
            let val = trimmed[idx + 1..].trim();
            if !key.is_empty() {
                out.push(McpKeyValue {
                    name: key.to_string(),
                    value: val.to_string(),
                });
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
        .join("\n")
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
                .map(|kv| json!({ "name": kv.name, "value": encrypt_secret_value(&kv.value) }))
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
                .map(|kv| json!({ "name": kv.name, "value": encrypt_secret_value(&kv.value) }))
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
            let raw_value = obj.get("value").and_then(Value::as_str)?;
            // If DPAPI decryption fails (e.g. different Windows profile), keep a safe empty fallback.
            let value = decrypt_secret_value(raw_value).unwrap_or_default();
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
        assert_eq!(format_kv_lines(&kvs), "API_KEY=abc=123\nAuthorization=Bearer xyz");

        let args = split_args(r#"-y "@scope/pkg" "C:\My Path\dir" --flag"#);
        assert_eq!(args, vec!["-y", "@scope/pkg", r"C:\My Path\dir", "--flag"]);
        assert_eq!(join_args(&args), r#"-y @scope/pkg "C:\My Path\dir" --flag"#);
    }

    #[test]
    fn kv_lines_preserve_semicolons_in_values() {
        let raw = "Cookie: a=1; b=2\nPATH=C:\\bin;C:\\tools\nAPI_URL=https://example.com:8443/v1\nX-Url: https://example.com?a=1\n";
        let kvs = parse_kv_lines(raw);
        assert_eq!(kvs.len(), 4);
        assert_eq!(kvs[0].name, "Cookie");
        assert_eq!(kvs[0].value, "a=1; b=2");
        assert_eq!(kvs[1].name, "PATH");
        assert_eq!(kvs[1].value, r"C:\bin;C:\tools");
        assert_eq!(kvs[2].name, "API_URL");
        assert_eq!(kvs[2].value, "https://example.com:8443/v1");
        assert_eq!(kvs[3].name, "X-Url");
        assert_eq!(kvs[3].value, "https://example.com?a=1");

        let formatted = format_kv_lines(&kvs);
        assert_eq!(parse_kv_lines(&formatted), kvs);
    }

    #[test]
    fn dpapi_roundtrip_plaintext_migration_and_corrupt_fallback() {
        // Plaintext values without dpapi: prefix load unchanged (legacy migration).
        assert_eq!(
            decrypt_secret_value("plain-secret").unwrap(),
            "plain-secret"
        );

        let srv = McpServerConfig {
            id: 1,
            name: "remote".into(),
            enabled: true,
            transport: McpTransport::Http {
                url: "https://mcp.example.com".into(),
                headers: vec![McpKeyValue {
                    name: "Authorization".into(),
                    value: "Bearer super-secret-token".into(),
                }],
            },
        };
        let stored = server_to_storage_json(&srv);
        let stored_val = stored["headers"][0]["value"].as_str().unwrap();
        #[cfg(target_os = "windows")]
        assert!(stored_val.starts_with(DPAPI_PREFIX));

        let restored = server_from_storage_json(&stored, 0).expect("restore server");
        assert_eq!(restored, srv);

        // Corrupt DPAPI payload must not abort loading; returns safe empty fallback.
        let corrupt = json!({
            "id": 2,
            "name": "corrupt",
            "enabled": true,
            "transport": "http",
            "url": "https://mcp.example.com",
            "headers": [{ "name": "Authorization", "value": "dpapi:!!!not-valid-base64!!!" }]
        });
        let loaded_corrupt = server_from_storage_json(&corrupt, 0).expect("load must not fail");
        match loaded_corrupt.transport {
            McpTransport::Http { headers, .. } => {
                assert_eq!(headers[0].value, "");
            }
            _ => panic!("expected http"),
        }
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

        let no_host = McpServerConfig {
            id: 3,
            name: "emptyhost".into(),
            enabled: true,
            transport: McpTransport::Http {
                url: "https://".into(),
                headers: vec![],
            },
        };
        assert!(validate_server(&no_host).is_err());

        let crlf_header = McpServerConfig {
            id: 4,
            name: "crlf".into(),
            enabled: true,
            transport: McpTransport::Http {
                url: "https://mcp.example.com".into(),
                headers: vec![McpKeyValue {
                    name: "X-Test".into(),
                    value: "a\r\nX-Injected: b".into(),
                }],
            },
        };
        assert!(validate_server(&crlf_header).is_err());

        let crlf_cmd = McpServerConfig {
            id: 5,
            name: "cmdcrlf".into(),
            enabled: true,
            transport: McpTransport::Stdio {
                command: "npx\nwhoami".into(),
                args: vec![],
                env: vec![],
            },
        };
        assert!(validate_server(&crlf_cmd).is_err());
    }
}
