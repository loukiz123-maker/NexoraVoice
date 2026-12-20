mod app;
mod theme;
mod worker;

use eframe::egui;
use std::path::PathBuf;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/nexoravoice-128.png");

fn load_app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn parse_startup_text_file() -> Option<PathBuf> {
    let arg = std::env::args_os().nth(1)?;
    let s = arg.to_string_lossy();
    if let Some(stripped) = s.strip_prefix("file://") {
        let decoded = percent_decode_path(stripped);
        Some(PathBuf::from(decoded))
    } else {
        Some(PathBuf::from(arg))
    }
}

fn percent_decode_path(raw: &str) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NexoraVoice — локальное озвучивание текста")
        .with_app_id("nexoravoice")
        .with_inner_size([1160.0, 760.0])
        .with_min_inner_size([860.0, 580.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let startup_file = parse_startup_text_file();
    let native_options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "NexoraVoice",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::NexoraVoiceApp::new(cc, startup_file)))),
    )
}
