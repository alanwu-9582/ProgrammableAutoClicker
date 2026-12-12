// no console window behind the app in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod engine;
mod hotkeys;
mod i18n;
mod model;
mod paths;
mod recorder;
mod schedule;
mod storage;
mod targets;
mod ui;
mod variables;
mod vision;
mod win;

fn main() -> eframe::Result {
    // hotkeys and input reach apps that run as administrator only from an elevated process
    if storage::Config::load().bool("run_as_admin") && !win::elevated() && win::relaunch_elevated() {
        return Ok(());
    }
    win::enable_dpi_awareness();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("AutoClicker")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native("AutoClicker", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc)))))
}
