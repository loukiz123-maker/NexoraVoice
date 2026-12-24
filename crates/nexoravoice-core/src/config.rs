use crate::error::{VoiceError, VoiceResult};
use crate::export::OutputFormat;
use crate::model::{EngineKind, TargetSampleRate};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Настройки приложения. Не сохраняет озвученный текст и голосовые данные на диск.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub last_engine: Option<EngineKind>,
    pub last_voice_id: Option<String>,
    pub speed: f32,
    pub volume: f32,
    pub pitch: u8,
    pub normalize_peak: bool,
    pub target_sample_rate: TargetSampleRate,
    pub output_format: OutputFormat,
    pub favorite_voices: Vec<String>,
    pub last_export_dir: Option<PathBuf>,
    pub custom_piper_dirs: Vec<PathBuf>,
    /// Preferred audio player id (`pw-play`, `paplay`, `aplay`, `ffplay`); `None` = automatic.
    pub preferred_player: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            last_engine: None,
            last_voice_id: None,
            speed: 1.0,
            volume: 1.0,
            pitch: 50,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
            output_format: OutputFormat::Wav,
            favorite_voices: Vec::new(),
            last_export_dir: None,
            custom_piper_dirs: Vec::new(),
            preferred_player: None,
        }
    }
}

pub fn config_file_path() -> VoiceResult<PathBuf> {
    let base = if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            PathBuf::from(trimmed)
        } else {
            home_dir()?.join(".config")
        }
    } else {
        home_dir()?.join(".config")
    };
    Ok(base.join("nexoravoice").join("config.json"))
}

pub fn home_dir() -> VoiceResult<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| VoiceError::Config("Переменная окружения HOME не задана.".to_string()))
}

pub fn load_config_from(path: &Path) -> AppConfig {
    let Ok(bytes) = fs::read(path) else {
        return AppConfig::default();
    };
    let mut cfg: AppConfig = serde_json::from_slice(&bytes).unwrap_or_default();
    cfg.speed = cfg.speed.clamp(0.5, 2.0);
    cfg.volume = cfg.volume.clamp(0.0, 2.0);
    cfg.pitch = cfg.pitch.clamp(0, 99);
    cfg
}

pub fn save_config_to(path: &Path, cfg: &AppConfig) -> VoiceResult<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| VoiceError::Io {
        context: format!("Не удалось создать папку настроек {}", parent.display()),
        message: e.to_string(),
    })?;
    let json = serde_json::to_vec_pretty(cfg)
        .map_err(|e| VoiceError::Config(format!("Ошибка сериализации настроек: {e}")))?;

    let tmp_path = parent.join(format!(".config-tmp-{}.json", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(&json)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(VoiceError::Io {
            context: "Не удалось записать настройки".to_string(),
            message: e.to_string(),
        });
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(VoiceError::Io {
            context: "Не удалось сохранить настройки".to_string(),
            message: e.to_string(),
        });
    }
    Ok(())
}

pub fn load_config() -> AppConfig {
    match config_file_path() {
        Ok(p) => load_config_from(&p),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(cfg: &AppConfig) -> VoiceResult<()> {
    let path = config_file_path()?;
    save_config_to(&path, cfg)
}
