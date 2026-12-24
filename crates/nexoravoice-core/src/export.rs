use crate::engines::espeak::which_in_path;
use crate::error::{VoiceError, VoiceResult};
use crate::wav::save_wav_atomic;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static EXPORT_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Wav,
    Flac,
    Ogg,
    Mp3,
}

impl OutputFormat {
    pub fn all() -> [Self; 4] {
        [Self::Wav, Self::Flac, Self::Ogg, Self::Mp3]
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
            Self::Mp3 => "mp3",
        }
    }

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Wav => "WAV (PCM 16-bit, для NexoraStudio)",
            Self::Flac => "FLAC (сжатие без потерь, нужен ffmpeg)",
            Self::Ogg => "OGG Vorbis (компактный, нужен ffmpeg)",
            Self::Mp3 => "MP3 (совместимый, нужен ffmpeg)",
        }
    }

    pub fn dialog_filter_name(self) -> &'static str {
        match self {
            Self::Wav => "Аудио WAV (PCM 16-bit)",
            Self::Flac => "Аудио FLAC (без потерь)",
            Self::Ogg => "Аудио OGG Vorbis",
            Self::Mp3 => "Аудио MP3",
        }
    }

    pub fn requires_ffmpeg(self) -> bool {
        !matches!(self, Self::Wav)
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "wav" => Some(Self::Wav),
            "flac" => Some(Self::Flac),
            "ogg" | "oga" | "vorbis" => Some(Self::Ogg),
            "mp3" => Some(Self::Mp3),
            _ => None,
        }
    }

    pub fn from_path_extension(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_name)
    }
}

pub fn detect_ffmpeg() -> Option<PathBuf> {
    which_in_path("ffmpeg")
}

/// Атомарно сохраняет синтезированное аудио в выбранном формате (WAV напрямую,
/// FLAC/OGG/MP3 через локальный `ffmpeg`). Не выполняет сетевых обращений.
pub fn export_audio_atomic(
    path: &Path,
    wav_bytes: &[u8],
    format: OutputFormat,
    allow_overwrite: bool,
) -> VoiceResult<usize> {
    if format == OutputFormat::Wav {
        save_wav_atomic(path, wav_bytes, allow_overwrite)?;
        return Ok(wav_bytes.len());
    }

    let Some(ffmpeg) = detect_ffmpeg() else {
        return Err(VoiceError::EngineNotInstalled {
            engine: "ffmpeg (для экспорта FLAC/OGG/MP3)",
            hint: "На Arch Linux / CachyOS: sudo pacman -S ffmpeg. Либо выберите формат WAV (работает без ffmpeg).",
        });
    };
    export_audio_with_ffmpeg(&ffmpeg, path, wav_bytes, format, allow_overwrite)
}

pub fn export_audio_with_ffmpeg(
    ffmpeg: &Path,
    path: &Path,
    wav_bytes: &[u8],
    format: OutputFormat,
    allow_overwrite: bool,
) -> VoiceResult<usize> {
    if path.exists() && !allow_overwrite {
        return Err(VoiceError::FileAlreadyExists(path.to_path_buf()));
    }
    if format == OutputFormat::Wav {
        save_wav_atomic(path, wav_bytes, allow_overwrite)?;
        return Ok(wav_bytes.len());
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| VoiceError::Io {
        context: format!("Не удалось создать папку {}", parent.display()),
        message: e.to_string(),
    })?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = EXPORT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();

    let tmp_in = std::env::temp_dir().join(format!("nexoravoice-exp-in-{pid}-{stamp}-{seq}.wav"));
    let tmp_out = parent.join(format!(
        ".nexoravoice-exp-{pid}-{stamp}-{seq}.{}",
        format.extension()
    ));

    fs::write(&tmp_in, wav_bytes).map_err(|e| VoiceError::Io {
        context: "Не удалось создать временный WAV для кодирования".to_string(),
        message: e.to_string(),
    })?;

    let mut cmd = Command::new(ffmpeg);
    cmd.arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(&tmp_in)
        .arg("-vn");

    match format {
        OutputFormat::Flac => {
            cmd.arg("-c:a")
                .arg("flac")
                .arg("-compression_level")
                .arg("5");
        }
        OutputFormat::Ogg => {
            cmd.arg("-c:a").arg("libvorbis").arg("-q:a").arg("5");
        }
        OutputFormat::Mp3 => {
            cmd.arg("-c:a").arg("libmp3lame").arg("-q:a").arg("2");
        }
        OutputFormat::Wav => unreachable!(),
    }

    let output = cmd
        .arg(&tmp_out)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    let _ = fs::remove_file(&tmp_in);

    let output = output.map_err(|e| {
        let _ = fs::remove_file(&tmp_out);
        VoiceError::ProcessFailed {
            program: "ffmpeg".to_string(),
            message: e.to_string(),
        }
    })?;

    if !output.status.success() {
        let _ = fs::remove_file(&tmp_out);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(VoiceError::ProcessFailed {
            program: "ffmpeg".to_string(),
            message: stderr.to_string(),
        });
    }

    let file_size = fs::metadata(&tmp_out)
        .map(|m| m.len() as usize)
        .unwrap_or(0);
    if file_size == 0 {
        let _ = fs::remove_file(&tmp_out);
        return Err(VoiceError::ProcessFailed {
            program: "ffmpeg".to_string(),
            message: format!("получен пустой выходной {} файл", format.extension()),
        });
    }

    if let Err(e) = fs::rename(&tmp_out, path) {
        let _ = fs::remove_file(&tmp_out);
        return Err(VoiceError::Io {
            context: format!("Не удалось сохранить файл {}", path.display()),
            message: e.to_string(),
        });
    }

    Ok(file_size)
}
