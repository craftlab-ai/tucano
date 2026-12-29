//! Stdio MCP server (`tucano-mcp`) for controlling a live Tucano window from
//! Antigravity or any other MCP-compatible client.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const MAX_RPC_LINE: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum LineReadError {
    TooLong,
    Utf8,
    Io(String),
}

async fn read_bounded_line_async<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, LineReadError> {
    let mut buf = Vec::new();
    loop {
        let chunk = reader
            .fill_buf()
            .await
            .map_err(|e| LineReadError::Io(e.to_string()))?;
        if chunk.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if buf.len().saturating_add(pos) > max_bytes {
                reader.consume(pos + 1);
                return Err(LineReadError::TooLong);
            }
            buf.extend_from_slice(&chunk[..pos]);
            reader.consume(pos + 1);
            break;
        }
        let avail = chunk.len();
        if buf.len().saturating_add(avail) > max_bytes {
            reader.consume(avail);
            return Err(LineReadError::TooLong);
        }
        buf.extend_from_slice(chunk);
        reader.consume(avail);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    String::from_utf8(buf).map(Some).map_err(|_| LineReadError::Utf8)
}

fn read_bounded_line_sync<R: std::io::BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, LineReadError> {
    let mut buf = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = reader
            .fill_buf()
            .map_err(|e| LineReadError::Io(e.to_string()))?;
        if chunk.is_empty() {
            if too_long {
                return Err(LineReadError::TooLong);
            }
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if !too_long && buf.len().saturating_add(pos) <= max_bytes {
                buf.extend_from_slice(&chunk[..pos]);
            } else {
                too_long = true;
            }
            reader.consume(pos + 1);
            break;
        }
        let avail = chunk.len();
        if !too_long && buf.len().saturating_add(avail) <= max_bytes {
            buf.extend_from_slice(chunk);
        } else {
            too_long = true;
            buf.clear();
        }
        reader.consume(avail);
    }
    if too_long {
        return Err(LineReadError::TooLong);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    String::from_utf8(buf).map(Some).map_err(|_| LineReadError::Utf8)
}

#[derive(Debug, Clone)]
struct ControlEndpoint {
    port: u16,
    token: String,
}

fn default_control_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join("Tucano").join("control.json");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".tucano").join("control.json");
    }
    PathBuf::from("control.json")
}

fn load_endpoint(path: &Path) -> Result<ControlEndpoint, String> {
    let raw = fs::read_to_string(path).map_err(|_| {
        "Tucano não está aberto no momento. Chame 'tucano_launch' para abrir a janela do Tucano."
            .to_string()
    })?;
    let val: Value =
        serde_json::from_str(&raw).map_err(|e| format!("control.json inválido: {}", e))?;
    let port = val
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .ok_or_else(|| "Porta ausente em control.json".to_string())?;
    let token = val
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Token ausente em control.json".to_string())?
        .to_string();
    Ok(ControlEndpoint { port, token })
}

async fn call_live_tucano(method: &str, params: Value) -> Result<Value, String> {
    let ep = load_endpoint(&default_control_path())?;
    let addr = format!("127.0.0.1:{}", ep.port);
    let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(&addr))
        .await
        .map_err(|_| "Tempo esgotado conectando à janela do Tucano.".to_string())?
        .map_err(|_| {
            "Não foi possível conectar ao Tucano (janela pode ter sido fechada). Chame 'tucano_launch' para abrir."
                .to_string()
        })?;

    let (reader, mut writer) = stream.into_split();
    let payload = json!({
        "token": ep.token,
        "method": method,
        "params": params,
    });
    let mut line = serde_json::to_string(&payload)
        .map_err(|e| format!("Falha ao serializar comando: {}", e))?;
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Falha ao enviar comando ao Tucano: {}", e))?;
    let _ = writer.flush().await;

    let mut buf_reader = BufReader::new(reader);
    let reply_line = tokio::time::timeout(
        Duration::from_secs(12),
        read_bounded_line_async(&mut buf_reader, MAX_RPC_LINE),
    )
    .await
    .map_err(|_| "Tempo esgotado aguardando resposta do Tucano.".to_string())?
    .map_err(|e| match e {
        LineReadError::TooLong => {
            format!("Resposta do Tucano excede o limite de {} bytes.", MAX_RPC_LINE)
        }
        LineReadError::Utf8 => "Resposta do Tucano contém UTF-8 inválido.".to_string(),
        LineReadError::Io(msg) => format!("Falha ao ler resposta do Tucano: {}", msg),
    })?
    .ok_or_else(|| "Conexão encerrada pelo Tucano sem resposta.".to_string())?;

    let resp: Value = serde_json::from_str(&reply_line)
        .map_err(|e| format!("Resposta inválida do Tucano: {}", e))?;
    if resp.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    } else {
        let err = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Erro desconhecido no Tucano");
        Err(err.to_string())
    }
}

