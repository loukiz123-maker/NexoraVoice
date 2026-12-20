use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const PROJECT_SCHEMA_VERSION: u32 = 1;
pub const MIN_CANVAS_DIM: u32 = 16;
pub const MAX_CANVAS_DIM: u32 = 8192;

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const ACCENT_BLUE: Self = Self {
        r: 108,
        g: 140,
        b: 255,
        a: 255,
    };
    pub const ACCENT_TEAL: Self = Self {
        r: 62,
        g: 201,
        b: 193,
        a: 255,
    };
    pub const ACCENT_CORAL: Self = Self {
        r: 255,
        g: 98,
        b: 98,
        a: 255,
    };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanvasBackground {
    Transparent,
    Solid(Rgba8),
}

impl Default for CanvasBackground {
    fn default() -> Self {
        Self::Solid(Rgba8::rgb(20, 24, 34))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasPreset {
    VideoCoverHd,
    VideoCoverFullHd,
    Square,
    Vertical,
    PortraitCard,
    Custom,
}

impl CanvasPreset {
    pub const ALL: &'static [CanvasPreset] = &[
        Self::VideoCoverHd,
        Self::VideoCoverFullHd,
        Self::Square,
        Self::Vertical,
        Self::PortraitCard,
        Self::Custom,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::VideoCoverHd => "Обложка видео (16:9)",
            Self::VideoCoverFullHd => "Обложка Full HD (16:9)",
            Self::Square => "Квадратное изображение (1:1)",
            Self::Vertical => "Вертикальное изображение (9:16)",
            Self::PortraitCard => "Карточка / пост (4:5)",
            Self::Custom => "Произвольный размер",
        }
    }

    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self {
            Self::VideoCoverHd => Some((1280, 720)),
            Self::VideoCoverFullHd => Some((1920, 1080)),
            Self::Square => Some((1080, 1080)),
            Self::Vertical => Some((1080, 1920)),
            Self::PortraitCard => Some((1080, 1350)),
            Self::Custom => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    pub fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width: width.max(1),
            height: height.max(1),
        }
    }

    pub fn clamped_to(self, max_w: u32, max_h: u32) -> Self {
        let mw = max_w.max(1);
        let mh = max_h.max(1);
        let x = self.x.min(mw - 1);
        let y = self.y.min(mh - 1);
        let width = self.width.max(1).min(mw - x);
        let height = self.height.max(1).min(mh - y);
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_full(self, natural_w: u32, natural_h: u32) -> bool {
        self.x == 0 && self.y == 0 && self.width == natural_w && self.height == natural_h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImageAdjustments {
    /// -100.0 ..= 100.0
    pub brightness: f32,
    /// -100.0 ..= 100.0
    pub contrast: f32,
    /// -100.0 ..= 100.0
    pub saturation: f32,
}

impl Default for ImageAdjustments {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
        }
    }
}

impl ImageAdjustments {
    pub fn is_neutral(self) -> bool {
        self.brightness.abs() < 0.01
            && self.contrast.abs() < 0.01
            && self.saturation.abs() < 0.01
    }

    pub fn clamped(self) -> Self {
        Self {
            brightness: self.brightness.clamp(-100.0, 100.0),
            contrast: self.contrast.clamp(-100.0, 100.0),
            saturation: self.saturation.clamp(-100.0, 100.0),
        }
    }

