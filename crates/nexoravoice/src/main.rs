mod app;
mod theme;
mod worker;

use eframe::egui;
use nexoravoice_core::{
    choose_player, detect_all_players, detect_curl, detect_ffmpeg, discover_engines,
    discover_voices, export_audio_atomic, format_bytes_ru, format_duration_ru, load_config,
    synthesize, OutputFormat, PlayerKind, SynthesisRequest, TargetSampleRate, VoiceError,
};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/nexoravoice-128.png");
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

enum StartupMode {
    Gui(Option<PathBuf>),
    Exit(i32),
}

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

fn print_help() {
    println!(
        "NexoraVoice {APP_VERSION} — локальное озвучивание текста на Rust (100% офлайн)\n\
         \n\
         Использование:\n\
           nexoravoice [файл.txt | file:///путь/к/файлу.txt]\n\
           nexoravoice --check-engines\n\
           nexoravoice --synthesize --text \"Привет\" --out out.wav [параметры]\n\
           nexoravoice --version\n\
           nexoravoice --help\n\
         \n\
         Параметры --synthesize:\n\
           --text <строка>              Текст для озвучивания (UTF-8)\n\
           --out <путь>                 Путь выходного файла (wav/flac/ogg/mp3)\n\
           --format <wav|flac|ogg|mp3>  Формат файла (по умолчанию из расширения --out или wav)\n\
           --voice <id>                 Идентификатор голоса (espeak-ng:ru, rhvoice:anna, ...)\n\
           --speed <0.5..2.0>           Скорость речи (по умолчанию 1.0)\n\
           --volume <0.0..2.0>          Громкость (по умолчанию 1.0)\n\
           --pitch <0..99>              Высота тона (espeak-ng/RHVoice нативно; Piper — DSP ±6 пт)\n\
           --normalize                  Нормализовать пиковый уровень до −1.0 dBFS\n\
           --sample-rate <native|44100|48000>\n\
                                        Целевая частота выходного аудио (по умолчанию native)\n\
           --force                      Разрешить перезапись существующего файла"
    );
}

fn run_check_engines() -> i32 {
    let cfg = load_config();
    let engines = discover_engines(&cfg.custom_piper_dirs);
    let voices = discover_voices(&cfg.custom_piper_dirs);
    let players = detect_all_players();
    let preferred = cfg
        .preferred_player
        .as_deref()
        .and_then(PlayerKind::from_id);
    let chosen = choose_player(preferred, &players);

    println!("NexoraVoice {APP_VERSION} — локальная диагностика (без сети)");
    for e in &engines {
        let state = if e.installed {
            "установлен"
        } else {
            "не найден"
        };
        let ver = e.version.as_deref().unwrap_or("—");
        println!(
            "- {}: {state} | версия: {ver} | голосов: {} | {}",
            e.kind.display_name(),
            e.voice_count,
            e.status_note
        );
    }
    let ru_count = voices.iter().filter(|v| v.lang_short == "ru").count();
    let kk_count = voices.iter().filter(|v| v.lang_short == "kk").count();
    println!(
        "Всего найдено голосов: {} (русский ru: {ru_count}, казахский kk: {kk_count})",
        voices.len()
    );
    if players.is_empty() {
        println!("Аудиоплееры: не найдены (сохранение файлов доступно)");
    } else {
        println!("Аудиоплееры, найденные в системе:");
        for p in &players {
            let mark = if chosen.as_ref().map(|c| c.kind) == Some(p.kind) {
                " — выбран"
            } else {
                ""
            };
            println!("- {} ({}){mark}", p.kind.name(), p.path.display());
        }
        if let Some(kind) = preferred {
            if !players.iter().any(|p| p.kind == kind) {
                println!(
                    "Выбранный в настройках плеер {} не найден — используется автоматический выбор.",
                    kind.id()
                );
            }
        }
    }
    match detect_ffmpeg() {
        Some(p) => println!("ffmpeg (FLAC/OGG/MP3): найден ({})", p.display()),
        None => println!("ffmpeg (FLAC/OGG/MP3): не найден (доступен только WAV)"),
    }
    match detect_curl() {
        Some(p) => println!("curl (загрузчик моделей Piper): найден ({})", p.display()),
        None => println!("curl (загрузчик моделей Piper): не найден"),
    }
    0
}

