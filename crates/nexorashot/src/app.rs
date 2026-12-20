use crate::canvas::draw_canvas_viewport;
use crate::panels::{draw_left_toolbar, draw_right_panel, draw_status_bar, draw_top_bar};
use crate::start_screen::draw_start_screen;
use crate::theme::{
    self, color32_to_rgba8, rgba8_to_color32, ACCENT, ACCENT_TEAL, BG_APP, DANGER, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use crate::ui_types::{
    ActiveCreateDrag, ActiveCropDrag, ActiveLayerDrag, CropTarget, ExportDialog,
    LargeImagePrompt, NewProjectDialog, PendingDirtyAction, ResizeCanvasDialog, Screen,
    ToastMessage, Tool,
};
use crate::worker::{OpenIntent, OverwriteOp, WorkerEvent, WorkerPool};
use eframe::egui::color_picker::{color_edit_button_srgba, Alpha};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontFamily, FontId, Key, Margin, RichText, Stroke,
    TextureHandle, TextureOptions, Vec2, ViewportCommand,
};
use nexorashot_core::{
    format_bytes_ru, list_recovery_snapshots, remove_recovery_snapshot, AppConfig, AssetStore,
    CanvasBackground, CanvasPreset, ExportFormat, FontRegistry, History, ImageLayer, Layer,
    LayerContent, MemoryPolicy, Project, RecoveryEntry, RenderCache, Rgba8, ShapeLayer, TextLayer,
    MAX_CANVAS_DIM, MIN_CANVAS_DIM, PROJECT_EXTENSION,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/icons/nexorashot-128.png");

pub struct NexoraShotApp {
    pub screen: Screen,
    pub tool: Tool,
    pub project: Project,
    pub assets: AssetStore,
    pub history: History,
    pub config: AppConfig,
    pub policy: MemoryPolicy,
    pub fonts: Arc<Mutex<FontRegistry>>,
    pub render_cache: Arc<Mutex<RenderCache>>,
    pub worker: WorkerPool,

    pub current_project_path: Option<PathBuf>,
    pub selected_layer_id: Option<String>,
    pub renaming_layer_id: Option<String>,
    pub rename_buffer: String,
    pub dragging_layer_id: Option<String>,

    // Холст и вид
    pub zoom: f32,
    pub pan_offset: Vec2,
    pub fit_pending: bool,
    pub last_viewport_size: Vec2,
    pub hover_canvas_pos: Option<egui::Pos2>,
    pub canvas_texture: Option<TextureHandle>,
    pub logo_texture: Option<TextureHandle>,
    pub recent_thumbnails: HashMap<PathBuf, TextureHandle>,
    requested_thumbnails: HashSet<PathBuf>,

    // Прямые взаимодействия
    pub layer_drag: Option<ActiveLayerDrag>,
    pub crop_drag: Option<ActiveCropDrag>,
    pub create_drag: Option<ActiveCreateDrag>,
    pub crop_target: CropTarget,
    pub crop_rect: [f32; 4],
    pub crop_rect_initialized: bool,
    pub is_file_hovered: bool,

    // Фоновый рендеринг предпросмотра (не более 1 потока одновременно)
    preview_dirty: bool,
    preview_in_flight: bool,
    preview_seq: u64,

    // Автосохранение для восстановления при сбое
    recovery_dirty: bool,
    last_recovery_save_time: f64,
    pub recovery_entries: Vec<RecoveryEntry>,

    // Модальные окна
    new_project_dialog: Option<NewProjectDialog>,
    resize_dialog: Option<ResizeCanvasDialog>,
    export_dialog: Option<ExportDialog>,
    pub pending_delete_layer_id: Option<String>,
    pending_overwrite: Option<OverwriteOp>,
    pending_dirty_action: Option<PendingDirtyAction>,
    large_image_prompt: Option<LargeImagePrompt>,
    pub show_shortcuts_modal: bool,
    force_close_now: bool,

    // Уведомления
    toast: Option<ToastMessage>,
}

impl NexoraShotApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_paths: Vec<PathBuf>) -> Self {
        theme::install_theme_and_fonts(&cc.egui_ctx);

        let config = AppConfig::load();
        let policy = MemoryPolicy::detect(config.max_cache_mb);
        let fonts = Arc::new(Mutex::new(FontRegistry::with_system_fonts()));
        let render_cache = Arc::new(Mutex::new(RenderCache::new(policy.render_cache_bytes)));
        let worker = WorkerPool::new(cc.egui_ctx.clone());
        let recovery_entries = list_recovery_snapshots();

        let logo_texture = decode_logo_texture(&cc.egui_ctx);
        let project = Project::new("Без названия", 1280, 720, CanvasBackground::default());

        let mut app = Self {
            screen: Screen::Start,
            tool: Tool::Select,
            project,
            assets: AssetStore::new(),
            history: History::new(60),
            config,
            policy,
            fonts,
            render_cache,
            worker,
            current_project_path: None,
            selected_layer_id: None,
            renaming_layer_id: None,
            rename_buffer: String::new(),
            dragging_layer_id: None,
            zoom: 1.0,
            pan_offset: Vec2::ZERO,
            fit_pending: true,
            last_viewport_size: Vec2::new(900.0, 620.0),
            hover_canvas_pos: None,
            canvas_texture: None,
            logo_texture,
            recent_thumbnails: HashMap::new(),
            requested_thumbnails: HashSet::new(),
            layer_drag: None,
            crop_drag: None,
            create_drag: None,
            crop_target: CropTarget::Canvas,
            crop_rect: [0.0, 0.0, 1280.0, 720.0],
            crop_rect_initialized: false,
            is_file_hovered: false,
            preview_dirty: true,
            preview_in_flight: false,
            preview_seq: 0,
            recovery_dirty: false,
            last_recovery_save_time: 0.0,
            recovery_entries,
            new_project_dialog: None,
            resize_dialog: None,
            export_dialog: None,
            pending_delete_layer_id: None,
            pending_overwrite: None,
            pending_dirty_action: None,
            large_image_prompt: None,
            show_shortcuts_modal: false,
            force_close_now: false,
            toast: None,
        };

        if let Some(first) = startup_paths.into_iter().next() {
            app.open_path_auto(first);
        }

