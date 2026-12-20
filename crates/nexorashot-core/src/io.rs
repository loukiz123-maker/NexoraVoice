use crate::assets::{AssetStore, MemoryPolicy, RenderCache};
use crate::error::{CoreError, CoreResult};
use crate::fonts::FontRegistry;
use crate::model::{CanvasBackground, Project, Rgba8};
use crate::render::{compose_project, flatten_onto_solid};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::fs::{self, File};
use std::io::{BufWriter, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Png,
    Jpeg,
    WebpLossless,
}

impl ExportFormat {
    pub const ALL: &'static [ExportFormat] = &[Self::Png, Self::Jpeg, Self::WebpLossless];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Png => "PNG (с прозрачностью)",
            Self::Jpeg => "JPEG (выбор качества)",
            Self::WebpLossless => "WebP (без потерь, с прозрачностью)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::WebpLossless => "WebP",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebpLossless => "webp",
        }
    }

    pub fn supports_transparency(self) -> bool {
        matches!(self, Self::Png | Self::WebpLossless)
    }

    pub fn supports_quality_slider(self) -> bool {
        matches!(self, Self::Jpeg)
    }
}

#[derive(Debug, Clone)]
pub struct ExportSummary {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub bytes_written: u64,
    pub format: ExportFormat,
}

#[derive(Debug, Clone)]
pub struct ImageInspectInfo {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
    pub estimated_ram_bytes: u64,
    pub warn_large: bool,
}

/// Проверяет, поддерживается ли формат изображения для открытия (PNG, JPEG, WebP).
pub fn is_supported_image_format(fmt: ImageFormat) -> bool {
    matches!(fmt, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
}

/// Быстро проверяет формат и размеры файла без полного декодирования пикселей.
pub fn inspect_image_file(path: &Path, policy: &MemoryPolicy) -> CoreResult<ImageInspectInfo> {
    if !path.exists() {
        return Err(CoreError::Io {
            action: "открыть файл".to_string(),
            path: Some(path.to_path_buf()),
            detail: "файл не найден".to_string(),
        });
    }

    let reader = ImageReader::open(path)
        .map_err(|e| CoreError::io("открыть файл", Some(path.to_path_buf()), e))?
        .with_guessed_format()
        .map_err(|e| CoreError::io("прочитать заголовок файла", Some(path.to_path_buf()), e))?;

    let format = reader
        .format()
        .ok_or_else(|| CoreError::UnsupportedFormat {
            path: path.to_path_buf(),
            found: extension_hint(path),
        })?;

    if !is_supported_image_format(format) {
        return Err(CoreError::UnsupportedFormat {
            path: path.to_path_buf(),
            found: Some(format!("{format:?}")),
        });
    }

    let (width, height) = reader
        .into_dimensions()
        .map_err(|e| CoreError::CorruptImage {
            path: path.to_path_buf(),
            detail: e.to_string(),
        })?;

    policy.validate_dimensions(width, height)?;
    let estimated_ram_bytes = MemoryPolicy::estimate_rgba_bytes(width, height);
    let warn_large = policy.should_warn_dimensions(width, height);

    Ok(ImageInspectInfo {
        path: path.to_path_buf(),
        width,
        height,
        format,
        estimated_ram_bytes,
        warn_large,
    })
}

/// Открывает изображение PNG, JPEG или WebP с учётом лимитов памяти.
pub fn open_image_file(path: &Path, policy: &MemoryPolicy) -> CoreResult<(RgbaImage, ImageFormat)> {
    let info = inspect_image_file(path, policy)?;

    let mut reader = ImageReader::open(path)
        .map_err(|e| CoreError::io("открыть изображение", Some(path.to_path_buf()), e))?
        .with_guessed_format()
        .map_err(|e| CoreError::io("определить формат файла", Some(path.to_path_buf()), e))?;

    let mut limits = Limits::default();
    limits.max_image_width = Some(policy.max_dimension);
    limits.max_image_height = Some(policy.max_dimension);
    limits.max_alloc = Some(policy.max_image_bytes.saturating_mul(2));
    reader.limits(limits);

    let dyn_img = reader.decode().map_err(|e| CoreError::CorruptImage {
        path: path.to_path_buf(),
        detail: e.to_string(),
    })?;

    Ok((dyn_img.to_rgba8(), info.format))
}

/// Декодирует изображение из байтового буфера (например, при перетаскивании через Wayland).
pub fn open_image_bytes(
    virtual_path: &Path,
    bytes: &[u8],
    policy: &MemoryPolicy,
) -> CoreResult<(RgbaImage, ImageFormat)> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| CoreError::CorruptImage {
            path: virtual_path.to_path_buf(),
            detail: e.to_string(),
        })?;

    let format = reader
        .format()
        .ok_or_else(|| CoreError::UnsupportedFormat {
            path: virtual_path.to_path_buf(),
            found: extension_hint(virtual_path),
        })?;

    if !is_supported_image_format(format) {
        return Err(CoreError::UnsupportedFormat {
            path: virtual_path.to_path_buf(),
            found: Some(format!("{format:?}")),
        });
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(policy.max_dimension);
    limits.max_image_height = Some(policy.max_dimension);
    limits.max_alloc = Some(policy.max_image_bytes.saturating_mul(2));

    let mut limited_reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| CoreError::CorruptImage {
            path: virtual_path.to_path_buf(),
            detail: e.to_string(),
        })?;
    limited_reader.limits(limits);

    let (w, h) = limited_reader
        .into_dimensions()
        .map_err(|e| CoreError::CorruptImage {
            path: virtual_path.to_path_buf(),
            detail: e.to_string(),
        })?;
    policy.validate_dimensions(w, h)?;

    let mut dec_reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| CoreError::CorruptImage {
            path: virtual_path.to_path_buf(),
            detail: e.to_string(),
        })?;
    let mut dec_limits = Limits::default();
    dec_limits.max_image_width = Some(policy.max_dimension);
    dec_limits.max_image_height = Some(policy.max_dimension);
    dec_limits.max_alloc = Some(policy.max_image_bytes.saturating_mul(2));
    dec_reader.limits(dec_limits);

    let img = dec_reader.decode().map_err(|e| CoreError::CorruptImage {
        path: virtual_path.to_path_buf(),
        detail: e.to_string(),
    })?;

    Ok((img.to_rgba8(), format))
}

