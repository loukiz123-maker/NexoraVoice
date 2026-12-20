use crate::assets::{AssetStore, MemoryPolicy};
use crate::config::recovery_dir;
use crate::error::{CoreError, CoreResult};
use crate::fonts::FontRegistry;
use crate::model::{
    now_unix_secs, Project, MAX_CANVAS_DIM, MIN_CANVAS_DIM, PROJECT_SCHEMA_VERSION,
};
use crate::render::render_thumbnail;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const PROJECT_EXTENSION: &str = "nxshot";
const MANIFEST_ENTRY: &str = "manifest.json";
const PREVIEW_ENTRY: &str = "preview.png";
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ASSET_COUNT: usize = 512;

static SAVE_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: Project,
    pub assets: AssetStore,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SaveProjectResult {
    pub path: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub bytes_written: u64,
}

#[derive(Debug, Clone)]
pub struct RecoveryEntry {
    pub path: PathBuf,
    pub project_name: String,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub updated_at_unix: u64,
}

/// Безопасно сохраняет проект в формате `.nxshot` (ZIP с `manifest.json`, `assets/*.png`, `preview.png`).
/// Использует временный файл, `sync_all`, проверку записанного архива, резервную копию `.bak`
/// и атомарное переименование.
pub fn save_project(
    project: &Project,
    assets: &AssetStore,
    target_path: &Path,
    allow_overwrite: bool,
) -> CoreResult<SaveProjectResult> {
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
        .map_err(|e| CoreError::io("создать папку проекта", Some(parent.to_path_buf()), e))?;

    let tmp_path = parent.join(format!(
        ".nexorashot-tmp-save-{}-{}.{}",
        std::process::id(),
        SAVE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed),
        PROJECT_EXTENSION
    ));

    let write_res = write_project_archive(project, assets, &tmp_path);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::SaveFailedWithBackup {
            path: target_path.to_path_buf(),
            backup_path: None,
            detail: err.to_string(),
        });
    }

    // Повторно открываем и проверяем целостность временного архива перед заменой рабочего файла.
    if let Err(err) = verify_project_archive(&tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::SaveFailedWithBackup {
            path: target_path.to_path_buf(),
            backup_path: None,
            detail: format!("проверка записанного файла не пройдена: {err}"),
        });
    }

    let mut backup_path: Option<PathBuf> = None;
    if target_path.exists() {
        let bak = make_backup_path(target_path);
        if let Err(e) = fs::copy(target_path, &bak) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::SaveFailedWithBackup {
                path: target_path.to_path_buf(),
                backup_path: None,
                detail: format!("не удалось создать резервную копию «{}»: {e}", bak.display()),
            });
        }
        backup_path = Some(bak);
    }

    if let Err(e) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::SaveFailedWithBackup {
            path: target_path.to_path_buf(),
            backup_path,
            detail: format!("не удалось заменить файл проекта: {e}"),
        });
    }

    let bytes_written = fs::metadata(target_path).map(|m| m.len()).unwrap_or(0);
    Ok(SaveProjectResult {
        path: target_path.to_path_buf(),
        backup_path,
        bytes_written,
    })
}