fn run_cli_synthesize(args: &[String]) -> i32 {
    let mut text: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut voice_id: Option<String> = None;
    let mut format_override: Option<OutputFormat> = None;
    let mut speed: f32 = 1.0;
    let mut volume: f32 = 1.0;
    let mut pitch: u8 = 50;
    let mut normalize_peak = false;
    let mut target_sample_rate = TargetSampleRate::Native;
    let mut force = false;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: usize| -> Result<&String, String> {
            args.get(idx + 1)
                .ok_or_else(|| format!("Ожидалось значение после флага {flag}"))
        };
        match flag {
            "--text" => match next_val(i) {
                Ok(v) => {
                    text = Some(v.clone());
                    i += 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--out" => match next_val(i) {
                Ok(v) => {
                    out_path = Some(PathBuf::from(v));
                    i += 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--voice" => match next_val(i) {
                Ok(v) => {
                    voice_id = Some(v.clone());
                    i += 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--format" => match next_val(i) {
                Ok(v) => match OutputFormat::from_name(v) {
                    Some(fmt) => {
                        format_override = Some(fmt);
                        i += 2;
                    }
                    None => {
                        eprintln!("Ошибка: недопустимый формат --format: {v} (доступно: wav, flac, ogg, mp3)");
                        return 2;
                    }
                },
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--speed" => match next_val(i).and_then(|v| {
                v.parse::<f32>()
                    .map_err(|_| format!("Некорректное значение --speed: {v}"))
            }) {
                Ok(v) => {
                    speed = v;
                    i += 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--volume" => match next_val(i).and_then(|v| {
                v.parse::<f32>()
                    .map_err(|_| format!("Некорректное значение --volume: {v}"))
            }) {
                Ok(v) => {
                    volume = v;
                    i += 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--pitch" => match next_val(i).and_then(|v| {
                v.parse::<u8>()
                    .map_err(|_| format!("Некорректное значение --pitch: {v}"))
            }) {
                Ok(v) => {
                    pitch = v;
                    i += 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--sample-rate" => match next_val(i).map(String::as_str) {
                Ok("native") => {
                    target_sample_rate = TargetSampleRate::Native;
                    i += 2;
                }
                Ok("44100") => {
                    target_sample_rate = TargetSampleRate::Hz44100;
                    i += 2;
                }
                Ok("48000") => {
                    target_sample_rate = TargetSampleRate::Hz48000;
                    i += 2;
                }
                Ok(other) => {
                    eprintln!("Ошибка: недопустимая частота --sample-rate: {other} (доступно: native, 44100, 48000)");
                    return 2;
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    return 2;
                }
            },
            "--normalize" => {
                normalize_peak = true;
                i += 1;
            }
            "--force" => {
                force = true;
                i += 1;
            }
            other => {
                eprintln!("Ошибка: неизвестный параметр {other}");
                return 2;
            }
        }
    }

    let Some(text) = text else {
        eprintln!("Ошибка: не передан обязательный параметр --text");
        return 2;
    };
    let Some(out_path) = out_path else {
        eprintln!("Ошибка: не передан обязательный параметр --out");
        return 2;
    };

    let cfg = load_config();
    let voices = discover_voices(&cfg.custom_piper_dirs);
    let voice = match voice_id {
        Some(ref id) => voices.iter().find(|v| v.id == *id).cloned(),
        None => voices
            .iter()
            .find(|v| v.lang_short == "ru")
            .or_else(|| voices.iter().find(|v| v.lang_short == "kk"))
            .or_else(|| voices.first())
            .cloned(),
    };
    let Some(voice) = voice else {
        let missing = voice_id.unwrap_or_else(|| "авто".to_string());
        eprintln!("Ошибка: {}", VoiceError::VoiceNotFound(missing));
        return 1;
    };

    let req = SynthesisRequest {
        text,
        voice,
        speed,
        volume,
        pitch,
        normalize_peak,
        target_sample_rate,
    };
    let cancel = AtomicBool::new(false);
    let audio = match synthesize(&req, &cancel) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("Ошибка синтеза: {err}");
            return 1;
        }
    };
    let format = format_override
        .or_else(|| OutputFormat::from_path_extension(&out_path))
        .unwrap_or(OutputFormat::Wav);
    let written = match export_audio_atomic(&out_path, &audio.wav_bytes, format, force) {
        Ok(n) => n,
        Err(err) => {
            eprintln!("Ошибка сохранения: {err}");
            return 1;
        }
    };
    println!(
        "Сохранено ({}): {} | {} | {} Гц | {} | пик {:.1} dBFS",
        format.extension().to_ascii_uppercase(),
        out_path.display(),
        format_duration_ru(audio.stats.duration_secs),
        audio.stats.sample_rate,
        format_bytes_ru(written),
        audio.stats.peak_dbfs
    );
    0
}

fn parse_startup_mode() -> StartupMode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(first) = args.first() else {
        return StartupMode::Gui(None);
    };
    match first.as_str() {
        "-h" | "--help" => {
            print_help();
            StartupMode::Exit(0)
        }
        "-V" | "--version" => {
            println!("NexoraVoice {APP_VERSION}");
            StartupMode::Exit(0)
        }
        "--check-engines" => StartupMode::Exit(run_check_engines()),
        "--synthesize" => StartupMode::Exit(run_cli_synthesize(&args[1..])),
        other if other.starts_with('-') => {
            eprintln!("Неизвестный флаг: {other}. Запустите с --help для справки.");
            StartupMode::Exit(2)
        }
        raw => StartupMode::Gui(Some(parse_file_uri_or_path(raw))),
    }
}

fn parse_file_uri_or_path(raw: &str) -> PathBuf {
    if let Some(stripped) = raw
        .strip_prefix("file://localhost")
        .or_else(|| raw.strip_prefix("file://"))
    {
        PathBuf::from(percent_decode_path(stripped))
    } else {
        PathBuf::from(raw)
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

    let startup_file = match parse_startup_mode() {
        StartupMode::Gui(file) => file,
        StartupMode::Exit(code) => std::process::exit(code),
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NexoraVoice — локальное озвучивание текста")
        .with_app_id("nexoravoice")
        .with_inner_size([1160.0, 760.0])
        .with_min_inner_size([860.0, 580.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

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
