use crate::config::home_dir;
use crate::engines::espeak::which_in_path;
use crate::error::{VoiceError, VoiceResult};
use crate::model::{normalize_lang_short, EngineInfo, EngineKind, SynthesisRequest, VoiceInfo};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static PIPER_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub enum PiperCommand {
    Binary(PathBuf),
    PythonModule(PathBuf),
}

impl PiperCommand {
    pub fn display(&self) -> String {
        match self {
            Self::Binary(p) => p.display().to_string(),
            Self::PythonModule(py) => format!("{} -m piper_tts", py.display()),
        }
    }

    fn command(&self) -> Command {
        match self {
            Self::Binary(p) => Command::new(p),
            Self::PythonModule(py) => {
                let mut cmd = Command::new(py);
                cmd.arg("-m").arg("piper_tts");
                cmd
            }
        }
    }
}

pub fn find_command() -> Option<(PiperCommand, Option<String>)> {
    for candidate in ["piper-tts", "piper"] {
        if let Some(bin) = which_in_path(candidate) {
            let cmd = PiperCommand::Binary(bin);
            if let Some(ver) = verify_piper_version(&cmd) {
                return Some((cmd, Some(ver)));
            }
        }
    }
    // Interpreters to try for `python -m piper_tts`: first the venv that README.md
    // tells users to create, then whatever `python3` is on PATH.
    let venv_python = home_dir()
        .ok()
        .map(|h| h.join(".local/share/piper-venv/bin/python"))
        .filter(|p| p.is_file());
    for py in venv_python.into_iter().chain(which_in_path("python3")) {
        let cmd = PiperCommand::PythonModule(py);
        if let Some(ver) = verify_piper_version(&cmd) {
            return Some((cmd, Some(ver)));
        }
    }
    None
}

/// Name of the output-file option understood by the installed Piper.
///
/// piper-tts 1.x (pip package `piper-tts`, from `piper1-gpl`) accepts `--output-file`.
/// The legacy C++ `piper` binary accepted `--output_file`. argparse does not treat
/// `_` and `-` as equal, so the wrong spelling makes the whole call fail. The option
/// is picked from the command's own `--help` text; the modern spelling is the default.
pub(crate) fn output_file_flag(cmd: &PiperCommand) -> &'static str {
    let Ok(out) = cmd
        .command()
        .arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    else {
        return "--output-file";
    };
    let help = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if help.contains("--output-file") {
        "--output-file"
    } else if help.contains("--output_file") {
        "--output_file"
    } else {
        "--output-file"
    }
}

fn verify_piper_version(cmd: &PiperCommand) -> Option<String> {
    let out = cmd
        .command()
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let line = combined
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    if line.to_ascii_lowercase().contains("piper") {
        Some(line)
    } else {
        None
    }
}

pub fn default_voice_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(env_dir) = std::env::var("NEXORAVOICE_PIPER_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg_data.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("piper").join("voices"));
            dirs.push(PathBuf::from(trimmed).join("nexoravoice").join("voices"));
        }
    }
    if let Ok(home) = home_dir() {
        dirs.push(home.join(".local/share/piper/voices"));
        dirs.push(home.join(".local/share/nexoravoice/voices"));
    }
    dirs.push(PathBuf::from("/usr/share/piper-voices"));
    dirs.push(PathBuf::from("/usr/local/share/piper-voices"));
    dirs.sort();
    dirs.dedup();
    dirs
}

