#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case)] // the EXE is named LUT-Manager

mod ui;

use eframe::egui;

fn main() -> eframe::Result {
    let mut viewport = egui::viewport::ViewportBuilder::default()
        .with_title("LUT Manager")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([900.0, 600.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native("LUT Manager", options, Box::new(|cc| Ok(Box::new(ui::App::new(&cc.egui_ctx)))))
}

fn window_icon() -> Option<egui::viewport::IconData> {
    let bytes = include_bytes!("../LUT_Manager_2.ico");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico).ok()?.into_rgba8();
    let (width, height) = (img.width(), img.height());
    Some(egui::viewport::IconData { rgba: img.into_raw(), width, height })
}