/// Загружает проект `.nxshot` с проверкой версии, безопасности путей и лимитов памяти.
pub fn load_project(path: &Path, policy: &MemoryPolicy) -> CoreResult<LoadedProject> {
    if !path.exists() {
        return Err(CoreError::Io {
            action: "открыть проект".to_string(),
            path: Some(path.to_path_buf()),
            detail: "файл не найден".to_string(),
        });
    }

    let file = File::open(path)
        .map_err(|e| CoreError::io("открыть файл проекта", Some(path.to_path_buf()), e))?;
    let mut archive = ZipArchive::new(BufReader::new(file)).map_err(|e| {
        CoreError::InvalidProject {
            path: path.to_path_buf(),
            detail: format!("архив проекта повреждён или имеет неверный формат ({e})"),
        }
    })?;

    let manifest_bytes = read_zip_entry_limited(&mut archive, MANIFEST_ENTRY, MAX_MANIFEST_BYTES)
        .map_err(|detail| CoreError::InvalidProject {
        path: path.to_path_buf(),
        detail,
    })?;

    let project: Project =
        serde_json::from_slice(&manifest_bytes).map_err(|e| CoreError::InvalidProject {
            path: path.to_path_buf(),
            detail: format!("повреждено описание проекта (manifest.json): {e}"),
        })?;

    if project.schema_version == 0 || project.schema_version > PROJECT_SCHEMA_VERSION {
        return Err(CoreError::UnsupportedProjectVersion {
            path: path.to_path_buf(),
            found: project.schema_version,
            supported: PROJECT_SCHEMA_VERSION,
        });
    }

    if project.canvas_width < MIN_CANVAS_DIM
        || project.canvas_width > MAX_CANVAS_DIM
        || project.canvas_height < MIN_CANVAS_DIM
        || project.canvas_height > MAX_CANVAS_DIM
    {
        return Err(CoreError::InvalidProject {
            path: path.to_path_buf(),
            detail: format!(
                "некорректный размер холста {}×{} пкс",
                project.canvas_width, project.canvas_height
            ),
        });
    }

    let needed_ids = project.referenced_asset_ids();
    if needed_ids.len() > MAX_ASSET_COUNT {
        return Err(CoreError::InvalidProject {
            path: path.to_path_buf(),
            detail: format!("слишком много встроенных изображений ({})", needed_ids.len()),
        });
    }

    let mut assets = AssetStore::new();
    for asset_id in needed_ids {
        if !is_safe_asset_id(&asset_id) {
            return Err(CoreError::InvalidProject {
                path: path.to_path_buf(),
                detail: format!("некорректный идентификатор ресурса: {asset_id}"),
            });
        }
        let entry_name = format!("assets/{asset_id}.png");
        let png_bytes = read_zip_entry_limited(&mut archive, &entry_name, MAX_ASSET_BYTES)
            .map_err(|_| CoreError::MissingAsset {
                asset_id: asset_id.clone(),
            })?;
        let rgba = decode_png_limited(&png_bytes, path, policy)?;
        assets.insert_with_id(asset_id, rgba);
    }

    Ok(LoadedProject {
        project,
        assets,
        path: path.to_path_buf(),
    })
}

/// Быстро извлекает встроенную миниатюру `preview.png` из файла `.nxshot` для стартового экрана.
pub fn read_project_preview(path: &Path) -> Option<RgbaImage> {
    let file = File::open(path).ok()?;
    let mut archive = ZipArchive::new(BufReader::new(file)).ok()?;
    let bytes = read_zip_entry_limited(&mut archive, PREVIEW_ENTRY, 8 * 1024 * 1024).ok()?;
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok().map(|d| d.to_rgba8())
}

/// Сохраняет авторезервную копию проекта в каталог восстановления XDG (`~/.local/share/nexorashot/recovery`).
pub fn save_recovery_snapshot(project: &Project, assets: &AssetStore) -> CoreResult<PathBuf> {
    let dir = recovery_dir()?;
    fs::create_dir_all(&dir)
        .map_err(|e| CoreError::io("создать папку восстановления", Some(dir.clone()), e))?;
    let path = dir.join(format!("recovery-{}.{}", project.id, PROJECT_EXTENSION));
    let mut snapshot = project.clone();
    snapshot.updated_at_unix = now_unix_secs();
    save_project(&snapshot, assets, &path, true).map(|r| r.path)
}

