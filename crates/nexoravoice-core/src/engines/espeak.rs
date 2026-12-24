use crate::error::{VoiceError, VoiceResult};
use crate::model::{normalize_lang_short, EngineInfo, EngineKind, SynthesisRequest, VoiceInfo};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static ESPEAK_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn find_binary() -> Option<PathBuf> {
    which_in_path("espeak-ng")
}

pub fn probe_engine() -> EngineInfo {
    let Some(bin) = find_binary() else {
        return EngineInfo {
            kind: EngineKind::EspeakNg,
            installed: false,
            version: None,
            command_display: None,
            local_only: true,
            voice_count: 0,
            status_note: "Не установлен в системе.".to_string(),
            license: EngineKind::EspeakNg.license_summary(),
            install_hint: EngineKind::EspeakNg.install_hint_cachyos(),
        };
    };

    let version = Command::new(&bin)
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()
        .and_then(|o| {
            let txt = String::from_utf8_lossy(&o.stdout);
            let line = txt.lines().next().unwrap_or("").trim().to_string();
            if line.is_empty() {
                None
            } else {
                Some(line)
            }
        });

    let voices = list_voices_with_binary(&bin).unwrap_or_default();
    let has_ru = voices.iter().any(|v| v.lang_short == "ru");
    let has_kk = voices.iter().any(|v| v.lang_short == "kk");
    let status_note = match (has_ru, has_kk) {
        (true, true) => {
            "Найден. Есть русский (ru) и казахский (kk, в статусе testing).".to_string()
        }
        (true, false) => "Найден. Есть русский (ru); казахский (kk) отсутствует.".to_string(),
        (false, true) => "Найден. Есть казахский (kk); русский (ru) отсутствует.".to_string(),
        (false, false) => "Найден, но голоса ru/kk не обнаружены.".to_string(),
    };

    EngineInfo {
        kind: EngineKind::EspeakNg,
        installed: true,
        version,
        command_display: Some(bin.display().to_string()),
        local_only: true,
        voice_count: voices.len(),
        status_note,
        license: EngineKind::EspeakNg.license_summary(),
        install_hint: EngineKind::EspeakNg.install_hint_cachyos(),
    }
}

pub fn list_voices() -> VoiceResult<Vec<VoiceInfo>> {
    let Some(bin) = find_binary() else {
        return Ok(Vec::new());
    };
    list_voices_with_binary(&bin)
}

fn list_voices_with_binary(bin: &Path) -> VoiceResult<Vec<VoiceInfo>> {
    let output = Command::new(bin)
        .arg("--voices")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| VoiceError::ProcessFailed {
            program: "espeak-ng".to_string(),
            message: e.to_string(),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(VoiceError::ProcessFailed {
            program: "espeak-ng".to_string(),
            message: stderr.to_string(),
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_voices_table(&stdout))
}

/// Разбирает таблицу `espeak-ng --voices`:
/// `Pty Language Age/Gender VoiceName File Other Languages`
pub fn parse_voices_table(output: &str) -> Vec<VoiceInfo> {
    let mut voices = Vec::new();
    for line in output.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        // Пропускаем заголовок (`Pty Language ...`) и служебные строки.
        if !cols[0].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let lang_code = cols[1].trim();
        let age_gender = cols[2].trim();
        let raw_name = cols[3].replace('_', " ");
        let lang_short = normalize_lang_short(lang_code);
        if lang_short.is_empty() {
            continue;
        }

        let gender_age = if age_gender == "--/-" || age_gender.is_empty() {
            None
        } else {
            Some(age_gender.to_string())
        };

        let status_note = if lang_short == "kk" {
            Some(
                "В upstream espeak-ng казахский язык имеет статус «testing» (экспериментальный). Оцените произношение на слух."
                    .to_string(),
            )
        } else if lang_code.eq_ignore_ascii_case("ru-lv") {
            Some("Региональный вариант русского (Латвия).".to_string())
        } else if lang_code.eq_ignore_ascii_case("ru-cl") {
            Some("Классический вариант русского словаря espeak-ng.".to_string())
        } else {
            None
        };

        let id = format!("espeak-ng:{lang_code}");
        if voices.iter().any(|v: &VoiceInfo| v.id == id) {
            continue;
        }

        voices.push(VoiceInfo {
            id,
            engine: EngineKind::EspeakNg,
            lang_short,
            lang_code: lang_code.to_string(),
            display_name: raw_name,
            engine_voice_arg: lang_code.to_string(),
            gender_age,
            quality_label: "Формантный (механический)".to_string(),
            sample_rate_hint: Some(22050),
            model_path: None,
            config_path: None,
            speaker_id: None,
            base_length_scale: None,
            license_note: "GPL-3.0 (входит в espeak-ng)".to_string(),
            status_note,
        });
    }

    // Русский и казахский всегда показываем сверху для удобства.
    voices.sort_by_key(|v| {
        let prio = match v.lang_code.to_ascii_lowercase().as_str() {
            "ru" => 0,
            "kk" => 1,
            s if s.starts_with("ru-") => 2,
            "en-us" | "en-gb" | "en" => 3,
            _ if v.lang_short == "en" => 4,
            _ => 5,
        };
        (
            prio,
            v.lang_code.to_ascii_lowercase(),
            v.display_name.to_ascii_lowercase(),
        )
    });
    voices
}

pub fn synthesize_raw_wav(req: &SynthesisRequest, cancel: &AtomicBool) -> VoiceResult<Vec<u8>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }
    let bin = find_binary().ok_or(VoiceError::EngineNotInstalled {
        engine: EngineKind::EspeakNg.display_name(),
        hint: EngineKind::EspeakNg.install_hint_cachyos(),
    })?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ESPEAK_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir();
    let txt_path = tmp_dir.join(format!(
        "nexoravoice-in-{}-{stamp}-{seq}.txt",
        std::process::id()
    ));
    let wav_path = tmp_dir.join(format!(
        "nexoravoice-out-{}-{stamp}-{seq}.wav",
        std::process::id()
    ));

    fs::write(&txt_path, req.text.as_bytes()).map_err(|e| VoiceError::Io {
        context: "Не удалось создать временный текстовый файл".to_string(),
        message: e.to_string(),
    })?;

    let wpm = (175.0 * req.clamped_speed()).round().clamp(80.0, 450.0) as u32;
    let pitch = req.clamped_pitch();

    let mut child = Command::new(&bin)
        .arg("-v")
        .arg(&req.voice.engine_voice_arg)
        .arg("-s")
        .arg(wpm.to_string())
        .arg("-p")
        .arg(pitch.to_string())
        // Базовая амплитуда 100; финальную громкость применяем в едином WAV-обработчике.
        .arg("-a")
        .arg("100")
        .arg("-w")
        .arg(&wav_path)
        .arg("-f")
        .arg(&txt_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(&txt_path);
            let _ = fs::remove_file(&wav_path);
            VoiceError::ProcessFailed {
                program: "espeak-ng".to_string(),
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
                    program: "espeak-ng".to_string(),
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
            program: "espeak-ng".to_string(),
            message: stderr_text,
        });
    }

    let bytes = fs::read(&wav_path).map_err(|e| {
        let _ = fs::remove_file(&wav_path);
        VoiceError::Io {
            context: "espeak-ng не создал выходной WAV-файл".to_string(),
            message: e.to_string(),
        }
    })?;
    let _ = fs::remove_file(&wav_path);
    Ok(bytes)
}

pub(crate) fn which_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}
