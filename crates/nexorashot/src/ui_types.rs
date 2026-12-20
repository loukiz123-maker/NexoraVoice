use eframe::egui;
use nexorashot_core::{CanvasPreset, ExportFormat, ExportSummary, ImageInspectInfo, Rgba8};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Start,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pan,
    Crop,
    Text,
    Rect,
    RoundedRect,
    Ellipse,
    Line,
    Arrow,
}

impl Tool {
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Select => "Выбор",
            Self::Pan => "Рука",
            Self::Crop => "Обрезка",
            Self::Text => "Текст",
            Self::Rect => "Прямоуг.",
            Self::RoundedRect => "Скруглён.",
            Self::Ellipse => "Эллипс",
            Self::Line => "Линия",
            Self::Arrow => "Стрелка",
        }
    }

    pub fn shortcut_hint(self) -> &'static str {
        match self {
            Self::Select => "V",
            Self::Pan => "H",
            Self::Crop => "C",
            Self::Text => "T",
            Self::Rect => "R",
            Self::RoundedRect => "U",
            Self::Ellipse => "O",
            Self::Line => "L",
            Self::Arrow => "A",
        }
    }

    pub fn is_shape_creator(self) -> bool {
        matches!(
            self,
            Self::Rect | Self::RoundedRect | Self::Ellipse | Self::Line | Self::Arrow
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropTarget {
    Canvas,
    SelectedImage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragHandle {
    Move,
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    LineStart,
    LineEnd,
}

#[derive(Debug, Clone)]
pub struct ActiveLayerDrag {
    pub layer_id: String,
    pub handle: DragHandle,
    pub start_canvas: egui::Pos2,
    pub start_x: f32,
    pub start_y: f32,
    pub start_w: f32,
    pub start_h: f32,
    pub start_line_a: Option<[f32; 2]>,
    pub start_line_b: Option<[f32; 2]>,
    pub keep_aspect: bool,
}

#[derive(Debug, Clone)]
pub struct ActiveCropDrag {
    pub handle: DragHandle,
    pub start_canvas: egui::Pos2,
    pub start_rect: [f32; 4], // x, y, w, h
}

#[derive(Debug, Clone)]
pub struct ActiveCreateDrag {
    pub tool: Tool,
    pub start_canvas: egui::Pos2,
    pub current_canvas: egui::Pos2,
}

#[derive(Debug, Clone)]
pub struct NewProjectDialog {
    pub name: String,
    pub preset: CanvasPreset,
    pub width_text: String,
    pub height_text: String,
    pub transparent_bg: bool,
    pub bg_color: Rgba8,
    pub error: Option<String>,
}

impl Default for NewProjectDialog {
    fn default() -> Self {
        Self {
            name: "Новое превью".to_string(),
            preset: CanvasPreset::VideoCoverHd,
            width_text: "1280".to_string(),
            height_text: "720".to_string(),
            transparent_bg: false,
            bg_color: Rgba8::rgb(19, 23, 33),
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResizeCanvasDialog {
    pub width_text: String,
    pub height_text: String,
    pub keep_aspect: bool,
    pub aspect_ratio: f32,
    pub scale_layers: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExportDialog {
    pub format: ExportFormat,
    pub jpeg_quality: u8,
    pub last_summary: Option<ExportSummary>,
    pub last_error: Option<String>,
}

impl ExportDialog {
    pub fn new(default_quality: u8) -> Self {
        Self {
            format: ExportFormat::Png,
            jpeg_quality: default_quality.clamp(1, 100),
            last_summary: None,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum PendingDirtyAction {
    CloseApp,
    GoToStart,
    OpenNewDialog,
    OpenImageDialog,
    OpenProjectDialog,
    OpenSpecificPath(PathBuf),
}

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub text: String,
    pub is_error: bool,
    pub created_at: f64,
}

#[derive(Debug, Clone)]
pub struct LargeImagePrompt {
    pub info: ImageInspectInfo,
    pub intent: crate::worker::OpenIntent,
}
