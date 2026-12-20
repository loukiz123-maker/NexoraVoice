use eframe::egui;
use image::RgbaImage;
use nexorashot_core::{
    export_project_image, inspect_image_file, load_project, open_image_bytes, open_image_file,
    read_project_preview, save_project, save_recovery_snapshot, AssetStore, CoreError,
    ExportFormat, ExportSummary, FontRegistry, ImageInspectInfo, LoadedProject, MemoryPolicy,
    Project, RenderCache, SaveProjectResult,
};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenIntent {
    NewDocument,
    AddAsLayer,
}

pub enum WorkerEvent {
    InspectedImage {
        info: ImageInspectInfo,
        intent: OpenIntent,
    },
    ImageOpened {
        path: Option<PathBuf>,
        display_name: String,
        image: RgbaImage,
        intent: OpenIntent,
    },
    ProjectOpened(LoadedProject),
    ProjectSaved {
        result: SaveProjectResult,
        project_id: String,
        project_name: String,
        width: u32,
        height: u32,
        saved_revision: u64,
    },
    RecoverySaved {
        path: PathBuf,
    },
    ImageExported(ExportSummary),
    ThumbnailReady {
        path: PathBuf,
        image: RgbaImage,
    },
    OverwriteRequired {
        operation: OverwriteOp,
    },
    Error {
        task: String,
        error: CoreError,
    },
    PreviewRendered {
        seq: u64,
        image: RgbaImage,
        scale: f32,
    },
}

#[derive(Debug, Clone)]
pub enum OverwriteOp {
    SaveProject {
        target_path: PathBuf,
        revision: u64,
    },
    ExportImage {
        target_path: PathBuf,
        format: ExportFormat,
        jpeg_quality: u8,
    },
}

pub struct WorkerPool {
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    ctx: egui::Context,
    pub active_tasks: usize,
    pub status_label: Option<String>,
}

