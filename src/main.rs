#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio_dsp;
mod headset;
mod hid_win;
mod logo;
mod overlay;
mod protocol;
mod tray;
mod ui_headset;
mod worker;

use eframe::egui;
use std::io::Write;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn install_panic_logger() {
    std::panic::set_hook(Box::new(|info| {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let thread_name = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let line = format!("[unix={ts}] thread={thread_name} panic at {loc}: {payload}\n");
        let log_path = worker::crash_log_path();
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }));
}

fn build_app_icon() -> egui::IconData {
    const S: usize = 256;
    egui::IconData {
        rgba: logo::render_app_icon_rgba(S),
        width: S as u32,
        height: S as u32,
    }
}

fn main() -> eframe::Result<()> {
    install_panic_logger();
    tray::init_windows_app_identity();

    let _guard = match tray::acquire_single_instance() {
        Some(g) => g,
        None => return Ok(()),
    };

    let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "--tray");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(tray::APP_WINDOW_TITLE)
            .with_icon(Arc::new(build_app_icon()))
            .with_inner_size([1144.0, 760.0])
            .with_min_inner_size([984.0, 640.0])
            .with_visible(!start_minimized),
        ..Default::default()
    };

    eframe::run_native(
        tray::APP_WINDOW_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(app::FirmXApp::new(cc, start_minimized)))),
    )
}