pub fn probe_engine(custom_dirs: &[PathBuf]) -> EngineInfo {
    let found = find_command();
    let voices = scan_voices(custom_dirs);
    let Some((cmd, version)) = found else {
        return EngineInfo {
            kind: EngineKind::Piper,
            installed: false,
            version: None,
            command_display: None,
            local_only: true,
            voice_count: voices.len(),
            status_note: if voices.is_empty() {
                "Не установлен (искались piper-tts, piper, python3 -m piper_tts).".to_string()
            } else {
                format!(
                    "Исполняемый файл Piper не найден, но обнаружено моделей: {}.",
                    voices.len()
                )
            },
            license: EngineKind::Piper.license_summary(),
            install_hint: EngineKind::Piper.install_hint_cachyos(),
        };
    };

    let has_ru = voices.iter().any(|v| v.lang_short == "ru");
    let has_kk = voices.iter().any(|v| v.lang_short == "kk");
    let status_note = if voices.is_empty() {
        "Движок найден, но локальные модели .onnx + .onnx.json не обнаружены.".to_string()
    } else {
        match (has_ru, has_kk) {
            (true, true) => {
                "Найден. Установлены модели для русского (ru) и казахского (kk).".to_string()
            }
            (true, false) => "Найден. Есть модели ru; модели kk не установлены.".to_string(),
            (false, true) => "Найден. Есть модели kk; модели ru не установлены.".to_string(),
            (false, false) => "Найден, но модели для ru/kk не установлены.".to_string(),
        }
    };

    EngineInfo {
        kind: EngineKind::Piper,
        installed: true,
        version,
        command_display: Some(cmd.display()),
        local_only: true,
        voice_count: voices.len(),
        status_note,
        license: EngineKind::Piper.license_summary(),
        install_hint: EngineKind::Piper.install_hint_cachyos(),
    }
}

pub fn scan_voices(custom_dirs: &[PathBuf]) -> Vec<VoiceInfo> {
    let mut dirs = default_voice_dirs();
    for d in custom_dirs {
        if !dirs.contains(d) {
            dirs.push(d.clone());
        }
    }
    scan_voices_in_dirs(&dirs)
}

pub fn scan_voices_in_dirs(dirs: &[PathBuf]) -> Vec<VoiceInfo> {
    let mut voices = Vec::new();
    let mut seen_models = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        collect_onnx_recursive(dir, 0, &mut seen_models, &mut voices);
    }
    voices.sort_by_key(|v| {
        let prio = match v.lang_short.as_str() {
            "ru" => 0,
            "kk" => 1,
            "en" => 2,
            _ => 3,
        };
        (
            prio,
            v.lang_code.to_ascii_lowercase(),
            v.display_name.to_ascii_lowercase(),
            v.speaker_id.unwrap_or(0),
        )
    });
    voices
}

fn collect_onnx_recursive(
    dir: &Path,
    depth: usize,
    seen_models: &mut Vec<PathBuf>,
    out: &mut Vec<VoiceInfo>,
) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_onnx_recursive(&path, depth + 1, seen_models, out);
            continue;
        }
        let is_onnx = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("onnx"));
        if !is_onnx {
            continue;
        }
        let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen_models.contains(&canonical) {
            continue;
        }
        let config_path = PathBuf::from(format!("{}.json", path.display()));
        if !config_path.is_file() {
            continue;
        }
        let Ok(parsed) = parse_piper_model(&path, &config_path) else {
            continue;
        };
        seen_models.push(canonical);
        out.extend(parsed);
    }
}

#[derive(Debug, Deserialize)]
struct PiperConfigJson {
    #[serde(default)]
    audio: PiperAudioJson,
    #[serde(default)]
    language: PiperLangJson,
    #[serde(default)]
    dataset: Option<String>,
    #[serde(default)]
    num_speakers: u32,
    #[serde(default)]
    speaker_id_map: BTreeMap<String, u32>,
    #[serde(default)]
    inference: PiperInferenceJson,
}