/// Возвращает список доступных снимков восстановления, отсортированных от новых к старым.
pub fn list_recovery_snapshots() -> Vec<RecoveryEntry> {
    let dir = match recovery_dir() {
        Ok(d) if d.exists() => d,
        _ => return Vec::new(),
    };
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(PROJECT_EXTENSION) {
            continue;
        }
        if let Ok(file) = File::open(&path) {
            if let Ok(mut archive) = ZipArchive::new(BufReader::new(file)) {
                if let Ok(bytes) =
                    read_zip_entry_limited(&mut archive, MANIFEST_ENTRY, MAX_MANIFEST_BYTES)
                {
                    if let Ok(proj) = serde_json::from_slice::<Project>(&bytes) {
                        found.push(RecoveryEntry {
                            path,
                            project_name: proj.name,
                            canvas_width: proj.canvas_width,
                            canvas_height: proj.canvas_height,
                            updated_at_unix: proj.updated_at_unix,
                        });
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.updated_at_unix.cmp(&a.updated_at_unix));
    found
}

pub fn remove_recovery_snapshot(project_id: &str) {
    if !is_safe_asset_id(project_id) {
        return;
    }
    if let Ok(dir) = recovery_dir() {
        let path = dir.join(format!("recovery-{project_id}.{PROJECT_EXTENSION}"));
        let bak = make_backup_path(&path);
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(bak);
    }
}

pub fn make_backup_path(target_path: &Path) -> PathBuf {
    let mut s = target_path.as_os_str().to_os_string();
    s.push(".bak");
    PathBuf::from(s)
}

fn write_project_archive(project: &Project, assets: &AssetStore, tmp_path: &Path) -> CoreResult<()> {
    let needed_ids = project.referenced_asset_ids();
    for asset_id in &needed_ids {
        if !assets.contains(asset_id) {
            return Err(CoreError::MissingAsset {
                asset_id: asset_id.clone(),
            });
        }
    }

    let mut manifest_project = project.clone();
    manifest_project.schema_version = PROJECT_SCHEMA_VERSION;
    let manifest_json =
        serde_json::to_vec_pretty(&manifest_project).map_err(|e| CoreError::InvalidProject {
            path: tmp_path.to_path_buf(),
            detail: format!("не удалось сериализовать проект: {e}"),
        })?;

    let file = File::create(tmp_path)
        .map_err(|e| CoreError::io("создать временный файл проекта", Some(tmp_path.to_path_buf()), e))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));

    let json_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(MANIFEST_ENTRY, json_opts)
        .map_err(|e| CoreError::ExportFailed {
            path: tmp_path.to_path_buf(),
            detail: e.to_string(),
        })?;
    zip.write_all(&manifest_json)
        .map_err(|e| CoreError::io("записать manifest.json", Some(tmp_path.to_path_buf()), e))?;

    let png_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for asset_id in &needed_ids {
        let img = assets
            .get(asset_id)
            .ok_or_else(|| CoreError::MissingAsset {
                asset_id: asset_id.clone(),
            })?;
        let png_bytes = encode_rgba_png(&img).map_err(|e| CoreError::ExportFailed {
            path: tmp_path.to_path_buf(),
            detail: format!("ошибка упаковки изображения ({asset_id}): {e}"),
        })?;
        zip.start_file(format!("assets/{asset_id}.png"), png_opts)
            .map_err(|e| CoreError::ExportFailed {
                path: tmp_path.to_path_buf(),
                detail: e.to_string(),
            })?;
        zip.write_all(&png_bytes)
            .map_err(|e| CoreError::io("записать ресурс проекта", Some(tmp_path.to_path_buf()), e))?;
    }

    // Миниатюра предпросмотра для стартового экрана (ошибки миниатюры не срывают сохранение проекта).
    let mut fonts = FontRegistry::embedded_only();
    if let Ok(thumb) = render_thumbnail(&manifest_project, assets, &mut fonts, 320) {
        if let Ok(thumb_png) = encode_rgba_png(&thumb) {
            if zip.start_file(PREVIEW_ENTRY, png_opts).is_ok() {
                let _ = zip.write_all(&thumb_png);
            }
        }
    }

    let mut writer = zip.finish().map_err(|e| CoreError::ExportFailed {
        path: tmp_path.to_path_buf(),
        detail: format!("не удалось завершить архив проекта: {e}"),
    })?;
    writer
        .flush()
        .map_err(|e| CoreError::io("сбросить буфер проекта", Some(tmp_path.to_path_buf()), e))?;
    let inner = writer
        .into_inner()
        .map_err(|e| CoreError::io("закрыть буфер проекта", Some(tmp_path.to_path_buf()), e.into_error()))?;
    inner
        .sync_all()
        .map_err(|e| CoreError::io("синхронизировать файл проекта", Some(tmp_path.to_path_buf()), e))?;

    Ok(())
}

fn verify_project_archive(path: &Path) -> CoreResult<()> {
    let file = File::open(path)
        .map_err(|e| CoreError::io("проверить временный архив", Some(path.to_path_buf()), e))?;
    let mut archive = ZipArchive::new(BufReader::new(file)).map_err(|e| {
        CoreError::InvalidProject {
            path: path.to_path_buf(),
            detail: e.to_string(),
        }
    })?;

    let manifest_bytes = read_zip_entry_limited(&mut archive, MANIFEST_ENTRY, MAX_MANIFEST_BYTES)
        .map_err(|detail| CoreError::InvalidProject {
        path: path.to_path_buf(),
        detail,
    })?;
    let project: Project =
        serde_json::from_slice(&manifest_bytes).map_err(|e| CoreError::InvalidProject {
            path: path.to_path_buf(),
            detail: e.to_string(),
        })?;
    for asset_id in project.referenced_asset_ids() {
        let entry_name = format!("assets/{asset_id}.png");
        let entry = archive
            .by_name(&entry_name)
            .map_err(|_| CoreError::MissingAsset { asset_id })?;
        if entry.size() == 0 {
            return Err(CoreError::InvalidProject {
                path: path.to_path_buf(),
                detail: format!("пустой файл ресурса {entry_name}"),
            });
        }
    }
    Ok(())
}

fn read_zip_entry_limited<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    let entry = archive
        .by_name(name)
        .map_err(|_| format!("в архиве отсутствует файл «{name}»"))?;
    if entry.size() > max_bytes {
        return Err(format!("файл «{name}» превышает допустимый размер"));
    }
    let mut limited = entry.take(max_bytes + 1);
    let mut buf = Vec::new();
    limited
        .read_to_end(&mut buf)
        .map_err(|e| format!("не удалось прочитать «{name}»: {e}"))?;
    if (buf.len() as u64) > max_bytes {
        return Err(format!("файл «{name}» превышает допустимый размер"));
    }
    Ok(buf)
}

