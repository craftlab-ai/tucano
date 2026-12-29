//! Interactive native ConPTY terminal sessions via `portable-pty` with a pure-Rust ANSI SGR parser.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;

use iced::futures::SinkExt;
use iced::Subscription;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tokio::sync::mpsc;

const MAX_BUFFER_LINES: usize = 2000;
const MAX_COLS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiColor {
    Default,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnsiStyle {
    pub fg: AnsiColor,
    pub bold: bool,
}

impl Default for AnsiStyle {
    fn default() -> Self {
        Self {
            fg: AnsiColor::Default,
            bold: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledSpan {
    pub text: String,
    pub style: AnsiStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermLine {
    pub spans: Vec<StyledSpan>,
}

enum ParseState {
    Normal,
    Esc,
    Csi(String),
    Osc,
    OscEsc,
}

pub struct TerminalBuffer {
    lines: VecDeque<TermLine>,
    cur_line: Vec<(char, AnsiStyle)>,
    cursor_col: usize,
    style: AnsiStyle,
    state: ParseState,
    utf8_pending: Vec<u8>,
}

impl Default for TerminalBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalBuffer {
    pub fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            cur_line: Vec::new(),
            cursor_col: 0,
            style: AnsiStyle::default(),
            state: ParseState::Normal,
            utf8_pending: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.cur_line.clear();
        self.cursor_col = 0;
        self.style = AnsiStyle::default();
        self.state = ParseState::Normal;
        self.utf8_pending.clear();
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() && self.utf8_pending.is_empty() {
            return;
        }
        let combined: Vec<u8>;
        let mut rest: &[u8] = if self.utf8_pending.is_empty() {
            bytes
        } else {
            combined = {
                let mut buf = std::mem::take(&mut self.utf8_pending);
                buf.extend_from_slice(bytes);
                buf
            };
            &combined
        };

        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    for ch in valid.chars() {
                        self.push_char(ch);
                    }
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(valid) = std::str::from_utf8(&rest[..valid_up_to]) {
                            for ch in valid.chars() {
                                self.push_char(ch);
                            }
                        }
                    }
                    if let Some(invalid_len) = err.error_len() {
                        self.push_char('\u{FFFD}');
                        rest = &rest[valid_up_to + invalid_len..];
                    } else {
                        self.utf8_pending.extend_from_slice(&rest[valid_up_to..]);
                        break;
                    }
                }
            }
        }
    }

    pub fn has_output(&self) -> bool {
        !self.lines.is_empty() || !self.cur_line.is_empty()
    }

    /// Returns references to up to `limit` most recent committed lines without cloning the buffer.
    pub fn tail_lines(&self, limit: usize) -> Vec<&TermLine> {
        if limit == 0 {
            return Vec::new();
        }
        let skip = self.lines.len().saturating_sub(limit);
        self.lines.iter().skip(skip).collect()
    }

    /// Collapses the active (uncommitted) terminal line, if non-empty.
    pub fn cur_line_preview(&self) -> Option<TermLine> {
        (!self.cur_line.is_empty()).then(|| collapse_line(&self.cur_line))
    }

    pub fn visible_lines(&self) -> Vec<TermLine> {
        let mut out: Vec<TermLine> = self.lines.iter().cloned().collect();
        if !self.cur_line.is_empty() || out.is_empty() {
            out.push(collapse_line(&self.cur_line));
        }
        out
    }

    fn push_char(&mut self, ch: char) {
        match &mut self.state {
            ParseState::Normal => match ch {
                '\x1b' => self.state = ParseState::Esc,
                '\n' => self.commit_line(),
                '\r' => self.cursor_col = 0,
                '\x08' => self.cursor_col = self.cursor_col.saturating_sub(1),
                '\t' => {
                    let spaces = 4 - (self.cursor_col % 4);
                    for _ in 0..spaces {
                        self.put_printable(' ');
                    }
                }
                c if c.is_control() => {}
                c => self.put_printable(c),
            },
            ParseState::Esc => match ch {
                '[' => self.state = ParseState::Csi(String::new()),
                ']' => self.state = ParseState::Osc,
                _ => self.state = ParseState::Normal,
            },
            ParseState::Csi(buf) => {
                if ('@'..='~').contains(&ch) {
                    let seq = std::mem::take(buf);
                    match ch {
                        'm' => self.apply_sgr(&seq),
                        'K' => self.erase_in_line(&seq),
                        'G' => {
                            let col = seq
                                .parse::<usize>()
                                .unwrap_or(1)
                                .saturating_sub(1)
                                .min(MAX_COLS.saturating_sub(1));
                            self.cursor_col = col;
                        }
                        'J' if seq == "2" || seq == "3" => {
                            self.lines.clear();
                            self.cur_line.clear();
                            self.cursor_col = 0;
                        }
                        _ => {}
                    }
                    self.state = ParseState::Normal;
                } else {
                    buf.push(ch);
                    if buf.len() > 64 {
                        self.state = ParseState::Normal;
                    }
                }
            }
            ParseState::Osc => match ch {
                '\x07' => self.state = ParseState::Normal,
                '\x1b' => self.state = ParseState::OscEsc,
                _ => {}
            },
            ParseState::OscEsc => {
                self.state = if ch == '\\' {
                    ParseState::Normal
                } else {
                    ParseState::Osc
                };
            }
        }
    }

    fn put_printable(&mut self, ch: char) {
        let max_col = MAX_COLS.saturating_sub(1);
        if self.cursor_col >= MAX_COLS {
            self.cursor_col = max_col;
        }
        if self.cursor_col < self.cur_line.len() {
            self.cur_line[self.cursor_col] = (ch, self.style);
        } else {
            while self.cur_line.len() < self.cursor_col && self.cur_line.len() < MAX_COLS {
                self.cur_line.push((' ', AnsiStyle::default()));
            }
            if self.cur_line.len() < MAX_COLS {
                self.cur_line.push((ch, self.style));
            }
        }
        self.cursor_col = self.cursor_col.saturating_add(1).min(max_col);
    }

    fn commit_line(&mut self) {
        let line = collapse_line(&self.cur_line);
        self.cur_line.clear();
        self.cursor_col = 0;
        self.lines.push_back(line);
        while self.lines.len() > MAX_BUFFER_LINES {
            self.lines.pop_front();
        }
    }

    fn erase_in_line(&mut self, param: &str) {
        match param {
            "" | "0" => {
                if self.cursor_col < self.cur_line.len() {
                    self.cur_line.truncate(self.cursor_col);
                }
            }
            "1" => {
                let end = (self.cursor_col + 1).min(self.cur_line.len());
                for cell in &mut self.cur_line[..end] {
                    *cell = (' ', self.style);
                }
            }
            "2" => {
                self.cur_line.clear();
            }
            _ => {}
        }
    }

    fn apply_sgr(&mut self, params: &str) {
        if params.is_empty() {
            self.style = AnsiStyle::default();
            return;
        }
        let mut iter = params.split(';');
        while let Some(part) = iter.next() {
            let Ok(code) = part.parse::<u16>() else {
                continue;
            };
            match code {
                0 => self.style = AnsiStyle::default(),
                1 => self.style.bold = true,
                22 => self.style.bold = false,
                39 => self.style.fg = AnsiColor::Default,
                30 => self.style.fg = AnsiColor::Black,
                31 => self.style.fg = AnsiColor::Red,
                32 => self.style.fg = AnsiColor::Green,
                33 => self.style.fg = AnsiColor::Yellow,
                34 => self.style.fg = AnsiColor::Blue,
                35 => self.style.fg = AnsiColor::Magenta,
                36 => self.style.fg = AnsiColor::Cyan,
                37 => self.style.fg = AnsiColor::White,
                90 => self.style.fg = AnsiColor::BrightBlack,
                91 => self.style.fg = AnsiColor::BrightRed,
                92 => self.style.fg = AnsiColor::BrightGreen,
                93 => self.style.fg = AnsiColor::BrightYellow,
                94 => self.style.fg = AnsiColor::BrightBlue,
                95 => self.style.fg = AnsiColor::BrightMagenta,
                96 => self.style.fg = AnsiColor::BrightCyan,
                97 => self.style.fg = AnsiColor::BrightWhite,
                38 | 48 | 58 => match iter.next().and_then(|s| s.parse::<u16>().ok()) {
                    Some(5) => {
                        let _ = iter.next();
                    }
                    Some(2) => {
                        let _ = iter.next();
                        let _ = iter.next();
                        let _ = iter.next();
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn collapse_line(cells: &[(char, AnsiStyle)]) -> TermLine {
    let mut spans: Vec<StyledSpan> = Vec::new();
    for &(ch, style) in cells {
        if let Some(last) = spans.last_mut().filter(|s| s.style == style) {
            last.text.push(ch);
        } else {
            spans.push(StyledSpan {
                text: ch.to_string(),
                style,
            });
        }
    }
    TermLine { spans }
}

#[derive(Debug, Clone)]
pub enum PtyCommand {
    Spawn {
        key: String,
        cwd: PathBuf,
        cols: u16,
        rows: u16,
    },
    Write {
        key: String,
        data: Vec<u8>,
    },
    #[allow(dead_code)]
    Resize {
        key: String,
        cols: u16,
        rows: u16,
    },
    Close {
        key: String,
    },
}

#[derive(Debug, Clone)]
pub enum PtyEvent {
    Ready(mpsc::UnboundedSender<PtyCommand>),
    Spawned { key: String, session_id: u64 },
    Output { key: String, session_id: u64, bytes: Vec<u8> },
    Exited { key: String, session_id: u64, status: String },
    Error { key: String, session_id: u64, message: String },
}

struct PtySessionHandle {
    session_id: u64,
    write_tx: mpsc::Sender<Vec<u8>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
}

fn close_pty_session(old: PtySessionHandle) {
    tokio::task::spawn_blocking(move || {
        let PtySessionHandle {
            write_tx,
            master,
            mut child,
            ..
        } = old;
        drop(write_tx);
        drop(master);
        let _ = child.kill();
        let _ = child.wait();
    });
}

pub fn subscription() -> Subscription<PtyEvent> {
    Subscription::run(pty_stream)
}

fn pty_stream() -> impl iced::futures::Stream<Item = PtyEvent> {
    iced::stream::channel(256, |mut out| async move {
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<PtyCommand>();
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<PtyEvent>();
        let _ = out.send(PtyEvent::Ready(cmd_tx)).await;

        let mut sessions: HashMap<String, PtySessionHandle> = HashMap::new();
        let mut next_session_id: u64 = 1;

        loop {
            tokio::select! {
                ev = ev_rx.recv() => {
                    if let Some(e) = ev {
                        if let PtyEvent::Exited { ref key, session_id, .. } = e {
                            if sessions.get(key).is_some_and(|s| s.session_id == session_id) {
                                sessions.remove(key);
                            }
                        }
                        let _ = out.send(e).await;
                    }
                }
                cmd_opt = cmd_rx.recv() => {
                    let Some(cmd) = cmd_opt else {
                        break;
                    };
                    match cmd {
                        PtyCommand::Spawn { key, cwd, cols, rows } => {
                            if let Some(old) = sessions.remove(&key) {
                                close_pty_session(old);
                            }
                            let session_id = next_session_id;
                            next_session_id = next_session_id.wrapping_add(1).max(1);
                            match spawn_pty_session(&key, session_id, &cwd, cols, rows, ev_tx.clone()) {
                                Ok(handle) => {
                                    sessions.insert(key.clone(), handle);
                                    let _ = out.send(PtyEvent::Spawned { key, session_id }).await;
                                }
                                Err(msg) => {
                                    let _ = out.send(PtyEvent::Error {
                                        key,
                                        session_id: 0,
                                        message: msg,
                                    }).await;
                                }
                            }
                        }
                        PtyCommand::Write { key, data } => {
                            if let Some(sess) = sessions.get(&key) {
                                match sess.write_tx.try_send(data) {
                                    Ok(()) => {}
                                    Err(mpsc::error::TrySendError::Full(_)) => {
                                        let _ = out.send(PtyEvent::Error {
                                            key,
                                            session_id: sess.session_id,
                                            message: "Buffer de escrita do PTY cheio; tente novamente.".into(),
                                        }).await;
                                    }
                                    Err(mpsc::error::TrySendError::Closed(_)) => {
                                        let _ = out.send(PtyEvent::Error {
                                            key,
                                            session_id: sess.session_id,
                                            message: "Canal de escrita do PTY encerrado.".into(),
                                        }).await;
                                    }
                                }
                            }
                        }
                        PtyCommand::Resize { key, cols, rows } => {
                            if let Some(sess) = sessions.get(&key) {
                                let _ = sess.master.resize(PtySize {
                                    rows: rows.max(4),
                                    cols: cols.max(20),
                                    pixel_width: 0,
                                    pixel_height: 0,
                                });
                            }
                        }
                        PtyCommand::Close { key } => {
                            if let Some(old) = sessions.remove(&key) {
                                close_pty_session(old);
                            }
                        }
                    }
                }
            }
        }

        for (_, sess) in sessions {
            let PtySessionHandle {
                write_tx,
                master,
                mut child,
                ..
            } = sess;
            drop(write_tx);
            drop(master);
            let _ = child.kill();
            let _ = child.wait();
        }
    })
}

fn spawn_pty_session(
    key: &str,
    session_id: u64,
    cwd: &PathBuf,
    cols: u16,
    rows: u16,
    ev_tx: mpsc::UnboundedSender<PtyEvent>,
) -> Result<PtySessionHandle, String> {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: rows.max(4),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("Falha ao abrir ConPTY: {}", e))?;

    let mut cmd = CommandBuilder::new("powershell.exe");
    cmd.arg("-NoLogo");
    cmd.cwd(cwd);

    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("Falha ao iniciar PowerShell no PTY: {}", e))?;
    // Drop slave immediately so EOF is delivered properly on Windows ConPTY.
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("Falha ao clonar leitor PTY: {}", e))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("Falha ao obter escritor PTY: {}", e))?;

    let (write_tx, mut write_rx) = mpsc::channel::<Vec<u8>>(256);
    let key_write = key.to_string();
    let ev_tx_write = ev_tx.clone();
    tokio::task::spawn_blocking(move || {
        while let Some(data) = write_rx.blocking_recv() {
            if let Err(e) = writer.write_all(&data).and_then(|()| writer.flush()) {
                let _ = ev_tx_write.send(PtyEvent::Error {
                    key: key_write,
                    session_id,
                    message: format!("Erro ao escrever no PTY: {}", e),
                });
                break;
            }
        }
    });

    let key_owned = key.to_string();
    tokio::task::spawn_blocking(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => {
                    let _ = ev_tx.send(PtyEvent::Exited {
                        key: key_owned,
                        session_id,
                        status: "encerrado".into(),
                    });
                    break;
                }
                Ok(n) => {
                    if ev_tx
                        .send(PtyEvent::Output {
                            key: key_owned.clone(),
                            session_id,
                            bytes: buf[..n].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Err(_) => {
                    let _ = ev_tx.send(PtyEvent::Exited {
                        key: key_owned,
                        session_id,
                        status: "desconectado".into(),
                    });
                    break;
                }
            }
        }
    });

    Ok(PtySessionHandle {
        session_id,
        write_tx,
        master: pair.master,
        child,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ansi_sgr_colors_and_reset() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"\x1b[1;32mOK\x1b[0m done\n");
        let lines = buf.visible_lines();
        assert_eq!(lines[0].spans.len(), 2);
        assert_eq!(lines[0].spans[0].text, "OK");
        assert_eq!(lines[0].spans[0].style.fg, AnsiColor::Green);
        assert!(lines[0].spans[0].style.bold);
        assert_eq!(lines[0].spans[1].text, " done");
        assert_eq!(lines[0].spans[1].style.fg, AnsiColor::Default);
        assert!(!lines[0].spans[1].style.bold);
    }

    #[test]
    fn handles_carriage_return_backspace_and_osc_title() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"\x1b]0;Window Title\x0750%\r100%x\x08!");
        let lines = buf.visible_lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].spans[0].text, "100%!");
    }

    #[test]
    fn enforces_ring_buffer_limit() {
        let mut buf = TerminalBuffer::new();
        for i in 0..(MAX_BUFFER_LINES + 50) {
            buf.feed(format!("line {}\n", i).as_bytes());
        }
        assert!(buf.visible_lines().len() <= MAX_BUFFER_LINES + 1);
    }

    #[test]
    fn preserves_split_multibyte_utf8_across_feed_chunks() {
        let sample = "ação ─ ok 🦀";
        let bytes = sample.as_bytes();
        for split in 0..=bytes.len() {
            let mut buf = TerminalBuffer::new();
            buf.feed(&bytes[..split]);
            buf.feed(&bytes[split..]);
            let lines = buf.visible_lines();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].spans[0].text, sample);
        }

        // Byte-by-byte feeding of 2-, 3-, and 4-byte sequences.
        let mut byte_buf = TerminalBuffer::new();
        for b in bytes {
            byte_buf.feed(&[*b]);
        }
        assert_eq!(byte_buf.visible_lines()[0].spans[0].text, sample);

        // clear() drops pending incomplete bytes.
        byte_buf.feed(&[0xC3]);
        byte_buf.clear();
        byte_buf.feed(b"limpo");
        assert_eq!(byte_buf.visible_lines()[0].spans[0].text, "limpo");
    }

    #[test]
    fn consumes_extended_sgr_256_and_truecolor_without_leaking_subargs() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"\x1b[38;5;31mTexto256\x1b[0m\n");
        buf.feed(b"\x1b[38;2;0;1;32mTrueColor\x1b[0m\n");
        buf.feed(b"\x1b[38:2::0:1:32mColonTrueColor\x1b[0m\n");
        buf.feed(b"\x1b[48;2;1;31;0;34mBgPlusBlue\x1b[0m");
        let lines = buf.visible_lines();

        assert_eq!(lines[0].spans.len(), 1);
        assert_eq!(lines[0].spans[0].text, "Texto256");
        assert_eq!(lines[0].spans[0].style, AnsiStyle::default());

        assert_eq!(lines[1].spans.len(), 1);
        assert_eq!(lines[1].spans[0].text, "TrueColor");
        assert_eq!(lines[1].spans[0].style, AnsiStyle::default());

        assert_eq!(lines[2].spans.len(), 1);
        assert_eq!(lines[2].spans[0].text, "ColonTrueColor");
        assert_eq!(lines[2].spans[0].style, AnsiStyle::default());

        assert_eq!(lines[3].spans.len(), 1);
        assert_eq!(lines[3].spans[0].text, "BgPlusBlue");
        assert_eq!(lines[3].spans[0].style.fg, AnsiColor::Blue);
        assert!(!lines[3].spans[0].style.bold);
    }

    #[test]
    fn handles_erase_in_line_and_cursor_horizontal_absolute() {
        let mut buf = TerminalBuffer::new();
        assert!(!buf.has_output());
        buf.feed(b"Downloading 10000/10000 bytes\rDone\x1b[K");
        assert!(buf.has_output());
        let lines = buf.visible_lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].spans[0].text, "Done");

        buf.feed(b"\x1b[2K\x1b[1GOK");
        let lines2 = buf.visible_lines();
        assert_eq!(lines2.len(), 1);
        assert_eq!(lines2[0].spans[0].text, "OK");

        buf.feed(b"\x1b[2JFresh");
        let lines3 = buf.visible_lines();
        assert_eq!(lines3.len(), 1);
        assert_eq!(lines3[0].spans[0].text, "Fresh");
    }

    #[test]
    fn clamps_csi_cha_and_bounds_line_growth() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"\x1b[999999999Gx");
        assert!(buf.cur_line.len() <= MAX_COLS);
        let lines = buf.visible_lines();
        assert_eq!(lines.len(), 1);
        let rendered: String = lines[0].spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(rendered.chars().count(), MAX_COLS);
        assert!(rendered.ends_with('x'));
    }

    #[test]
    fn tail_lines_and_cur_line_preview_return_recent_slice_without_full_clone() {
        let mut buf = TerminalBuffer::new();
        assert!(buf.tail_lines(5).is_empty());
        assert!(buf.cur_line_preview().is_none());

        for i in 0..10 {
            buf.feed(format!("linha {}\n", i).as_bytes());
        }
        buf.feed(b"ativo>");

        let tail = buf.tail_lines(3);
        assert_eq!(tail.len(), 3);
        assert_eq!(tail[0].spans[0].text, "linha 7");
        assert_eq!(tail[1].spans[0].text, "linha 8");
        assert_eq!(tail[2].spans[0].text, "linha 9");
        assert!(buf.tail_lines(0).is_empty());
        assert_eq!(buf.tail_lines(50).len(), 10);

        let cur = buf.cur_line_preview().expect("active line expected");
        assert_eq!(cur.spans[0].text, "ativo>");
    }
}
