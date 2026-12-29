//! Preview headless de páginas web/locais via Edge/Chrome (CDP / headless)
//! em Rust puro para a aba `Navegador` do Tucano.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MAX_WS_FRAME_BYTES: usize = 32 * 1024 * 1024;
const CDP_IO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserViewport {
    #[default]
    Desktop,
    Mobile,
}

impl BrowserViewport {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Desktop => (1280, 800),
            Self::Mobile => (390, 844),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Desktop => "Desktop (1280x800)",
            Self::Mobile => "Mobile (390x844)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserCapture {
    pub url: String,
    pub png_bytes: Vec<u8>,
    pub viewport: BrowserViewport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedElement {
    pub selector: String,
    pub tag: String,
    pub text_preview: String,
    pub outer_html: String,
    pub computed_styles: Vec<(String, String)>,
    pub rect: (i32, i32, i32, i32),
}

/// Converte coordenadas normalizadas `[0.0, 1.0]` do clique sobre o preview para pixels do viewport.
pub fn map_click_to_viewport(rel_x: f32, rel_y: f32, viewport: BrowserViewport) -> (u32, u32) {
    let (w, h) = viewport.dimensions();
    let nx = rel_x.clamp(0.0, 1.0);
    let ny = rel_y.clamp(0.0, 1.0);
    let x = ((nx * w as f32).round() as u32).min(w.saturating_sub(1));
    let y = ((ny * h as f32).round() as u32).min(h.saturating_sub(1));
    (x, y)
}

/// Faz parse do JSON retornado pelo script CDP de inspeção de elemento.
pub fn parse_picked_element_json(raw: &str) -> Result<PickedElement, String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("JSON inválido na inspeção DOM: {}", e))?;
    if let Some(err) = val.get("error").and_then(Value::as_str) {
        return Err(err.to_string());
    }
    let selector = val
        .get("selector")
        .and_then(Value::as_str)
        .unwrap_or("body")
        .to_string();
    let tag = val
        .get("tag")
        .and_then(Value::as_str)
        .unwrap_or("element")
        .to_string();
    let text_preview = val
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let outer_html = val
        .get("html")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let computed_styles = val
        .get("styles")
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let r = val.get("rect");
    let rect = (
        r.and_then(|o| o.get("x")).and_then(Value::as_i64).unwrap_or(0) as i32,
        r.and_then(|o| o.get("y")).and_then(Value::as_i64).unwrap_or(0) as i32,
        r.and_then(|o| o.get("w")).and_then(Value::as_i64).unwrap_or(0) as i32,
        r.and_then(|o| o.get("h")).and_then(Value::as_i64).unwrap_or(0) as i32,
    );
    Ok(PickedElement {
        selector,
        tag,
        text_preview,
        outer_html,
        computed_styles,
        rect,
    })
}

/// Formata o contexto estruturado do elemento selecionado para envio ao agente (estilo Orca Design Mode).
pub fn format_picked_element_prompt(url: &str, el: &PickedElement) -> String {
    let mut out = format!(
        "Elemento selecionado no Preview ({})\n- Seletor: `{}`\n- Tag: `<{}>` · Caixa: {}x{} em ({}, {})\n",
        url, el.selector, el.tag, el.rect.2, el.rect.3, el.rect.0, el.rect.1
    );
    if !el.text_preview.trim().is_empty() {
        out.push_str(&format!("- Texto: \"{}\"\n", el.text_preview.trim()));
    }
    if !el.computed_styles.is_empty() {
        let styles: Vec<String> = el
            .computed_styles
            .iter()
            .map(|(k, v)| format!("{}: {}", k, v))
            .collect();
        out.push_str(&format!("- Estilos: {}\n", styles.join("; ")));
    }
    if !el.outer_html.trim().is_empty() {
        out.push_str(&format!("```html\n{}\n```\n", el.outer_html.trim()));
    }
    out
}

/// Extrai a última URL `http://localhost:PORT...` ou `http://127.0.0.1:PORT...` de um texto.
pub fn extract_localhost_url(text: &str) -> Option<String> {
    let mut found = None;
    for token in text.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';')
        });
        let rest = cleaned
            .strip_prefix("http://localhost:")
            .or_else(|| cleaned.strip_prefix("http://127.0.0.1:"));
        if let Some(after) = rest {
            let port_digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !port_digits.is_empty() && port_digits.parse::<u16>().is_ok() {
                let url = cleaned.trim_end_matches('.');
                found = Some(url.to_string());
            }
        }
    }
    found
}

