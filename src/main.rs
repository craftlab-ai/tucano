#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod acp;
mod agy;
mod browser;
mod control;
mod lsp;
mod mcp;
mod model;
mod plugins;
mod process_host;
mod providers;
mod pty;
mod scheduler;
mod search;
mod state;
mod storage;
mod theme;
mod ui;
mod workspace_config;
mod worktree;

use iced::{window, Size, Theme};
use state::{TucanoApp, LOGO_BYTES};

fn load_window_icon() -> Option<window::Icon> {
    let img = image::load_from_memory(LOGO_BYTES).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    let resized = if w > 128 || h > 128 {
        image::imageops::resize(&img, 64, 64, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let (rw, rh) = resized.dimensions();
    window::icon::from_rgba(resized.into_raw(), rw, rh).ok()
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--acp-run") {
        let prompt = args[2..].join(" ");
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("ACP_RUN_ERR: falha ao iniciar runtime tokio: {}", e);
                std::process::exit(1);
            }
        };
        let res = rt.block_on(acp::run_acp_oneshot_turn(
            cwd,
            prompt,
            model::Mode::Auto,
            Some("gemini-4-neon"),
            Some("high"),
        ));
        match res {
            Ok((_text, steps)) => {
                println!("\n--- ACP_RUN_OK: {} tool steps ---", steps.len());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("ACP_RUN_ERR: {}", e);
                std::process::exit(1);
            }
        }
    }

    let icon = load_window_icon();

    iced::application("Tucano", TucanoApp::update, ui::view)
        .subscription(TucanoApp::subscription)
        .theme(|app: &TucanoApp| -> Theme { app.theme_mode.iced() })
        .window(window::Settings {
            size: Size::new(1420.0, 880.0),
            min_size: Some(Size::new(980.0, 620.0)),
            icon,
            ..Default::default()
        })
        .run_with(TucanoApp::new)
}
