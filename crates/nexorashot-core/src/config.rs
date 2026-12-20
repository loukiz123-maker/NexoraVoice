use crate::error::{CoreError, CoreResult};
use crate::model::now_unix_secs;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

const APP_DIR_NAME: &str = "nexorashot";
const MAX_RECENT_ITEMS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_project: bool,
    pub last_opened_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub recent: Vec<RecentEntry>,
    #[serde(default = "default_jpeg_quality")]
    pub default_jpeg_quality: u8,
    #[serde(default = "default_cache_mb")]
    pub max_cache_mb: u64,
}

fn default_jpeg_quality() -> u8 {
    90
}

fn default_cache_mb() -> u64 {
    256
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            default_jpeg_quality: default_jpeg_quality(),
            max_cache_mb: default_cache_mb(),
        }
    }
}

pub fn config_dir() -> CoreResult<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Ok(p.join(APP_DIR_NAME));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return Ok(PathBuf::from(home).join(".config").join(APP_DIR_NAME));
    }
    Err(CoreError::ConfigError {
        detail: "не удалось определить домашний каталог пользователя".to_string(),
    })
}

pub fn data_dir() -> CoreResult<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Ok(p.join(APP_DIR_NAME));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join(APP_DIR_NAME));
    }
    Err(CoreError::ConfigError {
        detail: "не удалось определить каталог данных пользователя".to_string(),
    })
}

pub fn recovery_dir() -> CoreResult<PathBuf> {
    Ok(data_dir()?.join("recovery"))
}

pub fn config_file_path() -> CoreResult<PathBuf> {
    Ok(config_dir()?.join("config.json"))
}

impl AppConfig {
    pub fn load() -> Self {
        let Ok(path) = config_file_path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) -> CoreResult<()> {
        let path = config_file_path()?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> CoreResult<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|e| CoreError::io("создать папку настроек", Some(parent.to_path_buf()), e))?;

        let data = serde_json::to_vec_pretty(self).map_err(|e| CoreError::ConfigError {
            detail: e.to_string(),
        })?;
        let tmp = parent.join(format!(".nexorashot-config-{}.tmp", std::process::id()));
        {
            let mut file = File::create(&tmp).map_err(|e| {
                CoreError::io("записать файл настроек", Some(tmp.clone()), e)
            })?;
            file.write_all(&data).map_err(|e| {
                CoreError::io("записать настройки", Some(tmp.clone()), e)
            })?;
            file.sync_all().map_err(|e| {
                CoreError::io("синхронизировать настройки", Some(tmp.clone()), e)
            })?;
        }
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            CoreError::io("сохранить настройки", Some(path.to_path_buf()), e)
        })?;
        Ok(())
    }

    pub fn record_recent(
        &mut self,
        path: PathBuf,
        name: String,
        width: u32,
        height: u32,
        is_project: bool,
    ) {
        self.recent.retain(|r| r.path != path);
        self.recent.insert(
            0,
            RecentEntry {
                path,
                name,
                width,
                height,
                is_project,
                last_opened_unix: now_unix_secs(),
            },
        );
        if self.recent.len() > MAX_RECENT_ITEMS {
            self.recent.truncate(MAX_RECENT_ITEMS);
        }
    }

    pub fn remove_recent(&mut self, path: &Path) {
        self.recent.retain(|r| r.path != path);
    }
}

/// Форматирует Unix-метку времени (UTC) в читаемый вид `ДД.ММ.ГГГГ ЧЧ:ММ`.
/// Без внешних зависимостей (алгоритм Говарда Хиннанта).
pub fn format_unix_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{d:02}.{m:02}.{year:04} {hour:02}:{minute:02} UTC")
}

/// Форматирует размер в байтах по-русски (`124 КБ`, `3,4 МБ`).
pub fn format_bytes_ru(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КБ", bytes as f64 / 1024.0).replace('.', ",")
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} МБ", bytes as f64 / (1024.0 * 1024.0)).replace('.', ",")
    } else {
        format!("{:.2} ГБ", bytes as f64 / (1024.0 * 1024.0 * 1024.0)).replace('.', ",")
    }
}
