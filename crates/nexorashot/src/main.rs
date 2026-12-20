mod app;
mod canvas;
mod panels;
mod start_screen;
mod theme;
mod ui_types;
mod worker;

use app::NexoraShotApp;
use eframe::egui;
use nexorashot_core::decode_path_arg;
use std::path::PathBuf;

const APP_TITLE: &str = "NexoraShot";
const APP_ID: &str = "nexorashot";
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/nexorashot-128.png");

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let mut startup_paths: Vec<PathBuf> = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "NexoraShot {}\nРедактор изображений и создания превью для видео.\n\nИспользование:\n  nexorashot [ФАЙЛ...]\n\nПоддерживаемые форматы:\n  Изображения: PNG, JPEG, WebP\n  Проекты: .nxshot",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            "-v" | "--version" => {
                println!("NexoraShot {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other if !other.starts_with('-') => {
                startup_paths.push(decode_path_arg(other));
            }
            _ => {}
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_TITLE)
        .with_app_id(APP_ID)
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([880.0, 560.0])
        .with_drag_and_drop(true);

    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(NexoraShotApp::new(cc, startup_paths)))),
    )
}

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(WINDOW_ICON_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}
