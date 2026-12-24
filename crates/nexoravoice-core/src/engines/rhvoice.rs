use crate::config::home_dir;
use crate::engines::espeak::which_in_path;
use crate::error::{VoiceError, VoiceResult};
use crate::model::{EngineInfo, EngineKind, SynthesisRequest, VoiceInfo};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static RHVOICE_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn find_binary() -> Option<PathBuf> {
    which_in_path("RHVoice-test").or_else(|| which_in_path("rhvoice-test"))
}

pub fn default_voice_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(data_path) = std::env::var("RHVOICE_DATA_PATH") {
        let trimmed = data_path.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("voices"));
        }
    }
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg_data.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("RHVoice").join("voices"));
        }
    }
    if let Ok(home) = home_dir() {
        dirs.push(home.join(".local/share/RHVoice/voices"));
    }
    dirs.push(PathBuf::from("/usr/share/RHVoice/voices"));
    dirs.push(PathBuf::from("/usr/local/share/RHVoice/voices"));
    dirs.sort();
    dirs.dedup();
    dirs
}

pub fn probe_engine() -> EngineInfo {
    let Some(bin) = find_binary() else {
        return EngineInfo {
            kind: EngineKind::RhVoice,
            installed: false,
            version: None,
            command_display: None,
            local_only: true,
            voice_count: 0,
            status_note: "Не установлен в системе (в RHVoice нет казахского языка kk).".to_string(),
            license: EngineKind::RhVoice.license_summary(),
            install_hint: EngineKind::RhVoice.install_hint_cachyos(),
        };
    };

    let version = Command::new(&bin)
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()
        .and_then(|o| {
            let txt = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            txt.lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(ToOwned::to_owned)
        });

    let voices = scan_voices();
    let has_ru = voices.iter().any(|v| v.lang_short == "ru");
    let status_note = if voices.is_empty() {
        "Найден RHVoice-test, но голосовые пакеты (voice.info) не обнаружены. Казахского языка в RHVoice нет."
            .to_string()
    } else if has_ru {
        "Найден. Есть русские голоса (ru); казахский язык (kk) в RHVoice отсутствует.".to_string()
    } else {
        "Найден. Русские (ru) и казахские (kk) голоса отсутствуют (казахский не поддерживается RHVoice)."
            .to_string()
    };

    EngineInfo {
        kind: EngineKind::RhVoice,
        installed: true,
        version,
        command_display: Some(bin.display().to_string()),
        local_only: true,
        voice_count: voices.len(),
        status_note,
        license: EngineKind::RhVoice.license_summary(),
        install_hint: EngineKind::RhVoice.install_hint_cachyos(),
    }
}

pub fn scan_voices() -> Vec<VoiceInfo> {
    scan_voices_in_dirs(&default_voice_dirs())
}

pub fn scan_voices_in_dirs(dirs: &[PathBuf]) -> Vec<VoiceInfo> {
    let mut voices = Vec::new();
    let mut seen_ids = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let vdir = entry.path();
            if !vdir.is_dir() {
                continue;
            }
            let info_path = vdir.join("voice.info");
            if !info_path.is_file() {
                continue;
            }
            if let Some(voice) = parse_voice_info(&info_path) {
                if !seen_ids.contains(&voice.id) {
                    seen_ids.push(voice.id.clone());
                    voices.push(voice);
                }
            }
        }
    }
    voices.sort_by_key(|v| {
        let prio = match v.lang_short.as_str() {
            "ru" => 0,
            "en" => 1,
            _ => 2,
        };
        (
            prio,
            v.lang_short.clone(),
            v.display_name.to_ascii_lowercase(),
        )
    });
    voices
}

pub fn parse_voice_info(path: &Path) -> Option<VoiceInfo> {
    let content = fs::read_to_string(path).ok()?;
    let mut name: Option<String> = None;
    let mut language: Option<String> = None;
    let mut gender: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "name" => name = Some(val.to_string()),
            "language" => language = Some(val.to_string()),
            "gender" => gender = Some(val.to_string()),
            _ => {}
        }
    }

    let name = name?;
    let language = language?;
    let (lang_short, lang_code) = map_rhvoice_language(&language);
    let id = format!("rhvoice:{}", name.to_ascii_lowercase());

    Some(VoiceInfo {
        id,
        engine: EngineKind::RhVoice,
        lang_short: lang_short.to_string(),
        lang_code: lang_code.to_string(),
        display_name: name.clone(),
        engine_voice_arg: name,
        gender_age: gender,
        quality_label: "Синтезатор речи (RHVoice)".to_string(),
        sample_rate_hint: Some(24000),
        model_path: None,
        config_path: None,
        speaker_id: None,
        base_length_scale: None,
        license_note:
            "Движок GPL-2.0; лицензия конкретного голоса определяется его пакетом RHVoice."
                .to_string(),
        status_note: Some("Поддержка казахского языка (kk) в RHVoice отсутствует.".to_string()),
    })
}

