use crate::config::home_dir;
use crate::engines::espeak::which_in_path;
use crate::error::{VoiceError, VoiceResult};
use crate::model::normalize_lang_short;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Официальный каталог и базовый URL из `OHF-Voice/piper1-gpl/src/piper_tts/download_voices.py`.
pub const PIPER_VOICES_JSON_URL: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/voices.json?download=true";
pub const PIPER_RESOLVE_BASE_URL: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/main";

static DOWNLOAD_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct RemotePiperVoice {
    pub key: String,
    pub name: String,
    pub lang_code: String,
    pub lang_short: String,
    pub lang_label: String,
    pub quality: String,
    pub num_speakers: u32,
    pub onnx_rel_path: String,
    pub json_rel_path: String,
    pub model_card_rel_path: Option<String>,
    pub total_size_bytes: u64,
}

impl RemotePiperVoice {
    pub fn file_stem(&self) -> String {
        Path::new(&self.onnx_rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.key)
            .to_string()
    }
}

#[derive(Debug, Deserialize)]
struct VoicesEntryJson {
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    num_speakers: u32,
    #[serde(default)]
    language: VoicesLangJson,
    #[serde(default)]
    files: BTreeMap<String, VoiceFileJson>,
}

#[derive(Debug, Default, Deserialize)]
struct VoicesLangJson {
    #[serde(default)]
    code: String,
    #[serde(default)]
    name_native: Option<String>,
    #[serde(default)]
    name_english: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct VoiceFileJson {
    #[serde(default)]
    size_bytes: u64,
}

pub fn detect_curl() -> Option<PathBuf> {
    which_in_path("curl")
}

pub fn default_download_dir() -> VoiceResult<PathBuf> {
    if let Ok(env_dir) = std::env::var("NEXORAVOICE_PIPER_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg_data.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("piper").join("voices"));
        }
    }
    Ok(home_dir()?.join(".local/share/piper/voices"))
}

pub fn parse_voices_catalog(json_bytes: &[u8]) -> VoiceResult<Vec<RemotePiperVoice>> {
    let map: BTreeMap<String, VoicesEntryJson> =
        serde_json::from_slice(json_bytes).map_err(|e| {
            VoiceError::Config(format!(
                "Не удалось разобрать каталог моделей Piper (voices.json): {e}"
            ))
        })?;

    let mut out = Vec::new();
    for (entry_key, entry) in map {
        let key = entry.key.unwrap_or(entry_key);
        let Some(onnx_rel) = entry
            .files
            .keys()
            .find(|p| p.ends_with(".onnx") && !p.contains(".."))
            .cloned()
        else {
            continue;
        };
        let Some(json_rel) = entry
            .files
            .keys()
            .find(|p| p.ends_with(".onnx.json") && !p.contains(".."))
            .cloned()
        else {
            continue;
        };
        let model_card_rel = entry
            .files
            .keys()
            .find(|p| p.ends_with("MODEL_CARD") && !p.contains(".."))
            .cloned();

        let total_size_bytes = entry
            .files
            .get(&onnx_rel)
            .map(|f| f.size_bytes)
            .unwrap_or(0)
            .saturating_add(
                entry
                    .files
                    .get(&json_rel)
                    .map(|f| f.size_bytes)
                    .unwrap_or(0),
            );

        let lang_code = entry.language.code;
        let lang_short = normalize_lang_short(&lang_code);
        let lang_label = entry
            .language
            .name_native
            .or(entry.language.name_english)
            .unwrap_or_else(|| lang_code.clone());
        let name = entry.name.unwrap_or_else(|| key.clone());
        let quality = entry.quality.unwrap_or_else(|| "unknown".to_string());

        out.push(RemotePiperVoice {
            key,
            name,
            lang_code,
            lang_short,
            lang_label,
            quality,
            num_speakers: entry.num_speakers.max(1),
            onnx_rel_path: onnx_rel,
            json_rel_path: json_rel,
            model_card_rel_path: model_card_rel,
            total_size_bytes,
        });
    }

    // Сначала показываем русские, затем казахские и английские модели.
    out.sort_by_key(|v| {
        let prio = match v.lang_short.as_str() {
            "ru" => 0,
            "kk" => 1,
            "en" => 2,
            _ => 3,
        };
        (
            prio,
            v.lang_code.to_ascii_lowercase(),
            v.name.to_ascii_lowercase(),
            v.quality.to_ascii_lowercase(),
        )
    });
    Ok(out)
}

