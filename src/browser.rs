//! Preview headless de páginas web/locais via Edge/Chrome (CDP / headless)
//! em Rust puro para a aba `Navegador` do Tucano.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    if trimmed.contains("localhost") || trimmed.starts_with("127.0.0.1") {
        return Ok(format!("http://{}", trimmed));
    }
    Ok(format!("https://{}", trimmed))
}

fn encode_ws_text_frame(payload: &[u8]) -> Vec<u8> {
    let mask: [u8; 4] = [0x37, 0xFA, 0x21, 0x3D];
    let len = payload.len();
    let mut out = Vec::with_capacity(len + 14);
    out.push(0x81);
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

async fn read_ws_text_frame(stream: &mut TcpStream) -> Result<Option<String>, String> {
    let mut hdr = [0u8; 2];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|e| format!("Erro lendo cabeçalho WS: {}", e))?;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream
            .read_exact(&mut ext)
            .await
            .map_err(|e| format!("Erro lendo tamanho WS16: {}", e))?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream
            .read_exact(&mut ext)
            .await
            .map_err(|e| format!("Erro lendo tamanho WS64: {}", e))?;
        len = u64::from_be_bytes(ext) as usize;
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
    if opcode == 0x8 {
        return Err("Conexão CDP encerrada pelo navegador.".into());
    }
    if opcode == 0x1 {
        return Ok(Some(String::from_utf8_lossy(&payload).into_owned()));
    }
    Ok(None)
}

async fn http_get_localhost(port: u16, path: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| format!("Falha ao conectar CDP HTTP: {}", e))?;
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        path, port
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("Falha enviando GET CDP: {}", e))?;
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .await
        .map_err(|e| format!("Falha lendo GET CDP: {}", e))?;
    let text = String::from_utf8_lossy(&buf);
    Ok(text.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
}

async fn connect_cdp_ws(port: u16, ws_path: &str) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| format!("Falha ao conectar WS CDP: {}", e))?;
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        ws_path, port
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("Falha no handshake WS CDP: {}", e))?;

    let mut header_buf = Vec::new();
    let mut byte = [0u8; 1];
    while !header_buf.ends_with(b"\r\n\r\n") {
        stream
            .read_exact(&mut byte)
            .await
            .map_err(|e| format!("Handshake WS incompleto: {}", e))?;
        header_buf.push(byte[0]);
        if header_buf.len() > 8192 {
            return Err("Cabeçalho WS excessivo.".into());
        }
    }
    let hdr_str = String::from_utf8_lossy(&header_buf);
    if !hdr_str.contains("101") {
        return Err(format!(
            "Upgrade WS recusado: {}",
            hdr_str.lines().next().unwrap_or("")
        ));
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
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Falha ao iniciar navegador CDP: {}", e))?;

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
        tokio::time::sleep(Duration::from_millis(800)).await;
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
    let _ = std::fs::remove_dir_all(&user_data_dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(normalize_url("   ").is_err());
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
