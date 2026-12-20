use std::fmt;
use std::path::PathBuf;

/// Ошибки ядра NexoraShot с понятными сообщениями на русском языке.
#[derive(Debug, Clone)]
pub enum CoreError {
    Io {
        action: String,
        path: Option<PathBuf>,
        detail: String,
    },
    UnsupportedFormat {
        path: PathBuf,
        found: Option<String>,
    },
    CorruptImage {
        path: PathBuf,
        detail: String,
    },
    ImageTooLarge {
        width: u32,
        height: u32,
        estimated_mb: u64,
        limit_mb: u64,
    },
    InvalidDimensions {
        width: u32,
        height: u32,
        reason: String,
    },
    FileExists {
        path: PathBuf,
    },
    InvalidProject {
        path: PathBuf,
        detail: String,
    },
    UnsupportedProjectVersion {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
    MissingAsset {
        asset_id: String,
    },
    SaveFailedWithBackup {
        path: PathBuf,
        backup_path: Option<PathBuf>,
        detail: String,
    },
    ExportFailed {
        path: PathBuf,
        detail: String,
    },
    FontError {
        detail: String,
    },
    ConfigError {
        detail: String,
    },
    RenderError {
        detail: String,
    },
}

impl CoreError {
    pub fn io(action: impl Into<String>, path: Option<PathBuf>, err: std::io::Error) -> Self {
        let friendly = match err.kind() {
            std::io::ErrorKind::NotFound => "файл или папка не найдены".to_string(),
            std::io::ErrorKind::PermissionDenied => "недостаточно прав доступа".to_string(),
            std::io::ErrorKind::StorageFull => "на диске закончилось свободное место".to_string(),
            std::io::ErrorKind::ReadOnlyFilesystem => {
                "файловая система доступна только для чтения".to_string()
            }
            std::io::ErrorKind::InvalidInput => "некорректный путь или имя файла".to_string(),
            _ => err.to_string(),
        };
        Self::Io {
            action: action.into(),
            path,
            detail: friendly,
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                action,
                path,
                detail,
            } => {
                if let Some(p) = path {
                    write!(f, "Не удалось {action} «{}»: {detail}", p.display())
                } else {
                    write!(f, "Не удалось {action}: {detail}")
                }
            }
            Self::UnsupportedFormat { path, found } => {
                if let Some(fmt_name) = found {
                    write!(
                        f,
                        "Формат файла «{}» ({fmt_name}) не поддерживается. Используйте PNG, JPEG или WebP.",
                        path.display()
                    )
                } else {
                    write!(
                        f,
                        "Формат файла «{}» не распознан или не поддерживается. Поддерживаются только PNG, JPEG и WebP.",
                        path.display()
                    )
                }
            }
            Self::CorruptImage { path, detail } => write!(
                f,
                "Файл изображения «{}» повреждён или имеет неверную структуру: {detail}",
                path.display()
            ),
            Self::ImageTooLarge {
                width,
                height,
                estimated_mb,
                limit_mb,
            } => write!(
                f,
                "Изображение слишком велико ({width}×{height} пкс, примерно {estimated_mb} МБ в памяти). Допустимый предел для доступных ресурсов: {limit_mb} МБ."
            ),
            Self::InvalidDimensions {
                width,
                height,
                reason,
            } => write!(f, "Некорректные размеры {width}×{height} пкс: {reason}"),
            Self::FileExists { path } => write!(
                f,
                "Файл «{}» уже существует. Требуется подтверждение перезаписи.",
                path.display()
            ),
            Self::InvalidProject { path, detail } => write!(
                f,
                "Не удалось открыть проект «{}»: {detail}",
                path.display()
            ),
            Self::UnsupportedProjectVersion {
                path,
                found,
                supported,
            } => write!(
                f,
                "Проект «{}» сохранён в неподдерживаемой версии формата ({found}). Эта версия NexoraShot поддерживает версии до {supported}.",
                path.display()
            ),
            Self::MissingAsset { asset_id } => {
                write!(f, "В проекте отсутствует ресурс изображения ({asset_id}).")
            }
            Self::SaveFailedWithBackup {
                path,
                backup_path,
                detail,
            } => {
                if let Some(bak) = backup_path {
                    write!(
                        f,
                        "Ошибка сохранения «{}»: {detail}. Резервная копия сохранена в «{}».",
                        path.display(),
                        bak.display()
                    )
                } else {
                    write!(
                        f,
                        "Ошибка сохранения «{}»: {detail}. Исходный файл не был изменён.",
                        path.display()
                    )
                }
            }
            Self::ExportFailed { path, detail } => write!(
                f,
                "Не удалось экспортировать изображение в «{}»: {detail}",
                path.display()
            ),
            Self::FontError { detail } => write!(f, "Ошибка шрифта: {detail}"),
            Self::ConfigError { detail } => write!(f, "Ошибка настроек: {detail}"),
            Self::RenderError { detail } => write!(f, "Ошибка отрисовки: {detail}"),
        }
    }
}

impl std::error::Error for CoreError {}

pub type CoreResult<T> = Result<T, CoreError>;