/// Загружает каталог моделей Piper (выполняется ТОЛЬКО по явному нажатию пользователя).
pub fn fetch_catalog_https(cancel: &AtomicBool) -> VoiceResult<Vec<RemotePiperVoice>> {
    let Some(curl) = detect_curl() else {
        return Err(VoiceError::EngineNotInstalled {
            engine: "curl (для загрузки моделей Piper)",
            hint: "На Arch Linux / CachyOS: sudo pacman -S curl. Вы также можете скачать .onnx + .onnx.json вручную и добавить папку.",
        });
    };
    if !PIPER_VOICES_JSON_URL.starts_with("https://") {
        return Err(VoiceError::Config(
            "Разрешён только защищённый протокол HTTPS.".to_string(),
        ));
    }
    fetch_catalog_with_curl(&curl, PIPER_VOICES_JSON_URL, cancel)
}

pub fn fetch_catalog_with_curl(
    curl: &Path,
    catalog_url: &str,
    cancel: &AtomicBool,
) -> VoiceResult<Vec<RemotePiperVoice>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = DOWNLOAD_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = std::env::temp_dir().join(format!(
        "nexoravoice-voices-catalog-{}-{stamp}-{seq}.json",
        std::process::id()
    ));

    run_curl_to_file(curl, catalog_url, &tmp_path, cancel, 60)?;
    let bytes = fs::read(&tmp_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        VoiceError::Io {
            context: "Не удалось прочитать загруженный каталог моделей Piper".to_string(),
            message: e.to_string(),
        }
    })?;
    let _ = fs::remove_file(&tmp_path);
    parse_voices_catalog(&bytes)
}

/// Скачивает `.onnx`, `.onnx.json` и `MODEL_CARD` выбранной модели Piper в `dest_dir`
/// (выполняется ТОЛЬКО после явного согласия и нажатия пользователя).
pub fn download_piper_voice_https(
    voice: &RemotePiperVoice,
    dest_dir: &Path,
    cancel: &AtomicBool,
) -> VoiceResult<PathBuf> {
    let Some(curl) = detect_curl() else {
        return Err(VoiceError::EngineNotInstalled {
            engine: "curl (для загрузки моделей Piper)",
            hint: "На Arch Linux / CachyOS: sudo pacman -S curl.",
        });
    };
    if !PIPER_RESOLVE_BASE_URL.starts_with("https://") {
        return Err(VoiceError::Config(
            "Разрешён только защищённый протокол HTTPS.".to_string(),
        ));
    }
    download_piper_voice_with_curl(&curl, PIPER_RESOLVE_BASE_URL, voice, dest_dir, cancel)
}

