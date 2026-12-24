use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum VoiceError {
    EmptyText,
    EngineNotInstalled {
        engine: &'static str,
        hint: &'static str,
    },
    VoiceNotFound(String),
    ProcessFailed {
        program: String,
        message: String,
    },
    Cancelled,
    InvalidWav(String),
    FileAlreadyExists(PathBuf),
    Io {
        context: String,
        message: String,
    },
    Config(String),
    NoAudioPlayer,
    /// The audio player started but failed to output sound (no audio server, busy device, ...).
    AudioOutputFailed {
        player: String,
        exit_code: Option<i32>,
        stderr: String,
    },
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyText => write!(f, "Введите текст для озвучивания."),
            Self::EngineNotInstalled { engine, hint } => {
                write!(f, "Движок синтеза речи «{engine}» не найден. {hint}")
            }
            Self::VoiceNotFound(id) => {
                write!(f, "Выбранный голос не найден или недоступен: {id}.")
            }
            Self::ProcessFailed { program, message } => {
                if message.trim().is_empty() {
                    write!(f, "Ошибка запуска «{program}».")
                } else {
                    write!(f, "Ошибка «{program}»: {}", message.trim())
                }
            }
            Self::Cancelled => write!(f, "Операция остановлена пользователем."),
            Self::InvalidWav(msg) => write!(f, "Некорректный аудиофайл WAV: {msg}"),
            Self::FileAlreadyExists(path) => {
                write!(
                    f,
                    "Файл уже существует: {}. Подтвердите перезапись.",
                    path.display()
                )
            }
            Self::Io { context, message } => write!(f, "{context}: {message}"),
            Self::Config(msg) => write!(f, "Ошибка настроек: {msg}"),
            Self::AudioOutputFailed {
                player,
                exit_code,
                stderr,
            } => {
                let code = exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "нет".to_string());
                write!(
                    f,
                    "Не удалось воспроизвести звук через {player} (код выхода: {code}). {}",
                    crate::player::audio_output_hint(stderr)
                )?;
                if let Some(last) = stderr.lines().rev().find(|l| !l.trim().is_empty()) {
                    write!(f, "\nПоследняя строка ошибки: {}", last.trim())?;
                }
                Ok(())
            }
            Self::NoAudioPlayer => write!(
                f,
                "Локальный аудиоплеер не найден (проверялись pw-play, paplay, aplay, ffplay). Вы всё равно можете сохранить аудио в WAV."
            ),
        }
    }
}

impl std::error::Error for VoiceError {}

pub type VoiceResult<T> = Result<T, VoiceError>;
