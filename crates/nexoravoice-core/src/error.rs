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

/// User-facing error category. Each category has a short title and one next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCategory {
    EmptyText,
    EngineMissing,
    VoiceUnavailable,
    EngineFailed,
    AudioOutput,
    Conversion,
    ModelDownload,
    FileWrite,
    FileExists,
    Cancelled,
    Settings,
}

impl ErrorCategory {
    pub fn title_ru(self) -> &'static str {
        match self {
            Self::EmptyText => "Пустой текст",
            Self::EngineMissing => "Движок не установлен",
            Self::VoiceUnavailable => "Голос или файл модели недоступны",
            Self::EngineFailed => "Движок не смог синтезировать речь",
            Self::AudioOutput => "Ошибка аудиовыхода",
            Self::Conversion => "Нужен ffmpeg для этого формата",
            Self::ModelDownload => "Ошибка загрузки модели",
            Self::FileWrite => "Не удалось записать файл",
            Self::FileExists => "Файл уже существует",
            Self::Cancelled => "Отменено пользователем",
            Self::Settings => "Ошибка настроек",
        }
    }

    pub fn next_step_ru(self) -> &'static str {
        match self {
            Self::EmptyText => "Введите текст для озвучивания.",
            Self::EngineMissing => {
                "Установите движок по подсказке выше или выберите другой движок."
            }
            Self::VoiceUnavailable => {
                "Проверьте, что файлы голоса (.onnx и .onnx.json) на месте, или выберите другой голос."
            }
            Self::EngineFailed => "Попробуйте ещё раз или выберите другой голос.",
            Self::AudioOutput => {
                "Проверьте звуковой сервер и выберите другой плеер в настройках. WAV можно сохранить и без воспроизведения."
            }
            Self::Conversion => "Выберите формат WAV или установите ffmpeg.",
            Self::ModelDownload => {
                "Проверьте сеть и повторите. Модели загружаются только после вашего нажатия."
            }
            Self::FileWrite => "Проверьте права на папку и свободное место на диске.",
            Self::FileExists => "Подтвердите перезапись или выберите другое имя файла.",
            Self::Cancelled => "Повторите действие, если это нужно.",
            Self::Settings => "Проверьте файл настроек или сбросьте параметры.",
        }
    }

    /// Whether the error is written to the local journal. Cancelling and empty input are
    /// normal user actions, and "file exists" is a prompt, so they are not logged.
    pub fn is_journaled(self) -> bool {
        !matches!(self, Self::EmptyText | Self::Cancelled | Self::FileExists)
    }
}

impl VoiceError {
    pub fn category(&self) -> ErrorCategory {
        match self {
            Self::EmptyText => ErrorCategory::EmptyText,
            Self::EngineNotInstalled { engine, .. } => {
                if engine.contains("ffmpeg") {
                    ErrorCategory::Conversion
                } else if engine.contains("curl") {
                    ErrorCategory::ModelDownload
                } else {
                    ErrorCategory::EngineMissing
                }
            }
            Self::VoiceNotFound(_) => ErrorCategory::VoiceUnavailable,
            Self::ProcessFailed { program, .. } => match program.as_str() {
                "ffmpeg" => ErrorCategory::Conversion,
                "curl" => ErrorCategory::ModelDownload,
                "pw-play" | "paplay" | "aplay" | "ffplay" => ErrorCategory::AudioOutput,
                _ => ErrorCategory::EngineFailed,
            },
            Self::Cancelled => ErrorCategory::Cancelled,
            Self::InvalidWav(_) => ErrorCategory::EngineFailed,
            Self::FileAlreadyExists(_) => ErrorCategory::FileExists,
            Self::Io { .. } => ErrorCategory::FileWrite,
            Self::Config(msg) => {
                if msg.contains("модел") || msg.contains("HTTPS") || msg.contains("каталог")
                {
                    ErrorCategory::ModelDownload
                } else {
                    ErrorCategory::Settings
                }
            }
            Self::NoAudioPlayer | Self::AudioOutputFailed { .. } => ErrorCategory::AudioOutput,
        }
    }
}