    /// Хэшируемый ключ коррекции с точностью до 0.1.
    pub fn cache_key(self) -> (i32, i32, i32) {
        (
            (self.brightness * 10.0).round() as i32,
            (self.contrast * 10.0).round() as i32,
            (self.saturation * 10.0).round() as i32,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageLayer {
    pub asset_id: String,
    pub natural_width: u32,
    pub natural_height: u32,
    pub crop: CropRect,
    /// Количество поворотов по часовой стрелке на 90° (0, 1, 2, 3).
    pub rotation_quarters: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    pub adjustments: ImageAdjustments,
}

impl ImageLayer {
    pub fn new(asset_id: String, natural_width: u32, natural_height: u32) -> Self {
        Self {
            asset_id,
            natural_width: natural_width.max(1),
            natural_height: natural_height.max(1),
            crop: CropRect::full(natural_width, natural_height),
            rotation_quarters: 0,
            flip_h: false,
            flip_v: false,
            adjustments: ImageAdjustments::default(),
        }
    }

    /// Размеры обрезанного и повёрнутого изображения без учёта масштабирования слоя.
    pub fn oriented_crop_dimensions(&self) -> (u32, u32) {
        let crop = self.crop.clamped_to(self.natural_width, self.natural_height);
        if self.rotation_quarters % 2 == 1 {
            (crop.height, crop.width)
        } else {
            (crop.width, crop.height)
        }
    }

    /// Пересчитывает обрезку из текущего ориентированного (повёрнутого/отражённого) вида
    /// обратно в координаты исходного растра без изменения исходных пикселей.
    pub fn apply_oriented_crop(&mut self, ox: u32, oy: u32, nw: u32, nh: u32) {
        let old_crop = self.crop.clamped_to(self.natural_width, self.natural_height);
        let (ow, oh) = if self.rotation_quarters % 2 == 1 {
            (old_crop.height, old_crop.width)
        } else {
            (old_crop.width, old_crop.height)
        };
        let mut rx = if self.flip_h {
            ow.saturating_sub(ox + nw)
        } else {
            ox
        };
        let mut ry = if self.flip_v {
            oh.saturating_sub(oy + nh)
        } else {
            oy
        };
        let mut rw = nw;
        let mut rh = nh;

        match self.rotation_quarters % 4 {
            1 => {
                let nx = ry;
                let ny = old_crop.height.saturating_sub(rx + rw);
                std::mem::swap(&mut rw, &mut rh);
                rx = nx;
                ry = ny;
            }
            2 => {
                rx = old_crop.width.saturating_sub(rx + rw);
                ry = old_crop.height.saturating_sub(ry + rh);
            }
            3 => {
                let nx = old_crop.width.saturating_sub(ry + rh);
                let ny = rx;
                std::mem::swap(&mut rw, &mut rh);
                rx = nx;
                ry = ny;
            }
            _ => {}
        }

        self.crop = CropRect {
            x: old_crop.x.saturating_add(rx),
            y: old_crop.y.saturating_add(ry),
            width: rw.max(1),
            height: rh.max(1),
        }
        .clamped_to(self.natural_width, self.natural_height);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Left => "Слева",
            Self::Center => "По центру",
            Self::Right => "Справа",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextLayer {
    pub text: String,
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub color: Rgba8,
    pub align: TextAlign,
    pub line_height: f32,
    pub outline_color: Rgba8,
    pub outline_width: f32,
    pub shadow_enabled: bool,
    pub shadow_color: Rgba8,
    pub shadow_offset: [f32; 2],
    pub background_color: Option<Rgba8>,
    pub background_padding: f32,
}

impl Default for TextLayer {
    fn default() -> Self {
        Self {
            text: "Заголовок".to_string(),
            font_family: "DejaVu Sans".to_string(),
            font_size: 72.0,
            bold: true,
            color: Rgba8::WHITE,
            align: TextAlign::Left,
            line_height: 1.2,
            outline_color: Rgba8::rgb(12, 15, 22),
            outline_width: 4.0,
            shadow_enabled: true,
            shadow_color: Rgba8::rgba(0, 0, 0, 170),
            shadow_offset: [4.0, 5.0],
            background_color: None,
            background_padding: 16.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ShapeKind {
    Rectangle,
    RoundedRectangle { radius: f32 },
    Ellipse,
    Line,
    Arrow,
}

impl ShapeKind {
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Rectangle => "Прямоугольник",
            Self::RoundedRectangle { .. } => "Скруглённый прямоугольник",
            Self::Ellipse => "Эллипс",
            Self::Line => "Линия",
            Self::Arrow => "Стрелка",
        }
    }

    pub fn is_linear(self) -> bool {
        matches!(self, Self::Line | Self::Arrow)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeLayer {
    pub kind: ShapeKind,
    pub fill_color: Option<Rgba8>,
    pub stroke_color: Option<Rgba8>,
    pub stroke_width: f32,
    /// Начальная точка линии/стрелки в локальных координатах слоя (0..width, 0..height).
    pub start: [f32; 2],
    /// Конечная точка линии/стрелки в локальных координатах слоя (0..width, 0..height).
    pub end: [f32; 2],
    pub arrow_head_size: f32,
}

impl ShapeLayer {
    pub fn rect(fill: Option<Rgba8>, stroke: Option<Rgba8>, stroke_width: f32) -> Self {
        Self {
            kind: ShapeKind::Rectangle,
            fill_color: fill,
            stroke_color: stroke,
            stroke_width,
            start: [0.0, 0.0],
            end: [240.0, 140.0],
            arrow_head_size: 28.0,
        }
    }

    pub fn rounded_rect(radius: f32, fill: Option<Rgba8>, stroke: Option<Rgba8>, stroke_width: f32) -> Self {
        Self {
            kind: ShapeKind::RoundedRectangle { radius },
            fill_color: fill,
            stroke_color: stroke,
            stroke_width,
            start: [0.0, 0.0],
            end: [260.0, 140.0],
            arrow_head_size: 28.0,
        }
    }

    pub fn ellipse(fill: Option<Rgba8>, stroke: Option<Rgba8>, stroke_width: f32) -> Self {
        Self {
            kind: ShapeKind::Ellipse,
            fill_color: fill,
            stroke_color: stroke,
            stroke_width,
            start: [0.0, 0.0],
            end: [200.0, 200.0],
            arrow_head_size: 28.0,
        }
    }

    pub fn line(color: Rgba8, stroke_width: f32, dx: f32, dy: f32) -> Self {
        Self {
            kind: ShapeKind::Line,
            fill_color: None,
            stroke_color: Some(color),
            stroke_width,
            start: [0.0, 0.0],
            end: [dx, dy],
            arrow_head_size: 28.0,
        }
    }

    pub fn arrow(color: Rgba8, stroke_width: f32, dx: f32, dy: f32) -> Self {
        Self {
            kind: ShapeKind::Arrow,
            fill_color: Some(color),
            stroke_color: Some(color),
            stroke_width,
            start: [0.0, 0.0],
            end: [dx, dy],
            arrow_head_size: (stroke_width * 3.8).clamp(16.0, 72.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LayerContent {
    Image(ImageLayer),
    Text(TextLayer),
    Shape(ShapeLayer),
}

impl LayerContent {
    pub fn type_label_ru(&self) -> &'static str {
        match self {
            Self::Image(_) => "Изображение",
            Self::Text(_) => "Текст",
            Self::Shape(s) => s.kind.label_ru(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    pub name: String,
    pub visible: bool,
    /// Прозрачность слоя: 0.0 ..= 1.0
    pub opacity: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub content: LayerContent,
}

impl Layer {
    pub fn new(name: impl Into<String>, x: f32, y: f32, width: f32, height: f32, content: LayerContent) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            visible: true,
            opacity: 1.0,
            x,
            y,
            width: width.max(1.0),
            height: height.max(1.0),
            content,
        }
    }

    pub fn duplicate(&self) -> Self {
        let mut copy = self.clone();
        copy.id = Uuid::new_v4().to_string();
        copy.name = format!("{} (копия)", self.name);
        copy.x += 24.0;
        copy.y += 24.0;
        copy
    }

    /// Проверяет, попадает ли точка холста (cx, cy) в видимый слой (с небольшим допуском для линий/стрелок).
    pub fn hit_test(&self, cx: f32, cy: f32) -> bool {
        if !self.visible {
            return false;
        }
        if let LayerContent::Shape(shape) = &self.content {
            if shape.kind.is_linear() {
                let ax = self.x + shape.start[0];
                let ay = self.y + shape.start[1];
                let bx = self.x + shape.end[0];
                let by = self.y + shape.end[1];
                let tol = (shape.stroke_width * 0.6).max(12.0);
                return distance_to_segment(cx, cy, ax, ay, bx, by) <= tol;
            }
        }
        cx >= self.x && cx <= self.x + self.width && cy >= self.y && cy <= self.y + self.height
    }

    /// Для линейных фигур возвращает абсолютные координаты начала и конца на холсте.
    pub fn linear_endpoints_canvas(&self) -> Option<([f32; 2], [f32; 2])> {
        if let LayerContent::Shape(shape) = &self.content {
            if shape.kind.is_linear() {
                return Some((
                    [self.x + shape.start[0], self.y + shape.start[1]],
                    [self.x + shape.end[0], self.y + shape.end[1]],
                ));
            }
        }
        None
    }

    /// Обновляет геометрию линейной фигуры из абсолютных точек холста (a, b),
    /// сохраняя компактный ограничивающий прямоугольник слоя.
    pub fn set_linear_endpoints_canvas(&mut self, a: [f32; 2], b: [f32; 2]) {
        if let LayerContent::Shape(shape) = &mut self.content {
            let pad = (shape.stroke_width + shape.arrow_head_size).max(24.0);
            let min_x = a[0].min(b[0]) - pad;
            let min_y = a[1].min(b[1]) - pad;
            let max_x = a[0].max(b[0]) + pad;
            let max_y = a[1].max(b[1]) + pad;
            self.x = min_x;
            self.y = min_y;
            self.width = (max_x - min_x).max(16.0);
            self.height = (max_y - min_y).max(16.0);
            shape.start = [a[0] - min_x, a[1] - min_y];
            shape.end = [b[0] - min_x, b[1] - min_y];
        }
    }

    /// Поворачивает слой изображения на ±90° с сохранением центра слоя.
    pub fn rotate_image_90(&mut self, clockwise: bool) {
        if let LayerContent::Image(img) = &mut self.content {
            let cx = self.x + self.width * 0.5;
            let cy = self.y + self.height * 0.5;
            img.rotation_quarters = if clockwise {
                (img.rotation_quarters + 1) % 4
            } else {
                (img.rotation_quarters + 3) % 4
            };
            std::mem::swap(&mut self.width, &mut self.height);
            self.x = cx - self.width * 0.5;
            self.y = cy - self.height * 0.5;
        }
    }
}

fn distance_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-4 {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0);
    let qx = ax + abx * t;
    let qy = ay + aby * t;
    ((px - qx).powi(2) + (py - qy).powi(2)).sqrt()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub background: CanvasBackground,
    /// Порядок слоёв снизу вверх: индекс 0 — самый нижний, последний — самый верхний.
    pub layers: Vec<Layer>,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    /// Ссылка на исходное изображение (информационная, исходный файл не перезаписывается).
    #[serde(default)]
    pub source_image_path: Option<PathBuf>,
}

impl Project {
    pub fn new(
        name: impl Into<String>,
        canvas_width: u32,
        canvas_height: u32,
        background: CanvasBackground,
    ) -> Self {
        let now = now_unix_secs();
        let trimmed = name.into();
        let safe_name = if trimmed.trim().is_empty() {
            "Без названия".to_string()
        } else {
            trimmed.trim().to_string()
        };
        Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            id: Uuid::new_v4().to_string(),
            name: safe_name,
            canvas_width: canvas_width.clamp(MIN_CANVAS_DIM, MAX_CANVAS_DIM),
            canvas_height: canvas_height.clamp(MIN_CANVAS_DIM, MAX_CANVAS_DIM),
            background,
            layers: Vec::new(),
            created_at_unix: now,
            updated_at_unix: now,
            source_image_path: None,
        }
    }

    pub fn from_image(
        name: impl Into<String>,
        asset_id: String,
        img_w: u32,
        img_h: u32,
        source_path: Option<PathBuf>,
    ) -> Self {
        let mut proj = Self::new(name, img_w, img_h, CanvasBackground::Transparent);
        proj.source_image_path = source_path;
        let layer = Layer::new(
            "Фоновое изображение",
            0.0,
            0.0,
            img_w as f32,
            img_h as f32,
            LayerContent::Image(ImageLayer::new(asset_id, img_w, img_h)),
        );
        proj.layers.push(layer);
        proj
    }

    pub fn touch(&mut self) {
        self.updated_at_unix = now_unix_secs();
    }

    pub fn layer(&self, id: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: &str) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn layer_index(&self, id: &str) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    pub fn add_layer(&mut self, layer: Layer) -> String {
        let id = layer.id.clone();
        self.layers.push(layer);
        self.touch();
        id
    }

    pub fn remove_layer(&mut self, id: &str) -> Option<Layer> {
        let idx = self.layer_index(id)?;
        let removed = self.layers.remove(idx);
        self.touch();
        Some(removed)
    }

    pub fn rename_layer(&mut self, id: &str, new_name: impl Into<String>) -> bool {
        let name = new_name.into();
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(layer) = self.layer_mut(id) {
            layer.name = trimmed.to_string();
            self.touch();
            return true;
        }
        false
    }

    pub fn move_layer_up(&mut self, id: &str) -> bool {
        if let Some(idx) = self.layer_index(id) {
            if idx + 1 < self.layers.len() {
                self.layers.swap(idx, idx + 1);
                self.touch();
                return true;
            }
        }
        false
    }

    pub fn move_layer_down(&mut self, id: &str) -> bool {
        if let Some(idx) = self.layer_index(id) {
            if idx > 0 {
                self.layers.swap(idx, idx - 1);
                self.touch();
                return true;
            }
        }
        false
    }

    pub fn move_layer_to(&mut self, id: &str, target_index: usize) -> bool {
        if let Some(idx) = self.layer_index(id) {
            let clamped = target_index.min(self.layers.len().saturating_sub(1));
            if idx != clamped {
                let item = self.layers.remove(idx);
                self.layers.insert(clamped, item);
                self.touch();
                return true;
            }
        }
        false
    }

    pub fn toggle_layer_visibility(&mut self, id: &str) -> Option<bool> {
        let layer = self.layer_mut(id)?;
        layer.visible = !layer.visible;
        let vis = layer.visible;
        self.touch();
        Some(vis)
    }

    /// Возвращает самый верхний видимый слой под точкой холста (cx, cy).
    pub fn pick_layer_at(&self, cx: f32, cy: f32) -> Option<String> {
        self.layers
            .iter()
            .rev()
            .find(|l| l.hit_test(cx, cy))
            .map(|l| l.id.clone())
    }

    /// Изменяет размер холста; при `scale_layers == true` масштабирует и сдвигает все слои.
    pub fn resize_canvas(&mut self, new_w: u32, new_h: u32, scale_layers: bool) {
        let nw = new_w.clamp(MIN_CANVAS_DIM, MAX_CANVAS_DIM);
        let nh = new_h.clamp(MIN_CANVAS_DIM, MAX_CANVAS_DIM);
        if scale_layers && self.canvas_width > 0 && self.canvas_height > 0 {
            let sx = nw as f32 / self.canvas_width as f32;
            let sy = nh as f32 / self.canvas_height as f32;
            let s_avg = (sx + sy) * 0.5;
            for layer in &mut self.layers {
                layer.x *= sx;
                layer.y *= sy;
                layer.width = (layer.width * sx).max(1.0);
                layer.height = (layer.height * sy).max(1.0);
                match &mut layer.content {
                    LayerContent::Text(t) => {
                        t.font_size = (t.font_size * s_avg).clamp(8.0, 600.0);
                        t.outline_width *= s_avg;
                        t.background_padding *= s_avg;
                        t.shadow_offset[0] *= sx;
                        t.shadow_offset[1] *= sy;
                    }
                    LayerContent::Shape(s) => {
                        s.stroke_width = (s.stroke_width * s_avg).max(0.5);
                        s.arrow_head_size = (s.arrow_head_size * s_avg).max(6.0);
                        s.start[0] *= sx;
                        s.start[1] *= sy;
                        s.end[0] *= sx;
                        s.end[1] *= sy;
                        if let ShapeKind::RoundedRectangle { radius } = &mut s.kind {
                            *radius *= s_avg;
                        }
                    }
                    LayerContent::Image(_) => {}
                }
            }
        }
        self.canvas_width = nw;
        self.canvas_height = nh;
        self.touch();
    }

    /// Обрезает холст по прямоугольнику (в пикселях текущего холста), сдвигая все слои.
    pub fn crop_canvas(&mut self, x: u32, y: u32, width: u32, height: u32) {
        let cx = x.min(self.canvas_width.saturating_sub(MIN_CANVAS_DIM));
        let cy = y.min(self.canvas_height.saturating_sub(MIN_CANVAS_DIM));
        let max_w = self.canvas_width.saturating_sub(cx).max(MIN_CANVAS_DIM);
        let max_h = self.canvas_height.saturating_sub(cy).max(MIN_CANVAS_DIM);
        let cw = width.clamp(MIN_CANVAS_DIM, max_w);
        let ch = height.clamp(MIN_CANVAS_DIM, max_h);
        for layer in &mut self.layers {
            layer.x -= cx as f32;
            layer.y -= cy as f32;
        }
        self.canvas_width = cw;
        self.canvas_height = ch;
        self.touch();
    }

    /// Поворачивает весь холст и все слои на 90° по или против часовой стрелки.
    pub fn rotate_canvas_90(&mut self, clockwise: bool) {
        let old_w = self.canvas_width as f32;
        let old_h = self.canvas_height as f32;
        for layer in &mut self.layers {
            if let Some((a, b)) = layer.linear_endpoints_canvas() {
                let na = rotate_point_90(a, old_w, old_h, clockwise);
                let nb = rotate_point_90(b, old_w, old_h, clockwise);
                layer.set_linear_endpoints_canvas(na, nb);
                continue;
            }
            let (nx, ny) = if clockwise {
                (old_h - (layer.y + layer.height), layer.x)
            } else {
                (layer.y, old_w - (layer.x + layer.width))
            };
            std::mem::swap(&mut layer.width, &mut layer.height);
            layer.x = nx;
            layer.y = ny;
            if let LayerContent::Image(img) = &mut layer.content {
                img.rotation_quarters = if clockwise {
                    (img.rotation_quarters + 1) % 4
                } else {
                    (img.rotation_quarters + 3) % 4
                };
            }
        }
        std::mem::swap(&mut self.canvas_width, &mut self.canvas_height);
        self.touch();
    }

    /// Выравнивает слой по центру холста по горизонтали.
    pub fn center_layer_horizontally(&mut self, id: &str) -> bool {
        let cw = self.canvas_width as f32;
        if let Some(layer) = self.layer_mut(id) {
            if let Some((a, b)) = layer.linear_endpoints_canvas() {
                let mid_x = (a[0] + b[0]) * 0.5;
                let dx = cw * 0.5 - mid_x;
                layer.set_linear_endpoints_canvas([a[0] + dx, a[1]], [b[0] + dx, b[1]]);
            } else {
                layer.x = ((cw - layer.width) * 0.5).round();
            }
            self.touch();
            return true;
        }
        false
    }

    /// Выравнивает слой по центру холста по вертикали.
    pub fn center_layer_vertically(&mut self, id: &str) -> bool {
        let ch = self.canvas_height as f32;
        if let Some(layer) = self.layer_mut(id) {
            if let Some((a, b)) = layer.linear_endpoints_canvas() {
                let mid_y = (a[1] + b[1]) * 0.5;
                let dy = ch * 0.5 - mid_y;
                layer.set_linear_endpoints_canvas([a[0], a[1] + dy], [b[0], b[1] + dy]);
            } else {
                layer.y = ((ch - layer.height) * 0.5).round();
            }
            self.touch();
            return true;
        }
        false
    }

    /// Вписывает слой в границы холста с сохранением пропорций и центрированием.
    pub fn fit_layer_to_canvas(&mut self, id: &str) -> bool {
        let cw = self.canvas_width as f32;
        let ch = self.canvas_height as f32;
        if let Some(layer) = self.layer_mut(id) {
            if matches!(layer.content, LayerContent::Shape(ref s) if s.kind.is_linear()) {
                return false;
            }
            let (nat_w, nat_h) = match &layer.content {
                LayerContent::Image(img) => {
                    let (ow, oh) = img.oriented_crop_dimensions();
                    (ow.max(1) as f32, oh.max(1) as f32)
                }
                _ => (layer.width.max(1.0), layer.height.max(1.0)),
            };
            let scale = (cw / nat_w).min(ch / nat_h);
            layer.width = (nat_w * scale).round().max(16.0);
            layer.height = (nat_h * scale).round().max(16.0);
            layer.x = ((cw - layer.width) * 0.5).round();
            layer.y = ((ch - layer.height) * 0.5).round();
            self.touch();
            return true;
        }
        false
    }

    /// Множество всех asset_id, используемых в текущем проекте.
    pub fn referenced_asset_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for layer in &self.layers {
            if let LayerContent::Image(img) = &layer.content {
                if !ids.contains(&img.asset_id) {
                    ids.push(img.asset_id.clone());
                }
            }
        }
        ids
    }
}

fn rotate_point_90(p: [f32; 2], old_w: f32, old_h: f32, clockwise: bool) -> [f32; 2] {
    if clockwise {
        [old_h - p[1], p[0]]
    } else {
        [p[1], old_w - p[0]]
    }
}