fn map_rhvoice_language(language: &str) -> (&'static str, String) {
    match language.trim().to_ascii_lowercase().as_str() {
        "russian" => ("ru", "ru".to_string()),
        "english" => ("en", "en".to_string()),
        "ukrainian" => ("uk", "uk".to_string()),
        "belarusian" => ("be", "be".to_string()),
        "kyrgyz" => ("ky", "ky".to_string()),
        "tatar" => ("tt", "tt".to_string()),
        "uzbek" => ("uz", "uz".to_string()),
        "polish" => ("pl", "pl".to_string()),
        "czech" => ("cs", "cs".to_string()),
        "slovak" => ("sk", "sk".to_string()),
        "spanish" => ("es", "es".to_string()),
        "georgian" => ("ka", "ka".to_string()),
        "albanian" => ("sq", "sq".to_string()),
        "croatian" => ("hr", "hr".to_string()),
        "macedonian" => ("mk", "mk".to_string()),
        "serbian" => ("sr", "sr".to_string()),
        "romanian" => ("ro", "ro".to_string()),
        "esperanto" => ("eo", "eo".to_string()),
        "luxembourgish" => ("lb", "lb".to_string()),
        "brazilian-portuguese" => ("pt", "pt-BR".to_string()),
        other => ("other", other.to_string()),
    }
}

pub fn synthesize_raw_wav(req: &SynthesisRequest, cancel: &AtomicBool) -> VoiceResult<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }
    let bin = find_binary().ok_or(VoiceError::EngineNotInstalled {
        engine: EngineKind::RhVoice.display_name(),
        hint: EngineKind::RhVoice.install_hint_cachyos(),
    })?;
    synthesize_raw_wav_with_binary(&bin, req, cancel)
}

pub fn synthesize_raw_wav_with_binary(
    bin: &Path,
    req: &SynthesisRequest,
    cancel: &AtomicBool,
) -> VoiceResult<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = RHVOICE_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir();
    let txt_path = tmp_dir.join(format!(
        "nexoravoice-rh-in-{}-{stamp}-{seq}.txt",
        std::process::id()
    ));
    let wav_path = tmp_dir.join(format!(
        "nexoravoice-rh-out-{}-{stamp}-{seq}.wav",
        std::process::id()
    ));

    fs::write(&txt_path, req.text.as_bytes()).map_err(|e| VoiceError::Io {
        context: "Не удалось создать временный текстовый файл для RHVoice".to_string(),
        message: e.to_string(),
    })?;

    // Флаги проверены по upstream RHVoice/RHVoice src/test/test.cpp:
    // -p profile, -r rate (%), -t pitch (%), -v volume (%), -i input, -o output.
    let rate_pct = (req.clamped_speed() * 100.0).round().clamp(50.0, 200.0) as u32;
    let pitch_pct = (50 + u32::from(req.clamped_pitch())).clamp(50, 149);

    let mut child = Command::new(bin)
        .arg("-p")
        .arg(&req.voice.engine_voice_arg)
        .arg("-r")
        .arg(rate_pct.to_string())
        .arg("-t")
        .arg(pitch_pct.to_string())
        .arg("-v")
        .arg("100")
        .arg("-i")
        .arg(&txt_path)
        .arg("-o")
        .arg(&wav_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(&txt_path);
            let _ = fs::remove_file(&wav_path);
            VoiceError::ProcessFailed {
                program: "RHVoice-test".to_string(),
                message: e.to_string(),
            }
        })?;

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
            let _ = fs::remove_file(&txt_path);
            let _ = fs::remove_file(&wav_path);
            return Err(VoiceError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&txt_path);
                let _ = fs::remove_file(&wav_path);
                return Err(VoiceError::ProcessFailed {
                    program: "RHVoice-test".to_string(),
                    message: e.to_string(),
                });
            }
        }
    };

    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let _ = fs::remove_file(&txt_path);

    if !status.success() {
        let _ = fs::remove_file(&wav_path);
        return Err(VoiceError::ProcessFailed {
            program: "RHVoice-test".to_string(),
            message: stderr_text,
        });
    }

    let bytes = fs::read(&wav_path).map_err(|e| {
        let _ = fs::remove_file(&wav_path);
        VoiceError::Io {
            context: "RHVoice-test не создал выходной WAV-файл".to_string(),
            message: e.to_string(),
        }
    })?;
    let _ = fs::remove_file(&wav_path);
    Ok(bytes)
}