        app
    }

    pub fn is_dirty_or_pending(&self) -> bool {
        self.history.is_dirty() || self.history.has_pending_gesture()
    }

    pub fn mark_canvas_dirty(&mut self) {
        self.preview_dirty = true;
    }

    pub fn schedule_recovery_snapshot(&mut self) {
        self.recovery_dirty = true;
    }

    pub fn show_info(&mut self, text: impl Into<String>, now: f64) {
        self.toast = Some(ToastMessage {
            text: text.into(),
            is_error: false,
            created_at: now,
        });
    }

    pub fn show_error(&mut self, text: impl Into<String>, now: f64) {
        self.toast = Some(ToastMessage {
            text: text.into(),
            is_error: true,
            created_at: now,
        });
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if tool == Tool::Crop && self.tool != Tool::Crop {
            self.crop_rect_initialized = false;
        }
        self.tool = tool;
        self.create_drag = None;
        self.crop_drag = None;
    }

    pub fn fit_canvas_to_viewport(&mut self, viewport: Vec2) {
        let cw = self.project.canvas_width.max(1) as f32;
        let ch = self.project.canvas_height.max(1) as f32;
        let pad = 56.0;
        let avail_w = (viewport.x - pad).max(100.0);
        let avail_h = (viewport.y - pad).max(100.0);
        self.zoom = (avail_w / cw).min(avail_h / ch).clamp(0.05, 8.0);
        self.pan_offset = Vec2::ZERO;
    }

    pub fn crop_bounds_canvas(&self) -> [f32; 4] {
        if self.crop_target == CropTarget::SelectedImage {
            if let Some(id) = &self.selected_layer_id {
                if let Some(layer) = self.project.layer(id) {
                    if matches!(layer.content, LayerContent::Image(_)) {
                        return [layer.x, layer.y, layer.width, layer.height];
                    }
                }
            }
        }
        [
            0.0,
            0.0,
            self.project.canvas_width as f32,
            self.project.canvas_height as f32,
        ]
    }

    pub fn ensure_crop_rect_initialized(&mut self) {
        if !self.crop_rect_initialized {
            let b = self.crop_bounds_canvas();
            let inset_x = (b[2] * 0.08).round();
            let inset_y = (b[3] * 0.08).round();
            self.crop_rect = [
                b[0] + inset_x,
                b[1] + inset_y,
                (b[2] - inset_x * 2.0).max(16.0),
                (b[3] - inset_y * 2.0).max(16.0),
            ];
            self.crop_rect_initialized = true;
        }
    }

    pub fn apply_crop(&mut self) {
        let [cx, cy, cw, ch] = self.crop_rect;
        if self.crop_target == CropTarget::SelectedImage {
            if let Some(sel_id) = self.selected_layer_id.clone() {
                if let Some(layer) = self.project.layer(&sel_id).cloned() {
                    if let LayerContent::Image(img) = &layer.content {
                        let (ow, oh) = img.oriented_crop_dimensions();
                        let rel_x = ((cx - layer.x) / layer.width.max(1.0)).clamp(0.0, 0.99);
                        let rel_y = ((cy - layer.y) / layer.height.max(1.0)).clamp(0.0, 0.99);
                        let rel_w = (cw / layer.width.max(1.0)).clamp(0.01, 1.0 - rel_x);
                        let rel_h = (ch / layer.height.max(1.0)).clamp(0.01, 1.0 - rel_y);

                        // Пересчитываем прямоугольник обрезки в координаты исходного (до поворота) растра
                        let ox = (rel_x * ow as f32).round() as u32;
                        let oy = (rel_y * oh as f32).round() as u32;
                        let nw = ((rel_w * ow as f32).round() as u32).max(8).min(ow - ox);
                        let nh = ((rel_h * oh as f32).round() as u32).max(8).min(oh - oy);

                        self.history.push_before_change(
                            "Обрезка изображения",
                            &self.project,
                            Some(sel_id.clone()),
                        );
                        if let Some(target) = self.project.layer_mut(&sel_id) {
                            if let LayerContent::Image(im) = &mut target.content {
                                im.apply_oriented_crop(ox, oy, nw, nh);
                            }
                            target.x = cx.round();
                            target.y = cy.round();
                            target.width = cw.round().max(16.0);
                            target.height = ch.round().max(16.0);
                        }
                        self.project.touch();
                        self.mark_canvas_dirty();
                        self.schedule_recovery_snapshot();
                    }
                }
            }
        } else {
            let x = cx.max(0.0).round() as u32;
            let y = cy.max(0.0).round() as u32;
            let w = cw.max(MIN_CANVAS_DIM as f32).round() as u32;
            let h = ch.max(MIN_CANVAS_DIM as f32).round() as u32;
            self.history.push_before_change(
                "Обрезка холста",
                &self.project,
                self.selected_layer_id.clone(),
            );
            self.project.crop_canvas(x, y, w, h);
            self.fit_pending = true;
            self.mark_canvas_dirty();
            self.schedule_recovery_snapshot();
        }
        self.tool = Tool::Select;
        self.crop_rect_initialized = false;
    }

    pub fn cancel_crop(&mut self) {
        self.tool = Tool::Select;
        self.crop_rect_initialized = false;
        self.crop_drag = None;
    }

    pub fn rotate_entire_canvas(&mut self, clockwise: bool) {
        self.history.push_before_change(
            "Поворот холста",
            &self.project,
            self.selected_layer_id.clone(),
        );
        self.project.rotate_canvas_90(clockwise);
        self.fit_pending = true;
        self.mark_canvas_dirty();
        self.schedule_recovery_snapshot();
    }

    pub fn perform_undo(&mut self) {
        if let Some(sel) = self
            .history
            .undo(&mut self.project, self.selected_layer_id.clone())
        {
            self.selected_layer_id = sel;
            self.mark_canvas_dirty();
            self.schedule_recovery_snapshot();
        }
    }

    pub fn perform_redo(&mut self) {
        if let Some(sel) = self
            .history
            .redo(&mut self.project, self.selected_layer_id.clone())
        {
            self.selected_layer_id = sel;
            self.mark_canvas_dirty();
            self.schedule_recovery_snapshot();
        }
    }

    pub fn quick_add_text(&mut self) {
        self.history.push_before_change(
            "Добавление текста",
            &self.project,
            self.selected_layer_id.clone(),
        );
        let t = TextLayer {
            font_size: (self.project.canvas_height as f32 * 0.09)
                .clamp(24.0, 108.0)
                .round(),
            ..Default::default()
        };
        let w = (self.project.canvas_width as f32 * 0.55).clamp(200.0, 900.0);
        let h = (t.font_size * 1.9).clamp(64.0, 260.0);
        let x = ((self.project.canvas_width as f32 - w) * 0.5).round();
        let y = ((self.project.canvas_height as f32 - h) * 0.5).round();
        let layer = Layer::new(
            format!("Текст {}", self.project.layers.len() + 1),
            x,
            y,
            w.round(),
            h.round(),
            LayerContent::Text(t),
        );
        let id = self.project.add_layer(layer);
        self.selected_layer_id = Some(id);
        self.tool = Tool::Select;
        self.mark_canvas_dirty();
        self.schedule_recovery_snapshot();
    }

    pub fn quick_add_shape(&mut self) {
        self.history.push_before_change(
            "Добавление фигуры",
            &self.project,
            self.selected_layer_id.clone(),
        );
        let w = 280.0_f32.min(self.project.canvas_width as f32 * 0.6);
        let h = 150.0_f32.min(self.project.canvas_height as f32 * 0.5);
        let x = ((self.project.canvas_width as f32 - w) * 0.5).round();
        let y = ((self.project.canvas_height as f32 - h) * 0.5).round();
        let layer = Layer::new(
            format!("Фигура {}", self.project.layers.len() + 1),
            x,
            y,
            w.round(),
            h.round(),
            LayerContent::Shape(ShapeLayer::rounded_rect(
                20.0,
                Some(Rgba8::rgba(108, 140, 255, 220)),
                Some(Rgba8::WHITE),
                3.0,
            )),
        );
        let id = self.project.add_layer(layer);
        self.selected_layer_id = Some(id);
        self.tool = Tool::Select;
        self.mark_canvas_dirty();
        self.schedule_recovery_snapshot();
    }

    pub fn open_new_project_dialog(&mut self) {
        self.new_project_dialog = Some(NewProjectDialog::default());
    }

    pub fn request_open_new_dialog(&mut self) {
        self.history.commit_gesture(&self.project);
        if self.screen == Screen::Editor && self.is_dirty_or_pending() {
            self.pending_dirty_action = Some(PendingDirtyAction::OpenNewDialog);
        } else {
            self.open_new_project_dialog();
        }
    }

    pub fn request_go_to_start(&mut self) {
        self.history.commit_gesture(&self.project);
        if self.screen == Screen::Editor && self.is_dirty_or_pending() {
            self.pending_dirty_action = Some(PendingDirtyAction::GoToStart);
        } else {
            self.screen = Screen::Start;
            self.recovery_entries = list_recovery_snapshots();
        }
    }

    pub fn request_open_image_dialog(&mut self) {
        self.history.commit_gesture(&self.project);
        if self.screen == Screen::Editor && self.is_dirty_or_pending() {
            self.pending_dirty_action = Some(PendingDirtyAction::OpenImageDialog);
        } else {
            self.pick_and_open_image_dialog();
        }
    }

    pub fn open_resize_canvas_dialog(&mut self) {
        let w = self.project.canvas_width.max(1);
        let h = self.project.canvas_height.max(1);
        self.resize_dialog = Some(ResizeCanvasDialog {
            width_text: w.to_string(),
            height_text: h.to_string(),
            keep_aspect: true,
            aspect_ratio: w as f32 / h as f32,
            scale_layers: true,
            error: None,
        });
    }

    pub fn open_export_dialog(&mut self) {
        self.history.commit_gesture(&self.project);
        self.export_dialog = Some(ExportDialog::new(self.config.default_jpeg_quality));
    }

    pub fn pick_and_open_image_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Открыть изображение или проект NexoraShot")
            .add_filter(
                "Изображения и проекты",
                &["png", "jpg", "jpeg", "webp", PROJECT_EXTENSION],
            )
            .add_filter("Изображения (PNG, JPEG, WebP)", &["png", "jpg", "jpeg", "webp"])
            .add_filter("Проекты NexoraShot (.nxshot)", &[PROJECT_EXTENSION])
            .pick_file()
        {
            self.open_path_auto(path);
        }
    }

    pub fn pick_and_open_project_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Открыть проект NexoraShot")
            .add_filter("Проекты NexoraShot (.nxshot)", &[PROJECT_EXTENSION])
            .pick_file()
        {
            self.worker.open_project(path, self.policy);
        }
    }

    pub fn pick_and_add_image_layer_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Добавить изображение слоем")
            .add_filter("Изображения (PNG, JPEG, WebP)", &["png", "jpg", "jpeg", "webp"])
            .pick_file()
        {
            self.worker
                .inspect_and_open_image(path, self.policy, OpenIntent::AddAsLayer, false);
        }
    }

    pub fn open_path_auto(&mut self, path: PathBuf) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if ext.as_deref() == Some(PROJECT_EXTENSION) {
            self.worker.open_project(path, self.policy);
        } else {
            self.worker
                .inspect_and_open_image(path, self.policy, OpenIntent::NewDocument, false);
        }
    }

    pub fn save_current_project(&mut self, force_save_as: bool) {
        self.history.commit_gesture(&self.project);
        if !force_save_as {
            if let Some(existing) = self.current_project_path.clone() {
                // Для уже открытого .nxshot файла проекта перезаписываем с автоматической копией .bak
                let rev = self.history.revision();
                let ids = self.project.referenced_asset_ids();
                let snap_assets = self.assets.snapshot_for_ids(&ids);
                self.worker.save_project_async(
                    self.project.clone(),
                    snap_assets,
                    existing,
                    true,
                    rev,
                );
                return;
            }
        }

        let default_name = format!("{}.{PROJECT_EXTENSION}", sanitize_filename(&self.project.name));
        if let Some(mut target) = rfd::FileDialog::new()
            .set_title("Сохранить проект NexoraShot")
            .set_file_name(&default_name)
            .add_filter("Проект NexoraShot (.nxshot)", &[PROJECT_EXTENSION])
            .save_file()
        {
            if target.extension().and_then(|e| e.to_str()) != Some(PROJECT_EXTENSION) {
                target.set_extension(PROJECT_EXTENSION);
            }
            let rev = self.history.revision();
            let ids = self.project.referenced_asset_ids();
            let snap_assets = self.assets.snapshot_for_ids(&ids);
            // Передаём allow_overwrite = false: если файл уже существует, покажем явное подтверждение.
            self.worker.save_project_async(
                self.project.clone(),
                snap_assets,
                target,
                false,
                rev,
            );
        }
    }

    pub fn remove_recent_entry(&mut self, path: &Path) {
        self.config.remove_recent(path);
        self.recent_thumbnails.remove(path);
        self.requested_thumbnails.remove(path);
        let _ = self.config.save();
    }

    pub fn ensure_thumbnail_requested(&mut self, path: &Path) {
        if self.recent_thumbnails.contains_key(path) || self.requested_thumbnails.contains(path) {
            return;
        }
        self.requested_thumbnails.insert(path.to_path_buf());
        self.worker.load_thumbnail_async(path.to_path_buf());
    }

    pub fn recover_from_snapshot(&mut self, path: PathBuf) {
        self.worker.open_project(path, self.policy);
    }

    pub fn dismiss_recovery_entries(&mut self) {
        for e in self.recovery_entries.drain(..) {
            if let Some(stem) = e.path.file_stem().and_then(|s| s.to_str()) {
                if let Some(id) = stem.strip_prefix("recovery-") {
                    remove_recovery_snapshot(id);
                }
            }
        }
    }

    fn process_worker_events(&mut self, ctx: &egui::Context, now: f64) {
        let events = self.worker.poll();
        for ev in events {
            match ev {
                WorkerEvent::InspectedImage { info, intent } => {
                    self.large_image_prompt = Some(LargeImagePrompt { info, intent });
                }
                WorkerEvent::ImageOpened {
                    path,
                    display_name,
                    image,
                    intent,
                } => {
                    let iw = image.width();
                    let ih = image.height();
                    match intent {
                        OpenIntent::NewDocument => {
                            let mut assets = AssetStore::new();
                            let asset_id = assets.insert_new(image);
                            let project = Project::from_image(
                                display_name.clone(),
                                asset_id,
                                iw,
                                ih,
                                path.clone(),
                            );
                            if let Ok(mut c) = self.render_cache.lock() {
                                c.clear();
                            }
                            self.project = project;
                            self.assets = assets;
                            self.current_project_path = None;
                            self.selected_layer_id =
                                self.project.layers.first().map(|l| l.id.clone());
                            self.history.reset(true);
                            self.screen = Screen::Editor;
                            self.tool = Tool::Select;
                            self.fit_pending = true;
                            self.mark_canvas_dirty();
                            if let Some(p) = path {
                                self.config.record_recent(p, display_name, iw, ih, false);
                                let _ = self.config.save();
                            }
                            self.show_info(
                                format!(
                                    "Изображение открыто ({iw}×{ih} пкс). Исходный файл не изменяется."
                                ),
                                now,
                            );
                        }
                        OpenIntent::AddAsLayer => {
                            self.history.push_before_change(
                                "Добавление фото",
                                &self.project,
                                self.selected_layer_id.clone(),
                            );
                            let asset_id = self.assets.insert_new(image);
                            let cw = self.project.canvas_width as f32;
                            let ch = self.project.canvas_height as f32;
                            let fit_scale = ((cw * 0.85) / iw.max(1) as f32)
                                .min((ch * 0.85) / ih.max(1) as f32)
                                .min(1.0);
                            let lw = (iw as f32 * fit_scale).round().max(16.0);
                            let lh = (ih as f32 * fit_scale).round().max(16.0);
                            let lx = ((cw - lw) * 0.5).round();
                            let ly = ((ch - lh) * 0.5).round();
                            let layer = Layer::new(
                                display_name,
                                lx,
                                ly,
                                lw,
                                lh,
                                LayerContent::Image(ImageLayer::new(asset_id, iw, ih)),
                            );
                            let new_id = self.project.add_layer(layer);
                            self.selected_layer_id = Some(new_id);
                            self.tool = Tool::Select;
                            self.mark_canvas_dirty();
                            self.schedule_recovery_snapshot();
                            self.show_info(format!("Добавлен слой изображения ({iw}×{ih} пкс)."), now);
                        }
                    }
                }
                WorkerEvent::ProjectOpened(loaded) => {
                    if let Ok(mut c) = self.render_cache.lock() {
                        c.clear();
                    }
                    let is_recovery = loaded
                        .path
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        == Some("recovery");

                    let w = loaded.project.canvas_width;
                    let h = loaded.project.canvas_height;
                    let name = loaded.project.name.clone();
                    self.project = loaded.project;
                    self.assets = loaded.assets;
                    self.selected_layer_id = self.project.layers.last().map(|l| l.id.clone());
                    if is_recovery {
                        self.current_project_path = None;
                        self.history.reset(false);
                        self.show_info(
                            "Проект восстановлен из резервной копии. Сохраните его в удобную папку.",
                            now,
                        );
                    } else {
                        self.current_project_path = Some(loaded.path.clone());
                        self.history.reset(true);
                        self.config.record_recent(loaded.path, name, w, h, true);
                        let _ = self.config.save();
                        self.show_info(format!("Проект загружен ({w}×{h} пкс)."), now);
                    }
                    self.screen = Screen::Editor;
                    self.tool = Tool::Select;
                    self.fit_pending = true;
                    self.mark_canvas_dirty();
                }
                WorkerEvent::ProjectSaved {
                    result,
                    project_id,
                    project_name,
                    width,
                    height,
                    saved_revision,
                } => {
                    if self.project.id == project_id && self.history.revision() == saved_revision {
                        self.history.mark_saved();
                    }
                    self.current_project_path = Some(result.path.clone());
                    self.recovery_dirty = false;
                    remove_recovery_snapshot(&project_id);
                    self.config
                        .record_recent(result.path.clone(), project_name, width, height, true);
                    let _ = self.config.save();
                    self.recent_thumbnails.remove(&result.path);
                    self.requested_thumbnails.remove(&result.path);

                    let msg = if let Some(bak) = result.backup_path {
                        format!(
                            "Проект сохранён ({}). Предыдущая версия: {}",
                            format_bytes_ru(result.bytes_written),
                            bak.display()
                        )
                    } else {
                        format!("Проект сохранён ({}).", format_bytes_ru(result.bytes_written))
                    };
                    self.show_info(msg, now);
                }
                WorkerEvent::RecoverySaved => {}
                WorkerEvent::ImageExported(summary) => {
                    let msg = format!(
                        "Экспорт готов: {}×{} пкс, {}, {}",
                        summary.width,
                        summary.height,
                        summary.format.short_name(),
                        format_bytes_ru(summary.bytes_written)
                    );
                    if let Some(dlg) = &mut self.export_dialog {
                        dlg.last_error = None;
                        dlg.last_summary = Some(summary);
                    }
                    self.show_info(msg, now);
                }
                WorkerEvent::ThumbnailReady { path, image } => {
                    let ci = ColorImage::from_rgba_unmultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    );
                    let tex = ctx.load_texture(
                        format!("thumb-{}", path.display()),
                        ci,
                        TextureOptions::LINEAR,
                    );
                    self.recent_thumbnails.insert(path, tex);
                }
                WorkerEvent::OverwriteRequired { operation } => {
                    self.pending_overwrite = Some(operation);
                }
                WorkerEvent::Error { task, error } => {
                    let text = format!("{task}: {error}");
                    if task == "Экспорт изображения" {
                        if let Some(dlg) = &mut self.export_dialog {
                            dlg.last_error = Some(text.clone());
                        }
                    }
                    self.show_error(text, now);
                }
                WorkerEvent::PreviewRendered { seq, image } => {
                    self.preview_in_flight = false;
                    if seq >= self.preview_seq {
                        let ci = ColorImage::from_rgba_unmultiplied(
                            [image.width() as usize, image.height() as usize],
                            image.as_raw(),
                        );
                        if let Some(tex) = &mut self.canvas_texture {
                            tex.set(ci, TextureOptions::LINEAR);
                        } else {
                            self.canvas_texture = Some(ctx.load_texture(
                                "nexorashot_canvas",
                                ci,
                                TextureOptions::LINEAR,
                            ));
                        }
                    }
                }
            }
        }
    }

    fn maybe_kick_preview_render(&mut self) {
        if self.screen != Screen::Editor || !self.preview_dirty || self.preview_in_flight {
            return;
        }
        self.preview_dirty = false;
        self.preview_in_flight = true;
        self.preview_seq = self.preview_seq.wrapping_add(1);

        let pixels = (self.project.canvas_width as u64) * (self.project.canvas_height as u64);
        let max_dim = self.project.canvas_width.max(self.project.canvas_height).max(1) as f32;
        // Во время активного перетаскивания на большом холсте рендерим быстрое превью;
        // в покое и при экспорте всегда используется точное разрешение 1:1.
        let scale = if (self.layer_drag.is_some() || self.history.has_pending_gesture())
            && pixels > 1_800_000
        {
            (1600.0 / max_dim).min(1.0)
        } else {
            1.0
        };

        let ids = self.project.referenced_asset_ids();
        let snap_assets = self.assets.snapshot_for_ids(&ids);
        self.worker.render_preview_async(
            self.preview_seq,
            self.project.clone(),
            snap_assets,
            Arc::clone(&self.fonts),
            Arc::clone(&self.render_cache),
            scale,
        );
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let (hovered, dropped) = ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()));
        self.is_file_hovered = hovered;

        // Обрабатываем первый перетащенный файл за раз для предсказуемости.
        if let Some(file) = dropped.into_iter().next() {
            let path = file.path().to_path_buf();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            let intent = if self.screen == Screen::Editor {
                OpenIntent::AddAsLayer
            } else {
                OpenIntent::NewDocument
            };

            if path.exists() {
                if ext.as_deref() == Some(PROJECT_EXTENSION) {
                    if self.screen == Screen::Editor && self.is_dirty_or_pending() {
                        self.pending_dirty_action = Some(PendingDirtyAction::OpenSpecificPath(path));
                    } else {
                        self.worker.open_project(path, self.policy);
                    }
                } else {
                    self.worker
                        .inspect_and_open_image(path, self.policy, intent, false);
                }
            } else if let Ok(bytes) = file.bytes() {
                self.worker
                    .open_image_from_bytes(path, bytes, self.policy, intent);
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_shortcuts_modal
            && ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::F1))
        {
            self.show_shortcuts_modal = false;
            return;
        }
        if ctx.egui_wants_keyboard_input() || self.has_blocking_modal() {
            return;
        }
        let (cmd, shift, keys) = ctx.input(|i| {
            (
                i.modifiers.command,
                i.modifiers.shift,
                (
                    i.key_pressed(Key::Z),
                    i.key_pressed(Key::Y),
                    i.key_pressed(Key::S),
                    i.key_pressed(Key::E),
                    i.key_pressed(Key::N),
                    i.key_pressed(Key::O),
                    i.key_pressed(Key::Num0),
                    i.key_pressed(Key::Num1),
                    i.key_pressed(Key::Equals) || i.key_pressed(Key::Plus),
                    i.key_pressed(Key::Minus),
                    i.key_pressed(Key::Delete),
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::Enter),
                ),
            )
        });
        let (k_z, k_y, k_s, k_e, k_n, k_o, k_0, k_1, k_plus, k_minus, k_del, k_esc, k_enter) = keys;

        if ctx.input(|i| i.key_pressed(Key::F1)) {
            self.show_shortcuts_modal = true;
            return;
        }
        if cmd && k_n {
            self.request_open_new_dialog();
            return;
        }
        if cmd && k_o {
            self.request_open_image_dialog();
            return;
        }

        if self.screen != Screen::Editor {
            return;
        }

        if cmd && k_z && !shift {
            self.perform_undo();
        } else if (cmd && k_y) || (cmd && shift && k_z) {
            self.perform_redo();
        } else if cmd && k_s && shift {
            self.save_current_project(true);
        } else if cmd && k_s {
            self.save_current_project(false);
        } else if cmd && k_e {
            self.open_export_dialog();
        } else if cmd && k_0 {
            self.fit_pending = true;
        } else if cmd && k_1 {
            self.zoom = 1.0;
            self.pan_offset = Vec2::ZERO;
        } else if cmd && k_plus {
            self.zoom = (self.zoom * 1.25).clamp(0.05, 16.0);
        } else if cmd && k_minus {
            self.zoom = (self.zoom / 1.25).clamp(0.05, 16.0);
        } else if self.tool == Tool::Crop && k_enter {
            self.apply_crop();
        } else if self.tool == Tool::Crop && k_esc {
            self.cancel_crop();
        } else if k_del {
            if self.selected_layer_id.is_some() {
                self.pending_delete_layer_id = self.selected_layer_id.clone();
            }
        } else if !cmd {
            let tool_key = ctx.input(|i| {
                if i.key_pressed(Key::V) {
                    Some(Tool::Select)
                } else if i.key_pressed(Key::H) {
                    Some(Tool::Pan)
                } else if i.key_pressed(Key::C) {
                    Some(Tool::Crop)
                } else if i.key_pressed(Key::T) {
                    Some(Tool::Text)
                } else if i.key_pressed(Key::R) {
                    Some(Tool::Rect)
                } else if i.key_pressed(Key::U) {
                    Some(Tool::RoundedRect)
                } else if i.key_pressed(Key::O) {
                    Some(Tool::Ellipse)
                } else if i.key_pressed(Key::L) {
                    Some(Tool::Line)
                } else if i.key_pressed(Key::A) {
                    Some(Tool::Arrow)
                } else {
                    None
                }
            });
            if let Some(t) = tool_key {
                self.set_tool(t);
            }

            // Точный сдвиг выбранного слоя клавишами стрелок
            if let Some(sel_id) = self.selected_layer_id.clone() {
                let step = if shift { 10.0 } else { 1.0 };
                let (dx, dy) = ctx.input(|i| {
                    let mut x = 0.0;
                    let mut y = 0.0;
                    if i.key_pressed(Key::ArrowLeft) {
                        x -= step;
                    }
                    if i.key_pressed(Key::ArrowRight) {
                        x += step;
                    }
                    if i.key_pressed(Key::ArrowUp) {
                        y -= step;
                    }
                    if i.key_pressed(Key::ArrowDown) {
                        y += step;
                    }
                    (x, y)
                });
                if dx != 0.0 || dy != 0.0 {
                    self.history.push_before_change(
                        "Сдвиг слоя",
                        &self.project,
                        Some(sel_id.clone()),
                    );
                    if let Some(layer) = self.project.layer_mut(&sel_id) {
                        layer.x += dx;
                        layer.y += dy;
                        self.project.touch();
                        self.mark_canvas_dirty();
                        self.schedule_recovery_snapshot();
                    }
                }
            }
        }
    }

    fn has_blocking_modal(&self) -> bool {
        self.new_project_dialog.is_some()
            || self.resize_dialog.is_some()
            || self.export_dialog.is_some()
            || self.pending_delete_layer_id.is_some()
            || self.pending_overwrite.is_some()
            || self.pending_dirty_action.is_some()
            || self.large_image_prompt.is_some()
            || self.show_shortcuts_modal
    }

    fn draw_modals(&mut self, ctx: &egui::Context, now: f64) {
        self.draw_new_project_modal(ctx, now);
        self.draw_resize_modal(ctx);
        self.draw_export_modal(ctx);
        self.draw_delete_layer_modal(ctx);
        self.draw_overwrite_modal(ctx);
        self.draw_unsaved_modal(ctx);
        self.draw_large_image_modal(ctx);
        self.draw_shortcuts_modal(ctx);
    }

    fn draw_shortcuts_modal(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts_modal {
            return;
        }
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        egui::Modal::new(egui::Id::unique("shortcuts_modal")).show(ctx, |ui| {
            ui.set_min_width(420.0);
            ui.label(
                RichText::new("Горячие клавиши")
                    .font(FontId::new(18.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(8.0);
            let rows: &[(&str, &str)] = &[
                ("Ctrl + N", "Новый проект"),
                ("Ctrl + O", "Открыть изображение или проект"),
                ("Ctrl + S / Ctrl + Shift + S", "Сохранить / Сохранить как"),
                ("Ctrl + E", "Экспортировать изображение"),
                ("Ctrl + Z / Ctrl + Y", "Отменить / Повторить действие"),
                ("Ctrl + 0 / Ctrl + 1", "Вписать холст / Масштаб 100%"),
                ("Ctrl + Колесо / Ctrl + ±", "Масштабирование холста"),
                ("Пробел + ЛКМ / СКМ", "Перемещение холста"),
                ("V / H / C / T", "Выбор / Рука / Обрезка / Текст"),
                ("R / U / O / L / A", "Прямоуг. / Скругл. / Эллипс / Линия / Стрелка"),
                ("Стрелки / Shift + Стрелки", "Сдвиг слоя на 1 / 10 пкс"),
                ("Delete", "Удалить слой (с подтверждением)"),
                ("Enter / Esc", "Применить / отменить обрезку"),
                ("F1", "Открыть эту справку"),
            ];
            for (keys, desc) in rows {
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(185.0, 20.0), |ui| {
                        ui.label(
                            RichText::new(*keys)
                                .size(12.0)
                                .color(ACCENT_TEAL),
                        );
                    });
                    ui.label(RichText::new(*desc).size(12.0).color(TEXT_SECONDARY));
                });
            }
            ui.add_space(12.0);
            if ui
                .add(egui::Button::new("Закрыть").min_size(Vec2::new(96.0, 30.0)))
                .clicked()
            {
                close = true;
            }
        });
        if close {
            self.show_shortcuts_modal = false;
        }
    }

    fn draw_new_project_modal(&mut self, ctx: &egui::Context, now: f64) {
        let Some(mut dlg) = self.new_project_dialog.take() else {
            return;
        };
        let mut keep_open = true;
        let mut create_project = false;

        egui::Modal::new(egui::Id::unique("new_project_modal")).show(ctx, |ui| {
            ui.set_min_width(440.0);
            ui.label(
                RichText::new("Новый проект")
                    .font(FontId::new(19.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(8.0);

            ui.label(RichText::new("Название проекта").size(12.5).color(TEXT_SECONDARY));
            ui.add(egui::TextEdit::singleline(&mut dlg.name).desired_width(f32::INFINITY));

            ui.add_space(8.0);
            ui.label(RichText::new("Готовый размер холста").size(12.5).color(TEXT_SECONDARY));
            ui.horizontal_wrapped(|ui| {
                for preset in CanvasPreset::ALL {
                    let selected = dlg.preset == *preset;
                    if ui.selectable_label(selected, preset.label_ru()).clicked() {
                        dlg.preset = *preset;
                        if let Some((pw, ph)) = preset.dimensions() {
                            dlg.width_text = pw.to_string();
                            dlg.height_text = ph.to_string();
                        }
                        dlg.error = None;
                    }
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ширина:").size(12.5).color(TEXT_SECONDARY));
                let w_edit = ui.add(egui::TextEdit::singleline(&mut dlg.width_text).desired_width(90.0));
                ui.label("пкс");
                ui.add_space(14.0);
                ui.label(RichText::new("Высота:").size(12.5).color(TEXT_SECONDARY));
                let h_edit = ui.add(egui::TextEdit::singleline(&mut dlg.height_text).desired_width(90.0));
                ui.label("пкс");
                if w_edit.changed() || h_edit.changed() {
                    dlg.preset = CanvasPreset::Custom;
                    dlg.error = None;
                }
            });

            if let (Ok(w), Ok(h)) = (
                dlg.width_text.trim().parse::<u32>(),
                dlg.height_text.trim().parse::<u32>(),
            ) {
                let est = MemoryPolicy::estimate_rgba_bytes(w, h);
                ui.label(
                    RichText::new(format!(
                        "Оценка памяти на буфер холста: {}",
                        format_bytes_ru(est)
                    ))
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.radio_value(&mut dlg.transparent_bg, false, "Цветной фон");
                ui.radio_value(&mut dlg.transparent_bg, true, "Прозрачный фон");
                if !dlg.transparent_bg {
                    let mut c32 = rgba8_to_color32(dlg.bg_color);
                    if color_edit_button_srgba(ui, &mut c32, Alpha::Opaque).changed() {
                        dlg.bg_color = color32_to_rgba8(c32);
                    }
                }
            });

            if let Some(err) = &dlg.error {
                ui.add_space(6.0);
                ui.label(RichText::new(err).size(12.0).color(DANGER));
            }

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Создать").color(Color32::WHITE))
                            .fill(ACCENT)
                            .min_size(Vec2::new(110.0, 32.0)),
                    )
                    .clicked()
                {
                    create_project = true;
                }
                if ui
                    .add(egui::Button::new("Отмена").min_size(Vec2::new(90.0, 32.0)))
                    .clicked()
                {
                    keep_open = false;
                }
            });
        });

        if create_project {
            let parsed_w = dlg.width_text.trim().parse::<u32>();
            let parsed_h = dlg.height_text.trim().parse::<u32>();
            match (parsed_w, parsed_h) {
                (Ok(w), Ok(h))
                    if (MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&w)
                        && (MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&h) =>
                {
                    let bg = if dlg.transparent_bg {
                        CanvasBackground::Transparent
                    } else {
                        CanvasBackground::Solid(dlg.bg_color)
                    };
                    if let Ok(mut c) = self.render_cache.lock() {
                        c.clear();
                    }
                    self.project = Project::new(dlg.name.clone(), w, h, bg);
                    self.assets = AssetStore::new();
                    self.current_project_path = None;
                    self.selected_layer_id = None;
                    self.history.reset(true);
                    self.screen = Screen::Editor;
                    self.tool = Tool::Select;
                    self.fit_pending = true;
                    self.mark_canvas_dirty();
                    self.show_info(format!("Создан проект «{}» ({w}×{h} пкс).", self.project.name), now);
                    keep_open = false;
                }
                _ => {
                    dlg.error = Some(format!(
                        "Укажите целые размеры от {MIN_CANVAS_DIM} до {MAX_CANVAS_DIM} пкс."
                    ));
                }
            }
        }

        if keep_open {
            self.new_project_dialog = Some(dlg);
        }
    }

    fn draw_resize_modal(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.resize_dialog.take() else {
            return;
        };
        let mut keep_open = true;
        let mut apply = false;

        egui::Modal::new(egui::Id::unique("resize_canvas_modal")).show(ctx, |ui| {
            ui.set_min_width(360.0);
            ui.label(
                RichText::new("Изменить размер холста")
                    .font(FontId::new(18.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Ширина:");
                let wr = ui.add(egui::TextEdit::singleline(&mut dlg.width_text).desired_width(84.0));
                if wr.changed() && dlg.keep_aspect {
                    if let Ok(w) = dlg.width_text.trim().parse::<u32>() {
                        let nh = ((w as f32 / dlg.aspect_ratio).round() as u32)
                            .clamp(MIN_CANVAS_DIM, MAX_CANVAS_DIM);
                        dlg.height_text = nh.to_string();
                    }
                }
                ui.label("Высота:");
                let hr = ui.add(egui::TextEdit::singleline(&mut dlg.height_text).desired_width(84.0));
                if hr.changed() && dlg.keep_aspect {
                    if let Ok(h) = dlg.height_text.trim().parse::<u32>() {
                        let nw = ((h as f32 * dlg.aspect_ratio).round() as u32)
                            .clamp(MIN_CANVAS_DIM, MAX_CANVAS_DIM);
                        dlg.width_text = nw.to_string();
                    }
                }
            });
            ui.checkbox(&mut dlg.keep_aspect, "Сохранять пропорции");
            ui.checkbox(&mut dlg.scale_layers, "Масштабировать слои вместе с холстом");

            if let Some(err) = &dlg.error {
                ui.label(RichText::new(err).size(12.0).color(DANGER));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new("Применить").fill(ACCENT))
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Отмена").clicked() {
                    keep_open = false;
                }
            });
        });

        if apply {
            match (
                dlg.width_text.trim().parse::<u32>(),
                dlg.height_text.trim().parse::<u32>(),
            ) {
                (Ok(w), Ok(h))
                    if (MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&w)
                        && (MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&h) =>
                {
                    self.history.push_before_change(
                        "Размер холста",
                        &self.project,
                        self.selected_layer_id.clone(),
                    );
                    self.project.resize_canvas(w, h, dlg.scale_layers);
                    self.fit_pending = true;
                    self.mark_canvas_dirty();
                    self.schedule_recovery_snapshot();
                    keep_open = false;
                }
                _ => {
                    dlg.error = Some(format!(
                        "Введите размеры от {MIN_CANVAS_DIM} до {MAX_CANVAS_DIM} пкс."
                    ));
                }
            }
        }

        if keep_open {
            self.resize_dialog = Some(dlg);
        }
    }

    fn draw_export_modal(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.export_dialog.take() else {
            return;
        };
        let mut keep_open = true;
        let mut run_export = false;

        egui::Modal::new(egui::Id::unique("export_modal")).show(ctx, |ui| {
            ui.set_min_width(430.0);
            ui.label(
                RichText::new("Экспорт изображения")
                    .font(FontId::new(19.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Итоговый размер: {}×{} пкс",
                    self.project.canvas_width, self.project.canvas_height
                ))
                .size(13.0)
                .color(TEXT_SECONDARY),
            );
            ui.label(
                RichText::new(
                    "Экспорт использует тот же движок отрисовки, что и холст (текст, слои и прозрачность совпадают).",
                )
                .size(11.5)
                .color(TEXT_MUTED),
            );

            ui.add_space(10.0);
            ui.label(RichText::new("Формат").size(12.5).color(TEXT_SECONDARY));
            for fmt in ExportFormat::ALL {
                if ui.radio(dlg.format == *fmt, fmt.label_ru()).clicked() {
                    dlg.format = *fmt;
                }
            }

            if dlg.format.supports_quality_slider() {
                ui.add_space(6.0);
                ui.add(
                    egui::Slider::new(&mut dlg.jpeg_quality, 1..=100)
                        .text("Качество JPEG")
                        .suffix("%"),
                );
                if matches!(self.project.background, CanvasBackground::Transparent) {
                    ui.label(
                        RichText::new(
                            "JPEG не поддерживает прозрачность — прозрачные области будут залиты белым цветом.",
                        )
                        .size(11.5)
                        .color(WARNING),
                    );
                }
            } else if dlg.format == ExportFormat::WebpLossless {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Используется чистый Rust-кодировщик WebP без потерь (VP8L) с поддержкой прозрачности.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            }

            if let Some(summary) = &dlg.last_summary {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "Готово: {}×{} пкс • {} • {}\n{}",
                        summary.width,
                        summary.height,
                        summary.format.short_name(),
                        format_bytes_ru(summary.bytes_written),
                        summary.path.display()
                    ))
                    .size(12.0)
                    .color(SUCCESS),
                );
            }

            if let Some(err) = &dlg.last_error {
                ui.add_space(8.0);
                ui.label(RichText::new(err).size(12.0).color(DANGER));
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Выбрать файл и экспортировать").color(Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .min_size(Vec2::new(220.0, 32.0)),
                    )
                    .clicked()
                {
                    run_export = true;
                }
                if ui
                    .add(egui::Button::new("Закрыть").min_size(Vec2::new(84.0, 32.0)))
                    .clicked()
                {
                    keep_open = false;
                }
            });
        });

        if run_export {
            self.config.default_jpeg_quality = dlg.jpeg_quality;
            let _ = self.config.save();
            let ext = dlg.format.extension();
            let default_name = format!("{}.{}", sanitize_filename(&self.project.name), ext);
            let filter_name = dlg.format.short_name();
            if let Some(mut path) = rfd::FileDialog::new()
                .set_title("Экспортировать изображение")
                .set_file_name(&default_name)
                .add_filter(filter_name, &[ext])
                .save_file()
            {
                if path.extension().is_none() {
                    path.set_extension(ext);
                }
                let ids = self.project.referenced_asset_ids();
                let snap_assets = self.assets.snapshot_for_ids(&ids);
                // allow_overwrite = false: если файл существует, покажем диалог подтверждения.
                self.worker.export_image_async(
                    self.project.clone(),
                    snap_assets,
                    Arc::clone(&self.fonts),
                    path,
                    dlg.format,
                    dlg.jpeg_quality,
                    false,
                );
            }
        }

        if keep_open {
            self.export_dialog = Some(dlg);
        }
    }

    fn draw_delete_layer_modal(&mut self, ctx: &egui::Context) {
        let Some(target_id) = self.pending_delete_layer_id.clone() else {
            return;
        };
        let layer_name = self
            .project
            .layer(&target_id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "Слой".to_string());

        let mut close = false;
        let mut confirm = false;
        egui::Modal::new(egui::Id::unique("delete_layer_modal")).show(ctx, |ui| {
            ui.set_min_width(340.0);
            ui.label(
                RichText::new("Удалить слой?")
                    .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Слой «{layer_name}» будет удалён. Это действие можно отменить через Ctrl+Z."
                ))
                .size(12.5)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Удалить").color(Color32::WHITE))
                            .fill(DANGER),
                    )
                    .clicked()
                {
                    confirm = true;
                    close = true;
                }
                if ui.button("Отмена").clicked() {
                    close = true;
                }
            });
        });

        if confirm {
            self.history.push_before_change(
                "Удаление слоя",
                &self.project,
                self.selected_layer_id.clone(),
            );
            self.project.remove_layer(&target_id);
            if self.selected_layer_id.as_deref() == Some(target_id.as_str()) {
                self.selected_layer_id = self.project.layers.last().map(|l| l.id.clone());
            }
            self.mark_canvas_dirty();
            self.schedule_recovery_snapshot();
        }
        if close {
            self.pending_delete_layer_id = None;
        }
    }

    fn draw_overwrite_modal(&mut self, ctx: &egui::Context) {
        let Some(op) = self.pending_overwrite.clone() else {
            return;
        };
        let path_display = match &op {
            OverwriteOp::SaveProject { target_path, .. }
            | OverwriteOp::ExportImage { target_path, .. } => target_path.display().to_string(),
        };

        let mut close = false;
        let mut confirm = false;
        egui::Modal::new(egui::Id::unique("overwrite_modal")).show(ctx, |ui| {
            ui.set_min_width(380.0);
            ui.label(
                RichText::new("Файл уже существует")
                    .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                    .color(WARNING),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Перезаписать «{path_display}»?\nПри перезаписи проекта рядом создаётся резервная копия .bak."
                ))
                .size(12.5)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new("Перезаписать").fill(Color32::from_rgb(150, 96, 30)))
                    .clicked()
                {
                    confirm = true;
                    close = true;
                }
                if ui.button("Отмена").clicked() {
                    close = true;
                }
            });
        });

        if confirm {
            let ids = self.project.referenced_asset_ids();
            let snap_assets = self.assets.snapshot_for_ids(&ids);
            match op {
                OverwriteOp::SaveProject {
                    target_path,
                    revision,
                } => {
                    self.worker.save_project_async(
                        self.project.clone(),
                        snap_assets,
                        target_path,
                        true,
                        revision,
                    );
                }
                OverwriteOp::ExportImage {
                    target_path,
                    format,
                    jpeg_quality,
                } => {
                    self.worker.export_image_async(
                        self.project.clone(),
                        snap_assets,
                        Arc::clone(&self.fonts),
                        target_path,
                        format,
                        jpeg_quality,
                        true,
                    );
                }
            }
        }
        if close {
            self.pending_overwrite = None;
        }
    }

    fn draw_unsaved_modal(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_dirty_action.clone() else {
            return;
        };
        let mut choice: Option<u8> = None;

        egui::Modal::new(egui::Id::unique("unsaved_changes_modal")).show(ctx, |ui| {
            ui.set_min_width(380.0);
            ui.label(
                RichText::new("Есть несохранённые изменения")
                    .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                    .color(WARNING),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Проект «{}» не сохранён. Сохранить изменения перед продолжением?",
                    self.project.name
                ))
                .size(12.5)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new("Сохранить").fill(ACCENT))
                    .clicked()
                {
                    choice = Some(1);
                }
                if ui
                    .add(egui::Button::new("Не сохранять").fill(Color32::from_rgb(122, 52, 58)))
                    .clicked()
                {
                    choice = Some(2);
                }
                if ui.button("Отмена").clicked() {
                    choice = Some(0);
                }
            });
        });

        match choice {
            Some(0) => {
                self.pending_dirty_action = None;
            }
            Some(1) => {
                self.pending_dirty_action = None;
                self.save_current_project(false);
            }
            Some(2) => {
                self.pending_dirty_action = None;
                self.history.mark_saved();
                self.recovery_dirty = false;
                remove_recovery_snapshot(&self.project.id);
                match action {
                    PendingDirtyAction::CloseApp => {
                        self.force_close_now = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    PendingDirtyAction::GoToStart => {
                        self.screen = Screen::Start;
                        self.recovery_entries = list_recovery_snapshots();
                    }
                    PendingDirtyAction::OpenNewDialog => self.open_new_project_dialog(),
                    PendingDirtyAction::OpenImageDialog => self.pick_and_open_image_dialog(),
                    PendingDirtyAction::OpenSpecificPath(p) => self.open_path_auto(p),
                }
            }
            _ => {}
        }
    }

    fn draw_large_image_modal(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.large_image_prompt.clone() else {
            return;
        };
        let mut close = false;
        let mut proceed = false;

        egui::Modal::new(egui::Id::unique("large_image_modal")).show(ctx, |ui| {
            ui.set_min_width(400.0);
            ui.label(
                RichText::new("Большое изображение")
                    .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                    .color(WARNING),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Файл «{}» имеет размер {}×{} пкс и потребует примерно {} ОЗУ в распакованном виде.\nОткрытие может занять немного времени.",
                    prompt.info.path.display(),
                    prompt.info.width,
                    prompt.info.height,
                    format_bytes_ru(prompt.info.estimated_ram_bytes)
                ))
                .size(12.5)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new("Открыть всё равно").fill(ACCENT))
                    .clicked()
                {
                    proceed = true;
                    close = true;
                }
                if ui.button("Отмена").clicked() {
                    close = true;
                }
            });
        });

        if proceed {
            self.worker.inspect_and_open_image(
                prompt.info.path,
                self.policy,
                prompt.intent,
                true,
            );
        }
        if close {
            self.large_image_prompt = None;
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context, now: f64) {
        let Some(toast) = self.toast.clone() else {
            return;
        };
        // Информационные уведомления скрываются через 5 секунд, ошибки остаются до закрытия.
        if !toast.is_error && now - toast.created_at > 5.0 {
            self.toast = None;
            return;
        }
        let accent = if toast.is_error { DANGER } else { ACCENT_TEAL };
        egui::Area::new(egui::Id::unique("nexorashot_toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -40.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(26, 31, 42))
                    .stroke(Stroke::new(1.2, accent))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&toast.text)
                                    .size(12.5)
                                    .color(if toast.is_error { DANGER } else { TEXT_PRIMARY }),
                            );
                            if ui.small_button("Закрыть").clicked() {
                                self.toast = None;
                            }
                        });
                    });
            });
    }
}

