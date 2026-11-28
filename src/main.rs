#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod player;
mod playlist;

use app::Mp3PlayerApp;
use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([680.0, 520.0])
            .with_min_inner_size([480.0, 360.0])
            .with_title("VLC風 MP3プレイヤー (Rust)"),
        ..Default::default()
    };

    eframe::run_native(
        "rust-mp3-player",
        options,
        Box::new(|cc| Ok(Box::new(Mp3PlayerApp::new(cc)))),
    )
}