fn find_tucano_binary() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = if cfg!(windows) {
                dir.join("tucano.exe")
            } else {
                dir.join("tucano")
            };
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(if cfg!(windows) { "tucano.exe" } else { "tucano" })
}

async fn launch_tucano_if_needed() -> Result<Value, String> {
    if let Ok(status) = call_live_tucano("status", json!({})).await {
        return Ok(json!({ "already_running": true, "status": status }));
    }

    let bin = find_tucano_binary();
    std::process::Command::new(&bin)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Falha ao iniciar '{}': {}", bin.display(), e))?;

    for _ in 0..32 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(status) = call_live_tucano("status", json!({})).await {
            return Ok(json!({ "already_running": false, "launched": true, "status": status }));
        }
    }

    Err("Tucano foi iniciado, mas ainda não respondeu na porta de controle local.".into())
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "tucano_status",
            "description": "Retorna o estado ao vivo da janela aberta do Tucano (projeto ativo, conversa ativa, modelo, modo, abas do editor, status ACP e permissão pendente).",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tucano_launch",
            "description": "Abre a janela do Tucano se ainda não estiver em execução e retorna o estado ao vivo assim que estiver pronta.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tucano_list_projects",
            "description": "Lista todos os projetos e conversas carregados na janela aberta do Tucano.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tucano_open_project",
            "description": "Abre (ou seleciona) uma pasta local como projeto na janela aberta do Tucano.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Caminho absoluto da pasta do projeto." }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_new_conversation",
            "description": "Cria e seleciona uma nova conversa no projeto ativo (ou no project_id informado).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "integer", "description": "ID opcional do projeto." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_select_conversation",
            "description": "Alterna a janela do Tucano para uma conversa existente pelo ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "conversation_id": { "type": "integer", "description": "ID da conversa." }
                },
                "required": ["conversation_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_send_prompt",
            "description": "Envia um prompt na conversa ativa (ou especificada) da janela aberta do Tucano, disparando um turno real do agente.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "Texto do prompt a enviar." },
                    "conversation_id": { "type": "integer", "description": "ID opcional da conversa alvo." }
                },
                "required": ["prompt"],
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_get_messages",
            "description": "Lê as mensagens (incluindo resposta em streaming, passos executados e permissão pendente) da conversa ativa ou especificada.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "conversation_id": { "type": "integer", "description": "ID opcional da conversa." },
                    "limit": { "type": "integer", "description": "Número máximo de mensagens recentes (padrão: 50, máx: 200)." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_open_file",
            "description": "Abre um arquivo no Editor embutido da janela do Tucano (opcionalmente indo direto para uma linha).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Caminho absoluto ou relativo ao projeto ativo." },
                    "line": { "type": "integer", "description": "Número opcional da linha (1-indexed)." }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_stop_turn",
            "description": "Cancela o turno do agente em andamento na conversa ativa do Tucano.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tucano_respond_permission",
            "description": "Responde a um pedido de permissão pendente na UI do Tucano.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "rpc_id": { "type": "integer", "description": "rpc_id retornado em pending_permission." },
                    "option_id": { "type": "string", "description": "option_id escolhido (omita para cancelar/recusar)." }
                },
                "required": ["rpc_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "tucano_navigate",
            "description": "Alterna a página principal ou a aba do painel lateral na janela aberta do Tucano.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "page": { "type": "string", "enum": ["conversation", "automations", "customizations", "settings"] },
                    "panel_tab": { "type": "string", "enum": ["summary", "editor", "review", "browser", "terminal", "files"] },
                    "panel_open": { "type": "boolean" }
                },
                "additionalProperties": false
            }
        }
    ])
}