pub fn find_chromium_binary() -> Option<PathBuf> {
    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Normaliza uma URL digitada ou caminho local `.html` para navegação/captura.
pub fn normalize_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Informe uma URL ou caminho de arquivo .html.".into());
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
    {
        return Ok(trimmed.to_string());
    }
    let as_path = PathBuf::from(trimmed);
    if as_path.is_file() {
        let normalized = as_path.to_string_lossy().replace('\\', "/");
        return Ok(format!("file:///{}", normalized.trim_start_matches('/')));
    }
    let authority = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
    let host = authority
        .split(':')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();
    if host == "localhost" || host == "127.0.0.1" {
        return Ok(format!("http://{}", trimmed));
    }
    Ok(format!("https://{}", trimmed))
}

fn generate_ws_mask() -> [u8; 4] {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    hasher.write_u64(nanos);
    let h = hasher.finish();
    (h as u32 ^ (h >> 32) as u32).to_ne_bytes()
}

fn encode_ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mask = generate_ws_mask();
    let len = payload.len();
    let mut out = Vec::with_capacity(len + 14);
    out.push(0x80 | (opcode & 0x0F));
    if len < 126 {
        out.push(0x80 | (len as u8));
    } else if len <= u16::MAX as usize {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        out.push(b ^ mask[i % 4]);
    }
    out
}

fn encode_ws_text_frame(payload: &[u8]) -> Vec<u8> {
    encode_ws_frame(0x1, payload)
}

async fn read_ws_text_frame<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> Result<Option<String>, String> {
    let mut frag_buf: Option<Vec<u8>> = None;

    loop {
        let mut hdr = [0u8; 2];
        stream
            .read_exact(&mut hdr)
            .await
            .map_err(|e| format!("Erro lendo cabeçalho WS: {}", e))?;
        let fin = (hdr[0] & 0x80) != 0;
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        let len_u64 = match hdr[1] & 0x7F {
            126 => {
                let mut ext = [0u8; 2];
                stream
                    .read_exact(&mut ext)
                    .await
                    .map_err(|e| format!("Erro lendo tamanho WS16: {}", e))?;
                u16::from_be_bytes(ext) as u64
            }
            127 => {
                let mut ext = [0u8; 8];
                stream
                    .read_exact(&mut ext)
                    .await
                    .map_err(|e| format!("Erro lendo tamanho WS64: {}", e))?;
                u64::from_be_bytes(ext)
            }
            n => n as u64,
        };
        if len_u64 > MAX_WS_FRAME_BYTES as u64 {
            return Err(format!(
                "Frame WS excede o limite ({} > {} bytes).",
                len_u64, MAX_WS_FRAME_BYTES
            ));
        }
        let len = len_u64 as usize;

        if opcode == 0x0 {
            if let Some(ref acc) = frag_buf {
                if acc
                    .len()
                    .checked_add(len)
                    .is_none_or(|total| total > MAX_WS_FRAME_BYTES)
                {
                    return Err(format!(
                        "Mensagem WS fragmentada excede o limite ({} bytes).",
                        MAX_WS_FRAME_BYTES
                    ));
                }
            }
        }

        let mut mask = [0u8; 4];
        if masked {
            stream
                .read_exact(&mut mask)
                .await
                .map_err(|e| format!("Erro lendo máscara WS: {}", e))?;
        }
        let mut payload = vec![0u8; len];
        stream
            .read_exact(&mut payload)
            .await
            .map_err(|e| format!("Erro lendo payload WS: {}", e))?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }

        match opcode {
            0x8 => return Err("Conexão CDP encerrada pelo navegador.".into()),
            0x9 => {
                let pong_payload = &payload[..payload.len().min(125)];
                let pong = encode_ws_frame(0xA, pong_payload);
                stream
                    .write_all(&pong)
                    .await
                    .map_err(|e| format!("Erro enviando Pong WS: {}", e))?;
                stream
                    .flush()
                    .await
                    .map_err(|e| format!("Erro no flush Pong WS: {}", e))?;
            }
            0xA => {}
            0x1 => {
                if frag_buf.is_some() {
                    return Err("Frame de texto WS recebido durante mensagem fragmentada.".into());
                }
                if fin {
                    return Ok(Some(String::from_utf8_lossy(&payload).into_owned()));
                }
                frag_buf = Some(payload);
            }
            0x0 => {
                let Some(ref mut acc) = frag_buf else {
                    return Err("Frame de continuação WS sem fragmento inicial.".into());
                };
                acc.extend_from_slice(&payload);
                if fin {
                    let full = frag_buf.take().unwrap_or_default();
                    return Ok(Some(String::from_utf8_lossy(&full).into_owned()));
                }
            }
            _ if frag_buf.is_some() => {
                return Err("Frame de dados WS intercalado durante mensagem fragmentada.".into());
            }
            _ => return Ok(None),
        }
    }
}