pub fn download_piper_voice_with_curl(
    curl: &Path,
    base_url: &str,
    voice: &RemotePiperVoice,
    dest_dir: &Path,
    cancel: &AtomicBool,
) -> VoiceResult<PathBuf> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }
    if voice.onnx_rel_path.contains("..")
        || voice.json_rel_path.contains("..")
        || voice
            .model_card_rel_path
            .as_deref()
            .is_some_and(|p| p.contains(".."))
    {
        return Err(VoiceError::Config(
            "Небезопасный путь файла в каталоге моделей.".to_string(),
        ));
    }

    fs::create_dir_all(dest_dir).map_err(|e| VoiceError::Io {
        context: format!("Не удалось создать папку моделей {}", dest_dir.display()),
        message: e.to_string(),
    })?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = DOWNLOAD_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging = dest_dir.join(format!(
        ".nexoravoice-dl-{}-{stamp}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&staging).map_err(|e| VoiceError::Io {
        context: "Не удалось создать временную папку загрузки".to_string(),
        message: e.to_string(),
    })?;

    let clean_base = base_url.trim_end_matches('/');
    let onnx_name = Path::new(&voice.onnx_rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.onnx");
    let json_name = format!("{onnx_name}.json");
    let card_name = format!("{}.MODEL_CARD", voice.file_stem());

    let onnx_tmp = staging.join(onnx_name);
    let json_tmp = staging.join(&json_name);
    let card_tmp = staging.join(&card_name);

    let result = (|| -> VoiceResult<PathBuf> {
        let json_url = format!(
            "{clean_base}/{}?download=true",
            voice.json_rel_path.trim_start_matches('/')
        );
        run_curl_to_file(curl, &json_url, &json_tmp, cancel, 120)?;
        let json_bytes = fs::read(&json_tmp).map_err(|e| VoiceError::Io {
            context: "Не удалось прочитать загруженный .onnx.json".to_string(),
            message: e.to_string(),
        })?;
        // Проверяем, что загруженный конфиг — валидный JSON.
        let _: serde_json::Value = serde_json::from_slice(&json_bytes).map_err(|e| {
            VoiceError::Config(format!(
                "Загруженный файл конфигурации Piper повреждён: {e}"
            ))
        })?;

        let onnx_url = format!(
            "{clean_base}/{}?download=true",
            voice.onnx_rel_path.trim_start_matches('/')
        );
        run_curl_to_file(curl, &onnx_url, &onnx_tmp, cancel, 900)?;
        let onnx_size = fs::metadata(&onnx_tmp).map(|m| m.len()).unwrap_or(0);
        if onnx_size == 0 {
            return Err(VoiceError::Config(
                "Загружен пустой файл модели .onnx.".to_string(),
            ));
        }

        let has_card = if let Some(rel_card) = &voice.model_card_rel_path {
            let card_url = format!(
                "{clean_base}/{}?download=true",
                rel_card.trim_start_matches('/')
            );
            run_curl_to_file(curl, &card_url, &card_tmp, cancel, 60).is_ok()
        } else {
            false
        };

        let onnx_dest = dest_dir.join(onnx_name);
        let json_dest = dest_dir.join(&json_name);
        fs::rename(&json_tmp, &json_dest).map_err(|e| VoiceError::Io {
            context: "Не удалось сохранить конфигурацию модели Piper".to_string(),
            message: e.to_string(),
        })?;
        fs::rename(&onnx_tmp, &onnx_dest).map_err(|e| VoiceError::Io {
            context: "Не удалось сохранить файл модели Piper".to_string(),
            message: e.to_string(),
        })?;
        if has_card {
            let _ = fs::rename(&card_tmp, dest_dir.join(&card_name));
        }
        Ok(onnx_dest)
    })();

    let _ = fs::remove_dir_all(&staging);
    result
}

fn run_curl_to_file(
    curl: &Path,
    url: &str,
    out_path: &Path,
    cancel: &AtomicBool,
    max_time_secs: u32,
) -> VoiceResult<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VoiceError::Cancelled);
    }
    let mut child = Command::new(curl)
        .arg("--fail")
        .arg("--location")
        .arg("--silent")
        .arg("--show-error")
        .arg("--connect-timeout")
        .arg("20")
        .arg("--max-time")
        .arg(max_time_secs.to_string())
        .arg("--output")
        .arg(out_path)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| VoiceError::ProcessFailed {
            program: "curl".to_string(),
            message: e.to_string(),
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
            let _ = fs::remove_file(out_path);
            return Err(VoiceError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(out_path);
                return Err(VoiceError::ProcessFailed {
                    program: "curl".to_string(),
                    message: e.to_string(),
                });
            }
        }
    };

    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() {
        let _ = fs::remove_file(out_path);
        return Err(VoiceError::ProcessFailed {
            program: "curl".to_string(),
            message: stderr_text,
        });
    }
    Ok(())
}