/// Экспортирует проект через тот же композитор, что и холст, с атомарной записью и защитой от перезаписи.
#[allow(clippy::too_many_arguments)]
pub fn export_project_image(
    project: &Project,
    assets: &AssetStore,
    fonts: &mut FontRegistry,
    cache: &mut RenderCache,
    target_path: &Path,
    format: ExportFormat,
    jpeg_quality: u8,
    allow_overwrite: bool,
) -> CoreResult<ExportSummary> {
    if target_path.exists() && !allow_overwrite {
        return Err(CoreError::FileExists {
            path: target_path.to_path_buf(),
        });
    }

    let rendered = compose_project(project, assets, fonts, cache, 1.0)?;
    let bg_for_jpeg = match project.background {
        CanvasBackground::Solid(c) => Rgba8::rgb(c.r, c.g, c.b),
        CanvasBackground::Transparent => Rgba8::WHITE,
    };

    write_image_atomic(
        &rendered,
        target_path,
        format,
        jpeg_quality,
        bg_for_jpeg,
        allow_overwrite,
    )
}

/// Записывает уже отрендеренное RGBA8 изображение в файл атомарно (временный файл + fsync + rename).
pub fn write_image_atomic(
    img: &RgbaImage,
    target_path: &Path,
    format: ExportFormat,
    jpeg_quality: u8,
    jpeg_bg: Rgba8,
    allow_overwrite: bool,
) -> CoreResult<ExportSummary> {
    if target_path.exists() && !allow_overwrite {
        return Err(CoreError::FileExists {
            path: target_path.to_path_buf(),
        });
    }

    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|e| CoreError::io("создать папку для экспорта", Some(parent.to_path_buf()), e))?;

    let tmp_name = format!(
        ".nexorashot-tmp-export-{}-{}.{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
        format.extension()
    );
    let tmp_path = parent.join(tmp_name);

    let encode_result = (|| -> CoreResult<()> {
        let file = File::create(&tmp_path).map_err(|e| CoreError::ExportFailed {
            path: target_path.to_path_buf(),
            detail: format!("не удалось создать временный файл: {e}"),
        })?;
        let mut writer = BufWriter::new(file);

        match format {
            ExportFormat::Png => {
                let enc = PngEncoder::new(&mut writer);
                enc.write_image(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| CoreError::ExportFailed {
                    path: target_path.to_path_buf(),
                    detail: format!("ошибка кодирования PNG: {e}"),
                })?;
            }
            ExportFormat::Jpeg => {
                let rgb = flatten_onto_solid(img, jpeg_bg);
                let quality = jpeg_quality.clamp(1, 100);
                let mut enc = JpegEncoder::new_with_quality(&mut writer, quality);
                enc.encode(&rgb, img.width(), img.height(), ExtendedColorType::Rgb8)
                    .map_err(|e| CoreError::ExportFailed {
                        path: target_path.to_path_buf(),
                        detail: format!("ошибка кодирования JPEG: {e}"),
                    })?;
            }
            ExportFormat::WebpLossless => {
                let enc = WebPEncoder::new_lossless(&mut writer);
                enc.encode(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| CoreError::ExportFailed {
                    path: target_path.to_path_buf(),
                    detail: format!("ошибка кодирования WebP: {e}"),
                })?;
            }
        }

        writer.flush().map_err(|e| CoreError::ExportFailed {
            path: target_path.to_path_buf(),
            detail: format!("ошибка записи данных на диск: {e}"),
        })?;
        let inner = writer.into_inner().map_err(|e| CoreError::ExportFailed {
            path: target_path.to_path_buf(),
            detail: format!("ошибка сброса буфера: {}", e.error()),
        })?;
        inner.sync_all().map_err(|e| CoreError::ExportFailed {
            path: target_path.to_path_buf(),
            detail: format!("ошибка синхронизации файла с диском: {e}"),
        })?;
        Ok(())
    })();

    if let Err(err) = encode_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    let bytes_written = fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
    if bytes_written == 0 {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::ExportFailed {
            path: target_path.to_path_buf(),
            detail: "итоговый файл оказался пустым".to_string(),
        });
    }

    if let Err(e) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::ExportFailed {
            path: target_path.to_path_buf(),
            detail: format!("не удалось сохранить итоговый файл: {e}"),
        });
    }

    Ok(ExportSummary {
        path: target_path.to_path_buf(),
        width: img.width(),
        height: img.height(),
        bytes_written,
        format,
    })
}

/// Убирает префикс `file://` и декодирует `%XX` (например, из KDE Dolphin «Открыть с помощью»).
pub fn decode_path_arg(arg: &str) -> PathBuf {
    if let Some(rest) = arg.strip_prefix("file://") {
        let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode(path_part);
        return PathBuf::from(decoded);
    }
    PathBuf::from(arg)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn extension_hint(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase())
}