async fn http_get_localhost(port: u16, path: &str) -> Result<String, String> {
    let mut stream = tokio::time::timeout(CDP_IO_TIMEOUT, TcpStream::connect(("127.0.0.1", port)))
        .await
        .map_err(|_| "Timeout ao conectar CDP HTTP.".to_string())?
        .map_err(|e| format!("Falha ao conectar CDP HTTP: {}", e))?;
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        path, port
    );
    tokio::time::timeout(CDP_IO_TIMEOUT, async {
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| format!("Falha enviando GET CDP: {}", e))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("Falha no flush GET CDP: {}", e))
    })
    .await
    .map_err(|_| "Timeout enviando GET CDP.".to_string())??;
    let mut buf = Vec::new();
    tokio::time::timeout(CDP_IO_TIMEOUT, stream.read_to_end(&mut buf))
        .await
        .map_err(|_| "Timeout lendo GET CDP.".to_string())?
        .map_err(|e| format!("Falha lendo GET CDP: {}", e))?;
    let text = String::from_utf8_lossy(&buf);
    Ok(text.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
}

async fn connect_cdp_ws(port: u16, ws_path: &str) -> Result<TcpStream, String> {
    let mut stream = tokio::time::timeout(CDP_IO_TIMEOUT, TcpStream::connect(("127.0.0.1", port)))
        .await
        .map_err(|_| "Timeout ao conectar WS CDP.".to_string())?
        .map_err(|e| format!("Falha ao conectar WS CDP: {}", e))?;
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        ws_path, port
    );
    tokio::time::timeout(CDP_IO_TIMEOUT, async {
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| format!("Falha no handshake WS CDP: {}", e))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("Falha no flush handshake WS CDP: {}", e))
    })
    .await
    .map_err(|_| "Timeout enviando handshake WS CDP.".to_string())??;

    let mut header_buf = Vec::new();
    let mut byte = [0u8; 1];
    tokio::time::timeout(CDP_IO_TIMEOUT, async {
        while !header_buf.ends_with(b"\r\n\r\n") {
            stream
                .read_exact(&mut byte)
                .await
                .map_err(|e| format!("Handshake WS incompleto: {}", e))?;
            header_buf.push(byte[0]);
            if header_buf.len() > 8192 {
                return Err("Cabeçalho WS excessivo.".to_string());
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| "Timeout lendo handshake WS CDP.".to_string())??;
    let hdr_str = String::from_utf8_lossy(&header_buf);
    let status_line = hdr_str.lines().next().unwrap_or("");
    if !status_line.starts_with("HTTP/1.1 101") {
        return Err(format!("Upgrade WS recusado: {}", status_line));
    }
    Ok(stream)
}

async fn pick_free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Falha ao alocar porta CDP: {}", e))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Falha ao ler porta CDP: {}", e))?
        .port();
    drop(listener);
    Ok(port)
}

async fn cdp_call(
    ws: &mut TcpStream,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let payload = json!({ "id": id, "method": method, "params": params }).to_string();
    ws.write_all(&encode_ws_text_frame(payload.as_bytes()))
        .await
        .map_err(|e| format!("Erro enviando comando CDP '{}': {}", method, e))?;
    ws.flush()
        .await
        .map_err(|e| format!("Erro no flush CDP '{}': {}", method, e))?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            return Err(format!("Timeout aguardando resposta CDP '{}'.", method));
        }
        let text_opt = tokio::time::timeout(rem, read_ws_text_frame(ws))
            .await
            .map_err(|_| format!("Timeout lendo CDP '{}'.", method))??;
        let Some(text) = text_opt else { continue };
        let Ok(msg) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if msg.get("id").and_then(Value::as_u64) == Some(id) {
            if let Some(err) = msg.get("error") {
                return Err(format!("Erro CDP '{}': {}", method, err));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn wait_for_load_event(ws: &mut TcpStream, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, read_ws_text_frame(ws)).await {
            Ok(Ok(Some(text))) => {
                if let Ok(msg) = serde_json::from_str::<Value>(&text) {
                    if msg.get("method").and_then(Value::as_str) == Some("Page.loadEventFired") {
                        break;
                    }
                }
            }
            Ok(Ok(None)) => continue,
            Ok(Err(_)) | Err(_) => break,
        }
    }
}