fn decode_png_limited(bytes: &[u8], project_path: &Path, policy: &MemoryPolicy) -> CoreResult<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(policy.max_dimension);
    limits.max_image_height = Some(policy.max_dimension);
    limits.max_alloc = Some(policy.max_image_bytes.saturating_mul(2));
    reader.limits(limits);

    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| CoreError::InvalidProject {
            path: project_path.to_path_buf(),
            detail: format!("повреждено встроенное изображение: {e}"),
        })?;
    policy.validate_dimensions(w, h)?;

    let mut dec_reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut dec_limits = Limits::default();
    dec_limits.max_image_width = Some(policy.max_dimension);
    dec_limits.max_image_height = Some(policy.max_dimension);
    dec_limits.max_alloc = Some(policy.max_image_bytes.saturating_mul(2));
    dec_reader.limits(dec_limits);

    dec_reader
        .decode()
        .map(|d| d.to_rgba8())
        .map_err(|e| CoreError::InvalidProject {
            path: project_path.to_path_buf(),
            detail: format!("не удалось декодировать встроенное изображение: {e}"),
        })
}

fn encode_rgba_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let enc = PngEncoder::new(&mut buf);
    enc.write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        ExtendedColorType::Rgba8,
    )
    .map_err(|e| e.to_string())?;
    Ok(buf)
}

fn is_safe_asset_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.contains("..")
        && !id.contains('/')
        && !id.contains('\\')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