#[derive(Debug, Default, Deserialize)]
struct PiperAudioJson {
    #[serde(default)]
    sample_rate: Option<u32>,
    #[serde(default)]
    quality: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PiperLangJson {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    name_native: Option<String>,
    #[serde(default)]
    name_english: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PiperInferenceJson {
    #[serde(default)]
    length_scale: Option<f32>,
}

fn parse_piper_model(model_path: &Path, config_path: &Path) -> VoiceResult<Vec<VoiceInfo>> {
    let raw = fs::read(config_path).map_err(|e| VoiceError::Io {
        context: format!(
            "Не удалось прочитать конфиг модели {}",
            config_path.display()
        ),
        message: e.to_string(),
    })?;
    let cfg: PiperConfigJson = serde_json::from_slice(&raw).map_err(|e| VoiceError::Io {
        context: format!("Повреждён JSON модели {}", config_path.display()),
        message: e.to_string(),
    })?;

    let stem = model_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("piper-voice");
    let lang_code = cfg
        .language
        .code
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| guess_lang_from_filename(stem));
    let lang_short = normalize_lang_short(&lang_code);

    let base_name = cfg
        .dataset
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| stem.to_string());
    let quality = cfg
        .audio
        .quality
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| guess_quality_from_filename(stem));

    let license_note = read_model_card_license(model_path);
    let status_note = cfg
        .language
        .name_native
        .or(cfg.language.name_english)
        .map(|l| format!("Язык модели: {l}. Проверяйте лицензию MODEL_CARD перед коммерческим использованием."));

    let base_length_scale = cfg
        .inference
        .length_scale
        .filter(|v| v.is_finite() && *v > 0.1);

    let mut out = Vec::new();
    if cfg.num_speakers > 1 && !cfg.speaker_id_map.is_empty() {
        for (spk_name, spk_id) in cfg.speaker_id_map {
            let display = format!("{base_name} · {spk_name}");
            out.push(VoiceInfo {
                id: format!("piper:{}#{spk_id}", model_path.display()),
                engine: EngineKind::Piper,
                lang_short: lang_short.clone(),
                lang_code: lang_code.clone(),
                display_name: display,
                engine_voice_arg: stem.to_string(),
                gender_age: None,
                quality_label: format!("Нейросеть ({quality})"),
                sample_rate_hint: cfg.audio.sample_rate,
                model_path: Some(model_path.to_path_buf()),
                config_path: Some(config_path.to_path_buf()),
                speaker_id: Some(spk_id),
                base_length_scale,
                license_note: license_note.clone(),
                status_note: status_note.clone(),
            });
        }
    } else if cfg.num_speakers > 1 {
        for spk_id in 0..cfg.num_speakers.min(64) {
            out.push(VoiceInfo {
                id: format!("piper:{}#{spk_id}", model_path.display()),
                engine: EngineKind::Piper,
                lang_short: lang_short.clone(),
                lang_code: lang_code.clone(),
                display_name: format!("{base_name} (диктор #{spk_id})"),
                engine_voice_arg: stem.to_string(),
                gender_age: None,
                quality_label: format!("Нейросеть ({quality})"),
                sample_rate_hint: cfg.audio.sample_rate,
                model_path: Some(model_path.to_path_buf()),
                config_path: Some(config_path.to_path_buf()),
                speaker_id: Some(spk_id),
                base_length_scale,
                license_note: license_note.clone(),
                status_note: status_note.clone(),
            });
        }
    } else {
        out.push(VoiceInfo {
            id: format!("piper:{}", model_path.display()),
            engine: EngineKind::Piper,
            lang_short,
            lang_code,
            display_name: base_name,
            engine_voice_arg: stem.to_string(),
            gender_age: None,
            quality_label: format!("Нейросеть ({quality})"),
            sample_rate_hint: cfg.audio.sample_rate,
            model_path: Some(model_path.to_path_buf()),
            config_path: Some(config_path.to_path_buf()),
            speaker_id: None,
            base_length_scale,
            license_note,
            status_note,
        });
    }
    Ok(out)
}

fn read_model_card_license(model_path: &Path) -> String {
    let stem = model_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let parent = model_path.parent();
    let mut candidates = vec![PathBuf::from(format!(
        "{}.MODEL_CARD",
        model_path.display()
    ))];
    if let Some(dir) = parent {
        if !stem.is_empty() {
            candidates.push(dir.join(format!("{stem}.MODEL_CARD")));
        }
        candidates.push(dir.join("MODEL_CARD"));
        candidates.push(dir.join("MODEL_CARD.txt"));
    }
    for card in candidates {
        if !card.is_file() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&card) else {
            continue;
        };
        if let Some(line) = text
            .lines()
            .find(|l| l.to_ascii_lowercase().contains("license:"))
        {
            let cleaned = line.trim().trim_start_matches('*').trim();
            return format!(
                "Движок GPL-3.0; в MODEL_CARD указано: «{cleaned}» (проверяйте всю цепочку обучения модели)."
            );
        }
    }
    "Движок GPL-3.0; файл MODEL_CARD не найден — уточните лицензию самой модели отдельно."
        .to_string()
}

fn guess_lang_from_filename(stem: &str) -> String {
    let first = stem.split('-').next().unwrap_or("");
    if first.len() >= 2 {
        first.to_string()
    } else {
        "unknown".to_string()
    }
}

