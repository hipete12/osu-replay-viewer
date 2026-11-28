//! osu! replay viewer — entry point.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use osu_replay_viewer::ui::App;
use std::path::PathBuf;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,osu_replay_viewer=info")).init();
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.exists()).collect();
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("osu! replay viewer")
        .with_app_id("osu-replay-viewer")
        .with_inner_size([1600.0, 940.0])
        .with_min_inner_size([1000.0, 640.0])
        .with_drag_and_drop(true);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("osu! replay viewer", options, Box::new(move |cc| Ok(Box::new(App::new(cc, paths)))))
}