impl WorkerPool {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            ctx,
            active_tasks: 0,
            status_label: None,
        }
    }

    pub fn poll(&mut self) -> Vec<WorkerEvent> {
        let mut events = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                WorkerEvent::PreviewRendered { .. }
                | WorkerEvent::ThumbnailReady { .. }
                | WorkerEvent::RecoverySaved { .. } => {}
                _ => {
                    self.active_tasks = self.active_tasks.saturating_sub(1);
                    if self.active_tasks == 0 {
                        self.status_label = None;
                    }
                }
            }
            events.push(ev);
        }
        events
    }

    pub fn inspect_and_open_image(
        &mut self,
        path: PathBuf,
        policy: MemoryPolicy,
        intent: OpenIntent,
        skip_large_warning: bool,
    ) {
        self.active_tasks += 1;
        self.status_label = Some("Открытие изображения…".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let result = inspect_image_file(&path, &policy);
            match result {
                Ok(info) if info.warn_large && !skip_large_warning => {
                    let _ = tx.send(WorkerEvent::InspectedImage { info, intent });
                }
                Ok(_) => match open_image_file(&path, &policy) {
                    Ok((image, _fmt)) => {
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "Изображение".to_string());
                        let _ = tx.send(WorkerEvent::ImageOpened {
                            path: Some(path),
                            display_name: name,
                            image,
                            intent,
                        });
                    }
                    Err(error) => {
                        let _ = tx.send(WorkerEvent::Error {
                            task: "Открытие изображения".to_string(),
                            error,
                        });
                    }
                },
                Err(error) => {
                    let _ = tx.send(WorkerEvent::Error {
                        task: "Проверка изображения".to_string(),
                        error,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn open_image_from_bytes(
        &mut self,
        virtual_path: PathBuf,
        bytes: Vec<u8>,
        policy: MemoryPolicy,
        intent: OpenIntent,
    ) {
        self.active_tasks += 1;
        self.status_label = Some("Открытие перетащенного файла…".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match open_image_bytes(&virtual_path, &bytes, &policy) {
                Ok((image, _fmt)) => {
                    let name = virtual_path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Изображение".to_string());
                    let _ = tx.send(WorkerEvent::ImageOpened {
                        path: if virtual_path.exists() {
                            Some(virtual_path)
                        } else {
                            None
                        },
                        display_name: name,
                        image,
                        intent,
                    });
                }
                Err(error) => {
                    let _ = tx.send(WorkerEvent::Error {
                        task: "Открытие файла".to_string(),
                        error,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn open_project(&mut self, path: PathBuf, policy: MemoryPolicy) {
        self.active_tasks += 1;
        self.status_label = Some("Открытие проекта…".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match load_project(&path, &policy) {
                Ok(loaded) => {
                    let _ = tx.send(WorkerEvent::ProjectOpened(loaded));
                }
                Err(error) => {
                    let _ = tx.send(WorkerEvent::Error {
                        task: "Открытие проекта".to_string(),
                        error,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn save_project_async(
        &mut self,
        project: Project,
        assets: AssetStore,
        target_path: PathBuf,
        allow_overwrite: bool,
        saved_revision: u64,
    ) {
        self.active_tasks += 1;
        self.status_label = Some("Сохранение проекта…".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match save_project(&project, &assets, &target_path, allow_overwrite) {
                Ok(result) => {
                    let _ = tx.send(WorkerEvent::ProjectSaved {
                        result,
                        project_id: project.id,
                        project_name: project.name,
                        width: project.canvas_width,
                        height: project.canvas_height,
                        saved_revision,
                    });
                }
                Err(CoreError::FileExists { .. }) => {
                    let _ = tx.send(WorkerEvent::OverwriteRequired {
                        operation: OverwriteOp::SaveProject {
                            target_path,
                            revision: saved_revision,
                        },
                    });
                }
                Err(error) => {
                    let _ = tx.send(WorkerEvent::Error {
                        task: "Сохранение проекта".to_string(),
                        error,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn save_recovery_async(&self, project: Project, assets: AssetStore) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            if let Ok(path) = save_recovery_snapshot(&project, &assets) {
                let _ = tx.send(WorkerEvent::RecoverySaved { path });
                ctx.request_repaint();
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn export_image_async(
        &mut self,
        project: Project,
        assets: AssetStore,
        fonts: Arc<Mutex<FontRegistry>>,
        target_path: PathBuf,
        format: ExportFormat,
        jpeg_quality: u8,
        allow_overwrite: bool,
    ) {
        self.active_tasks += 1;
        self.status_label = Some(format!("Экспорт в {}…", format.short_name()));
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let mut cache = RenderCache::new(64 * 1024 * 1024);
            let res = {
                let mut font_guard = fonts.lock().unwrap_or_else(|e| e.into_inner());
                export_project_image(
                    &project,
                    &assets,
                    &mut font_guard,
                    &mut cache,
                    &target_path,
                    format,
                    jpeg_quality,
                    allow_overwrite,
                )
            };
            match res {
                Ok(summary) => {
                    let _ = tx.send(WorkerEvent::ImageExported(summary));
                }
                Err(CoreError::FileExists { .. }) => {
                    let _ = tx.send(WorkerEvent::OverwriteRequired {
                        operation: OverwriteOp::ExportImage {
                            target_path,
                            format,
                            jpeg_quality,
                        },
                    });
                }
                Err(error) => {
                    let _ = tx.send(WorkerEvent::Error {
                        task: "Экспорт изображения".to_string(),
                        error,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn load_thumbnail_async(&self, path: PathBuf) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            if let Some(image) = read_project_preview(&path) {
                let _ = tx.send(WorkerEvent::ThumbnailReady { path, image });
                ctx.request_repaint();
            }
        });
    }

    pub fn render_preview_async(
        &self,
        seq: u64,
        project: Project,
        assets: AssetStore,
        fonts: Arc<Mutex<FontRegistry>>,
        cache: Arc<Mutex<RenderCache>>,
        scale: f32,
    ) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let rendered = {
                let mut font_guard = fonts.lock().unwrap_or_else(|e| e.into_inner());
                let mut cache_guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                nexorashot_core::compose_project(
                    &project,
                    &assets,
                    &mut font_guard,
                    &mut cache_guard,
                    scale,
                )
            };
            if let Ok(image) = rendered {
                let _ = tx.send(WorkerEvent::PreviewRendered { seq, image, scale });
                ctx.request_repaint();
            }
        });
    }
}