fn guess_quality_from_filename(stem: &str) -> String {
    let last = stem.rsplit('-').next().unwrap_or("unknown");
    match last {
        "x_low" => "x_low".to_string(),
        "low" => "low".to_string(),
        "medium" => "medium".to_string(),
        "high" => "high".to_string(),
        _ => "ONNX".to_string(),
    }
}

/// Команда Piper и имя опции вывода, найденные один раз. Без кэша каждая фраза запускала
/// `--version` и `--help` ещё до самого синтеза. Пока Piper не найден, кэш пуст и поиск
/// повторяется, поэтому установка Piper подхватывается без перезапуска.
static PIPER_SYNTH_CACHE: Mutex<Option<(PiperCommand, &'static str)>> = Mutex::new(None);

fn synthesis_command() -> Option<(PiperCommand, &'static str)> {
    let mut cache = PIPER_SYNTH_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(hit) = cache.as_ref() {
        return Some(hit.clone());
    }
    let (cmd, _) = find_command()?;
    let flag = output_file_flag(&cmd);
    *cache = Some((cmd.clone(), flag));
    Some((cmd, flag))
}

pub fn synthesize_raw_wav(req: &SynthesisRequest, cancel: &AtomicBool) -> VoiceResult<Vec<u8>> {
    let Some((piper_cmd, flag)) = synthesis_command() else {
        return Err(VoiceError::EngineNotInstalled {
            engine: EngineKind::Piper.display_name(),
            hint: EngineKind::Piper.install_hint_cachyos(),
        });
    };
    synthesize_with_flag(&piper_cmd, flag, req, cancel)
}

pub fn synthesize_raw_wav_with_command(
    piper_cmd: &PiperCommand,
    req: &SynthesisRequest,
    cancel: &AtomicBool,
) -> VoiceResult<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }
    let flag = output_file_flag(piper_cmd);
    synthesize_with_flag(piper_cmd, flag, req, cancel)
}

fn synthesize_with_flag(
    piper_cmd: &PiperCommand,
    output_flag: &str,
    req: &SynthesisRequest,
    cancel: &AtomicBool,
) -> VoiceResult<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }

    let model_path = req
        .voice
        .model_path
        .as_ref()
        .ok_or_else(|| VoiceError::VoiceNotFound(req.voice.id.clone()))?;
    let config_path = req
        .voice
        .config_path
        .as_ref()
        .ok_or_else(|| VoiceError::VoiceNotFound(req.voice.id.clone()))?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = PIPER_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let wav_path = std::env::temp_dir().join(format!(
        "nexoravoice-piper-{}-{stamp}-{seq}.wav",
        std::process::id()
    ));

    let base_ls = req.voice.base_length_scale.unwrap_or(1.0);
    let length_scale = (base_ls / req.clamped_speed()).clamp(0.35, 3.0);

    let mut cmd = piper_cmd.command();
    cmd.arg("--model")
        .arg(model_path)
        .arg("--config")
        .arg(config_path)
        .arg(output_flag)
        .arg(&wav_path)
        .arg("--length_scale")
        .arg(format!("{length_scale:.3}"));

    if let Some(spk) = req.voice.speaker_id {
        cmd.arg("--speaker").arg(spk.to_string());
    }

    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(&wav_path);
            VoiceError::ProcessFailed {
                program: "piper".to_string(),
                message: e.to_string(),
            }
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        let text_bytes = req.text.as_bytes().to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&text_bytes);
            let _ = stdin.write_all(b"\n");
        });
    }

    let stderr_handle = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = err.read_to_string(&mut buf);
            buf
        })
    });

    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&wav_path);
            return Err(VoiceError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&wav_path);
                return Err(VoiceError::ProcessFailed {
                    program: "piper".to_string(),
                    message: e.to_string(),
                });
            }
        }
    };

    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() {
        let _ = fs::remove_file(&wav_path);
        return Err(VoiceError::ProcessFailed {
            program: "piper".to_string(),
            message: stderr_text,
        });
    }

    let bytes = fs::read(&wav_path).map_err(|e| {
        let _ = fs::remove_file(&wav_path);
        VoiceError::Io {
            context: "Piper не создал выходной WAV-файл".to_string(),
            message: e.to_string(),
        }
    })?;
    let _ = fs::remove_file(&wav_path);
    Ok(bytes)
}