/// Captura um preview PNG real de uma URL via Edge/Chrome headless (CDP).
pub async fn capture_page_preview(
    raw_url: String,
    viewport: BrowserViewport,
) -> Result<BrowserCapture, String> {
    let url = normalize_url(&raw_url)?;
    let (vp_w, vp_h) = viewport.dimensions();
    let bin = find_chromium_binary().ok_or_else(|| {
        "Microsoft Edge ou Google Chrome não encontrado para capturar o preview.".to_string()
    })?;
    let port = pick_free_port().await?;
    let user_data_dir =
        std::env::temp_dir().join(format!("tucano-cdp-{}-{}", std::process::id(), port));
    let temp_dir_guard = TempDirGuard(user_data_dir.clone());

    let mut cmd = tokio::process::Command::new(&bin);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        &format!("--window-size={},{}", vp_w, vp_h),
        &format!("--remote-debugging-port={}", port),
        &format!("--user-data-dir={}", user_data_dir.display()),
        "about:blank",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    crate::process_host::apply_no_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Falha ao iniciar navegador CDP: {}", e))?;
    let _job = child.id().and_then(crate::process_host::attach_child_pid);

    let mut ws_path = None;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Ok(body) = http_get_localhost(port, "/json").await {
            if let Ok(Value::Array(targets)) = serde_json::from_str::<Value>(&body) {
                if let Some(ws_url) = targets.iter().find_map(|t| {
                    if t.get("type").and_then(Value::as_str) == Some("page") {
                        t.get("webSocketDebuggerUrl").and_then(Value::as_str)
                    } else {
                        None
                    }
                }) {
                    if let Some(idx) = ws_url.find("/devtools/") {
                        ws_path = Some(ws_url[idx..].to_string());
                        break;
                    }
                }
            }
        }
    }

    let result = async {
        let ws_path =
            ws_path.ok_or_else(|| "Tempo esgotado aguardando porta CDP.".to_string())?;
        let mut ws = connect_cdp_ws(port, &ws_path).await?;
        let _ = cdp_call(&mut ws, 1, "Page.enable", json!({})).await;
        let _ = cdp_call(
            &mut ws,
            2,
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": vp_w,
                "height": vp_h,
                "deviceScaleFactor": 1,
                "mobile": viewport == BrowserViewport::Mobile,
            }),
        )
        .await;
        cdp_call(&mut ws, 3, "Page.navigate", json!({ "url": url })).await?;
        wait_for_load_event(&mut ws, Duration::from_secs(3)).await;
        let shot = cdp_call(
            &mut ws,
            4,
            "Page.captureScreenshot",
            json!({ "format": "png" }),
        )
        .await?;
        let b64 = shot
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| "Screenshot CDP sem campo 'data'.".to_string())?;
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("Falha ao decodificar PNG CDP: {}", e))?;
        Ok(BrowserCapture {
            url: url.clone(),
            png_bytes,
            viewport,
        })
    }
    .await;

    let _ = child.kill().await;
    let _ = child.wait().await;
    // Drop the Job Object before removing user_data_dir so Chromium child trees release file locks.
    drop(_job);
    drop(temp_dir_guard);
    result
}

