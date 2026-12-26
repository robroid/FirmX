#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod hid_win;
mod logo;
mod protocol;
mod tray;
mod worker;

use eframe::egui;
use std::sync::Arc;

fn build_app_icon() -> egui::IconData {
    const S: usize = 256;
    egui::IconData {
        rgba: logo::render_app_icon_rgba(S),
        width: S as u32,
        height: S as u32,
    }
}

fn main() -> eframe::Result<()> {
    let _guard = match tray::acquire_single_instance() {
        Some(g) => g,
        None => return Ok(()),
    };

    let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "--tray");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(tray::APP_WINDOW_TITLE)
            .with_icon(Arc::new(build_app_icon()))
            .with_inner_size([1080.0, 760.0])
            .with_min_inner_size([920.0, 640.0])
            .with_visible(!start_minimized),
        ..Default::default()
    };

    eframe::run_native(
        tray::APP_WINDOW_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(app::FirmXApp::new(cc, start_minimized)))),
    )
}