fn tool_to_control_method(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "tucano_status" => Some("status"),
        "tucano_list_projects" => Some("list_projects"),
        "tucano_open_project" => Some("open_project"),
        "tucano_new_conversation" => Some("new_conversation"),
        "tucano_select_conversation" => Some("select_conversation"),
        "tucano_send_prompt" => Some("send_prompt"),
        "tucano_get_messages" => Some("get_messages"),
        "tucano_open_file" => Some("open_file"),
        "tucano_stop_turn" => Some("stop_turn"),
        "tucano_respond_permission" => Some("respond_permission"),
        "tucano_navigate" => Some("navigate"),
        _ => None,
    }
}

async fn handle_mcp_request(req: Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no id) do not receive a JSON-RPC response.
    let id = id?;

    let response = match method {
        "initialize" => {
            let proto = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": proto,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "tucano-mcp",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions() }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let outcome = if name == "tucano_launch" {
                launch_tucano_if_needed().await
            } else if let Some(ctrl_method) = tool_to_control_method(name) {
                call_live_tucano(ctrl_method, args).await
            } else {
                Err(format!("Ferramenta desconhecida: '{}'", name))
            };

            match outcome {
                Ok(val) => {
                    let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }
                    })
                }
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": err }],
                        "isError": true
                    }
                }),
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {}", other) }
        }),
    };

    Some(response)
}

#[tokio::main]
async fn main() {
    use std::io::Write;

    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = std::io::stdout();

    loop {
        let line = match read_bounded_line_sync(&mut reader, MAX_RPC_LINE) {
            Ok(Some(l)) => l,
            Ok(None) | Err(LineReadError::Io(_)) => break,
            Err(LineReadError::TooLong) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32600,
                        "message": format!("Mensagem excede o limite de {} bytes.", MAX_RPC_LINE)
                    }
                });
                if let Ok(mut out) = serde_json::to_string(&err) {
                    out.push('\n');
                    let _ = stdout.write_all(out.as_bytes());
                    let _ = stdout.flush();
                }
                continue;
            }
            Err(LineReadError::Utf8) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": "Parse error: UTF-8 inválido." }
                });
                if let Ok(mut out) = serde_json::to_string(&err) {
                    out.push('\n');
                    let _ = stdout.write_all(out.as_bytes());
                    let _ = stdout.flush();
                }
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                });
                if let Ok(mut out) = serde_json::to_string(&err) {
                    out.push('\n');
                    let _ = stdout.write_all(out.as_bytes());
                    let _ = stdout.flush();
                }
                continue;
            }
        };

        if let Some(resp) = handle_mcp_request(parsed).await {
            if let Ok(mut out) = serde_json::to_string(&resp) {
                out.push('\n');
                if stdout.write_all(out.as_bytes()).is_err() {
                    break;
                }
                let _ = stdout.flush();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_readers_reject_oversized_lines() {
        let mut big = vec![b'x'; 80];
        big.push(b'\n');
        big.extend_from_slice(b"ok\n");

        let mut sync_reader = std::io::Cursor::new(big.clone());
        assert_eq!(
            read_bounded_line_sync(&mut sync_reader, 32),
            Err(LineReadError::TooLong)
        );
        // Sync reader drains to newline so next line parses cleanly.
        assert_eq!(
            read_bounded_line_sync(&mut sync_reader, 32),
            Ok(Some("ok".into()))
        );
        assert_eq!(read_bounded_line_sync(&mut sync_reader, 32), Ok(None));

        let mut async_reader = BufReader::new(big.as_slice());
        assert_eq!(
            read_bounded_line_async(&mut async_reader, 32).await,
            Err(LineReadError::TooLong)
        );
    }

    #[tokio::test]
    async fn mcp_initialize_and_tools_list() {
        let init = handle_mcp_request(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }))
        .await
        .expect("init response");
        assert_eq!(init["result"]["serverInfo"]["name"], "tucano-mcp");

        let notif = handle_mcp_request(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .await;
        assert!(notif.is_none());

        let list = handle_mcp_request(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }))
        .await
        .expect("tools/list response");
        let tools = list["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 12);
        assert!(tools.iter().any(|t| t["name"] == "tucano_send_prompt"));
        assert!(tools.iter().any(|t| t["name"] == "tucano_launch"));
    }

    #[test]
    fn maps_every_live_tool_to_control_method() {
        assert_eq!(tool_to_control_method("tucano_status"), Some("status"));
        assert_eq!(tool_to_control_method("tucano_send_prompt"), Some("send_prompt"));
        assert_eq!(tool_to_control_method("tucano_open_file"), Some("open_file"));
        assert_eq!(tool_to_control_method("unknown"), None);
    }
}