impl eframe::App for NexoraShotApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);

        // Завершаем отложенный жест (например, выбор цвета), когда пользователь отпускает кнопку мыши.
        if self.history.has_pending_gesture()
            && self.layer_drag.is_none()
            && ctx.input(|i| i.pointer.any_released())
            && !ctx.egui_is_using_pointer()
        {
            self.history.commit_gesture(&self.project);
            self.schedule_recovery_snapshot();
        }

        // Перехват закрытия окна для предупреждения о несохранённых изменениях.
        if ctx.input(|i| i.viewport().close_requested()) && !self.force_close_now {
            self.history.commit_gesture(&self.project);
            if self.screen == Screen::Editor && self.is_dirty_or_pending() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.pending_dirty_action = Some(PendingDirtyAction::CloseApp);
            } else {
                remove_recovery_snapshot(&self.project.id);
            }
        }

        self.process_worker_events(&ctx, now);
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);

        // Периодическое автосохранение для восстановления после сбоя (не чаще раза в 15 секунд).
        if self.screen == Screen::Editor
            && self.recovery_dirty
            && self.is_dirty_or_pending()
            && now - self.last_recovery_save_time >= 15.0
        {
            self.recovery_dirty = false;
            self.last_recovery_save_time = now;
            let ids = self.project.referenced_asset_ids();
            let snap_assets = self.assets.snapshot_for_ids(&ids);
            self.worker
                .save_recovery_async(self.project.clone(), snap_assets);
        }

        self.maybe_kick_preview_render();

        match self.screen {
            Screen::Start => {
                egui::CentralPanel::no_frame()
                    .frame(egui::Frame::new().fill(BG_APP))
                    .show(ui, |ui| {
                        draw_start_screen(self, ui);
                        if self.is_file_hovered {
                            let rect = ui.max_rect();
                            let p = ui.painter();
                            p.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(150));
                            p.rect_stroke(
                                rect.shrink(18.0),
                                CornerRadius::same(14),
                                Stroke::new(2.5, ACCENT_TEAL),
                                egui::StrokeKind::Inside,
                            );
                            p.text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "Отпустите PNG, JPEG, WebP или .nxshot, чтобы открыть",
                                FontId::proportional(20.0),
                                TEXT_PRIMARY,
                            );
                        }
                    });
            }
            Screen::Editor => {
                draw_top_bar(self, ui);
                draw_status_bar(self, ui);
                draw_left_toolbar(self, ui);
                draw_right_panel(self, ui);
                egui::CentralPanel::no_frame()
                    .frame(egui::Frame::new().fill(theme::BG_CANVAS_VIEWPORT))
                    .show(ui, |ui| {
                        draw_canvas_viewport(self, ui);
                    });
            }
        }

        self.draw_modals(&ctx, now);
        self.draw_toast(&ctx, now);

        if self.worker.active_tasks > 0 || self.preview_in_flight {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

fn decode_logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(LOGO_PNG_BYTES).ok()?.to_rgba8();
    let ci = ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    );
    Some(ctx.load_texture("nexorashot_logo", ci, TextureOptions::LINEAR))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "nexorashot-project".to_string()
    } else {
        trimmed.to_string()
    }
}