/// Inspeciona o elemento DOM na coordenada `(x, y)` via CDP, destaca sua caixa no preview e captura PNG.
pub async fn inspect_element_at(
    raw_url: String,
    viewport: BrowserViewport,
    x: u32,
    y: u32,
) -> Result<(BrowserCapture, PickedElement), String> {
    let url = normalize_url(&raw_url)?;
    let (vp_w, vp_h) = viewport.dimensions();
    let bin = find_chromium_binary().ok_or_else(|| {
        "Microsoft Edge ou Google Chrome não encontrado para inspecionar o preview.".to_string()
    })?;
    let port = pick_free_port().await?;
    let user_data_dir = std::env::temp_dir().join(format!(
        "tucano-cdp-inspect-{}-{}",
        std::process::id(),
        port
    ));
    let temp_dir_guard = TempDirGuard(user_data_dir.clone());

    let mut cmd = tokio::process::Command::new(&bin);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        &format!("--window-size={},{}", vp_w, vp_h),
        &format!("--remote-debugging-port={}", port),
        &format!("--user-data-dir={}", user_data_dir.display()),
        "about:blank",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    crate::process_host::apply_no_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Falha ao iniciar navegador CDP: {}", e))?;
    let _job = child.id().and_then(crate::process_host::attach_child_pid);

    let mut ws_path = None;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Ok(body) = http_get_localhost(port, "/json").await {
            if let Ok(Value::Array(targets)) = serde_json::from_str::<Value>(&body) {
                if let Some(ws_url) = targets.iter().find_map(|t| {
                    if t.get("type").and_then(Value::as_str) == Some("page") {
                        t.get("webSocketDebuggerUrl").and_then(Value::as_str)
                    } else {
                        None
                    }
                }) {
                    if let Some(idx) = ws_url.find("/devtools/") {
                        ws_path = Some(ws_url[idx..].to_string());
                        break;
                    }
                }
            }
        }
    }

    let result = async {
        let ws_path =
            ws_path.ok_or_else(|| "Tempo esgotado aguardando porta CDP.".to_string())?;
        let mut ws = connect_cdp_ws(port, &ws_path).await?;
        let _ = cdp_call(&mut ws, 1, "Page.enable", json!({})).await;
        let _ = cdp_call(&mut ws, 2, "Runtime.enable", json!({})).await;
        let _ = cdp_call(
            &mut ws,
            3,
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": vp_w,
                "height": vp_h,
                "deviceScaleFactor": 1,
                "mobile": viewport == BrowserViewport::Mobile,
            }),
        )
        .await;
        cdp_call(&mut ws, 4, "Page.navigate", json!({ "url": url })).await?;
        wait_for_load_event(&mut ws, Duration::from_secs(3)).await;

        let js = format!(
            r#"(() => {{
  const el = document.elementFromPoint({x}, {y});
  if (!el) return JSON.stringify({{ error: "Nenhum elemento encontrado neste ponto." }});
  const sel = (node) => {{
    if (node.id) return '#' + node.id;
    const parts = [];
    let cur = node;
    while (cur && cur.nodeType === 1 && parts.length < 4) {{
      let p = cur.tagName.toLowerCase();
      if (cur.id) {{ parts.unshift('#' + cur.id); break; }}
      const cls = Array.from(cur.classList || []).slice(0, 2).join('.');
      if (cls) p += '.' + cls;
      parts.unshift(p);
      cur = cur.parentElement;
    }}
    return parts.join(' > ');
  }};
  const cs = getComputedStyle(el);
  const props = ['display','position','color','background-color','font-size','font-weight','padding','margin','gap','border-radius'];
  const styles = {{}};
  for (const k of props) {{
    const v = cs.getPropertyValue(k);
    if (v && v !== 'none' && v !== 'normal' && v !== '0px' && v !== 'rgba(0, 0, 0, 0)') styles[k] = v;
  }}
  const r = el.getBoundingClientRect();
  const box = document.createElement('div');
  box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;border:2px solid #E86A1E;background:rgba(232,106,30,0.14);box-sizing:border-box;';
  box.style.left = Math.max(0, r.left) + 'px';
  box.style.top = Math.max(0, r.top) + 'px';
  box.style.width = Math.max(4, r.width) + 'px';
  box.style.height = Math.max(4, r.height) + 'px';
  document.documentElement.appendChild(box);
  const text = (el.innerText || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 140);
  const html = (el.outerHTML || '').slice(0, 600);
  return JSON.stringify({{
    selector: sel(el),
    tag: el.tagName.toLowerCase(),
    text,
    html,
    styles,
    rect: {{ x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) }}
  }});
}})()"#
        );

        let eval = cdp_call(
            &mut ws,
            5,
            "Runtime.evaluate",
            json!({ "expression": js, "returnByValue": true }),
        )
        .await?;
        let raw_json = eval
            .get("result")
            .and_then(|r| r.get("value"))
            .and_then(Value::as_str)
            .ok_or_else(|| "Resposta vazia da inspeção DOM CDP.".to_string())?;
        let picked = parse_picked_element_json(raw_json)?;

        let shot = cdp_call(
            &mut ws,
            6,
            "Page.captureScreenshot",
            json!({ "format": "png" }),
        )
        .await?;
        let b64 = shot
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| "Screenshot CDP sem campo 'data'.".to_string())?;
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("Falha ao decodificar PNG CDP: {}", e))?;

        Ok((
            BrowserCapture {
                url: url.clone(),
                png_bytes,
                viewport,
            },
            picked,
        ))
    }
    .await;

    let _ = child.kill().await;
    let _ = child.wait().await;
    drop(_job);
    drop(temp_dir_guard);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_click_coordinates_and_formats_picked_element() {
        assert_eq!(
            map_click_to_viewport(0.5, 0.25, BrowserViewport::Desktop),
            (640, 200)
        );
        assert_eq!(
            map_click_to_viewport(1.2, -0.1, BrowserViewport::Mobile),
            (389, 0)
        );

        let raw = r##"{"selector":"#submit-btn","tag":"button","text":"Enviar","html":"<button id=\"submit-btn\">Enviar</button>","styles":{"color":"rgb(255, 255, 255)","padding":"8px 16px"},"rect":{"x":100,"y":220,"w":120,"h":36}}"##;
        let el = parse_picked_element_json(raw).expect("parse picked");
        assert_eq!(el.selector, "#submit-btn");
        assert_eq!(el.rect, (100, 220, 120, 36));
        let prompt = format_picked_element_prompt("http://localhost:3000", &el);
        assert!(prompt.contains("#submit-btn"));
        assert!(prompt.contains("120x36"));
        assert!(prompt.contains("```html"));
    }

    #[test]
    fn normalizes_urls_and_rejects_empty() {
        assert_eq!(
            normalize_url("https://example.com").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            normalize_url("localhost:3000").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            normalize_url("mylocalhost.com").unwrap(),
            "https://mylocalhost.com"
        );
        assert_eq!(
            normalize_url("example.com/localhost").unwrap(),
            "https://example.com/localhost"
        );
        assert!(normalize_url("   ").is_err());
    }

    #[tokio::test]
    async fn reads_fragmented_ws_text_frame_and_replies_pong() {
        let (mut client, mut server) = tokio::io::duplex(1024);

        let write_task = tokio::spawn(async move {
            // Fragment 1: FIN=0, opcode=0x1 ("hel")
            server.write_all(&[0x01, 0x03]).await.unwrap();
            server.write_all(b"hel").await.unwrap();
            // Interleaved Ping: FIN=1, opcode=0x9 ("hi")
            server.write_all(&[0x89, 0x02]).await.unwrap();
            server.write_all(b"hi").await.unwrap();
            // Fragment 2: FIN=1, opcode=0x0 ("lo")
            server.write_all(&[0x80, 0x02]).await.unwrap();
            server.write_all(b"lo").await.unwrap();
            server.flush().await.unwrap();

            // Expect masked Pong frame with payload "hi".
            let mut hdr = [0u8; 2];
            server.read_exact(&mut hdr).await.unwrap();
            assert_eq!(hdr[0], 0x8A);
            assert_eq!(hdr[1], 0x82);
            let mut mask = [0u8; 4];
            server.read_exact(&mut mask).await.unwrap();
            let mut payload = [0u8; 2];
            server.read_exact(&mut payload).await.unwrap();
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
            assert_eq!(&payload, b"hi");
        });

        let msg = read_ws_text_frame(&mut client).await.unwrap();
        assert_eq!(msg.as_deref(), Some("hello"));
        write_task.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_ws_frame_exceeding_max_size() {
        let (mut client, mut server) = tokio::io::duplex(64);
        let huge_len = (MAX_WS_FRAME_BYTES as u64) + 1;
        server.write_all(&[0x81, 127]).await.unwrap();
        server.write_all(&huge_len.to_be_bytes()).await.unwrap();
        server.flush().await.unwrap();

        let err = read_ws_text_frame(&mut client).await.unwrap_err();
        assert!(err.contains("excede o limite"));
    }

    #[test]
    fn encodes_masked_rfc6455_text_frame() {
        let frame = encode_ws_text_frame(b"hi");
        assert_eq!(frame[0], 0x81);
        assert_eq!(frame[1], 0x82);
        let mask = &frame[2..6];
        let decoded: Vec<u8> = frame[6..]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect();
        assert_eq!(decoded, b"hi");
    }

    #[test]
    fn extracts_localhost_url_and_viewport_dimensions() {
        assert_eq!(
            extract_localhost_url("Local: http://localhost:5173/app, ready."),
            Some("http://localhost:5173/app".to_string())
        );
        assert_eq!(
            extract_localhost_url("Listening on http://127.0.0.1:3000."),
            Some("http://127.0.0.1:3000".to_string())
        );
        assert_eq!(extract_localhost_url("no urls here"), None);
        assert_eq!(BrowserViewport::Desktop.dimensions(), (1280, 800));
        assert_eq!(BrowserViewport::Mobile.dimensions(), (390, 844));
    }
}
