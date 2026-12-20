use crate::error::{CoreError, CoreResult};
use crate::model::{CropRect, ImageAdjustments};
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// Политика ограничений памяти и кэшей для защиты от зависаний и нехватки ОЗУ.
#[derive(Debug, Clone, Copy)]
pub struct MemoryPolicy {
    /// Предупреждать пользователя, если несжатый размер изображения превышает этот порог (байт).
    pub warn_image_bytes: u64,
    /// Жёсткий верхний предел на одно декодированное изображение (байт).
    pub max_image_bytes: u64,
    /// Максимальная ширина или высота исходного изображения (пикселей).
    pub max_dimension: u32,
    /// Максимальный бюджет кэша обработанных слоёв (байт).
    pub render_cache_bytes: u64,
    /// Оценочная доступная оперативная память в момент проверки (байт).
    pub detected_available_ram_bytes: Option<u64>,
}

impl Default for MemoryPolicy {
    fn default() -> Self {
        Self::detect(256)
    }
}

impl MemoryPolicy {
    /// Создаёт политику с учётом доступной ОЗУ системы (`/proc/meminfo` на Linux).
    pub fn detect(cache_budget_mb: u64) -> Self {
        let avail = read_available_ram_bytes();
        let default_max_mb: u64 = match avail {
            Some(bytes) => {
                let mb = bytes / (1024 * 1024);
                (mb / 3).clamp(128, 768)
            }
            None => 512,
        };
        let warn_mb = (default_max_mb / 3).clamp(64, 192);
        let safe_cache_mb = match avail {
            Some(bytes) => {
                let mb = bytes / (1024 * 1024);
                cache_budget_mb.min((mb / 6).max(64)).clamp(32, 1024)
            }
            None => cache_budget_mb.clamp(32, 512),
        };
        Self {
            warn_image_bytes: warn_mb * 1024 * 1024,
            max_image_bytes: default_max_mb * 1024 * 1024,
            max_dimension: 16384,
            render_cache_bytes: safe_cache_mb * 1024 * 1024,
            detected_available_ram_bytes: avail,
        }
    }

    pub fn estimate_rgba_bytes(width: u32, height: u32) -> u64 {
        (width as u64)
            .saturating_mul(height as u64)
            .saturating_mul(4)
    }

    /// Проверяет, помещается ли изображение в жёсткие лимиты.
    pub fn validate_dimensions(&self, width: u32, height: u32) -> CoreResult<()> {
        if width == 0 || height == 0 {
            return Err(CoreError::InvalidDimensions {
                width,
                height,
                reason: "ширина и высота должны быть больше нуля".to_string(),
            });
        }
        if width > self.max_dimension || height > self.max_dimension {
            return Err(CoreError::InvalidDimensions {
                width,
                height,
                reason: format!("размер превышает максимум {} пкс по стороне", self.max_dimension),
            });
        }
        let est = Self::estimate_rgba_bytes(width, height);
        if est > self.max_image_bytes {
            return Err(CoreError::ImageTooLarge {
                width,
                height,
                estimated_mb: est.div_ceil(1024 * 1024),
                limit_mb: self.max_image_bytes / (1024 * 1024),
            });
        }
        Ok(())
    }

    /// Возвращает `true`, если изображение проходит жёсткий лимит, но требует предупреждения.
    pub fn should_warn_dimensions(&self, width: u32, height: u32) -> bool {
        let est = Self::estimate_rgba_bytes(width, height);
        est > self.warn_image_bytes
    }
}

/// Читает `MemAvailable` из `/proc/meminfo` (Linux).
pub fn read_available_ram_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemAvailable:") {
                let kb_str = rest.split_whitespace().next()?;
                let kb: u64 = kb_str.parse().ok()?;
                return Some(kb.saturating_mul(1024));
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Хранилище неизменяемых исходных растров (`Arc<RgbaImage>`).
/// Позволяет хранить историю отмены/повтора без копирования пикселей.
#[derive(Debug, Clone, Default)]
pub struct AssetStore {
    images: HashMap<String, Arc<RgbaImage>>,
}

impl AssetStore {
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
        }
    }

    pub fn insert_new(&mut self, image: RgbaImage) -> String {
        let id = Uuid::new_v4().to_string();
        self.images.insert(id.clone(), Arc::new(image));
        id
    }

    pub fn insert_with_id(&mut self, id: String, image: RgbaImage) {
        self.images.insert(id, Arc::new(image));
    }

    pub fn get(&self, id: &str) -> Option<Arc<RgbaImage>> {
        self.images.get(id).cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.images.contains_key(id)
    }

    pub fn remove(&mut self, id: &str) -> Option<Arc<RgbaImage>> {
        self.images.remove(id)
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    pub fn ids(&self) -> Vec<String> {
        self.images.keys().cloned().collect()
    }

    /// Создаёт лёгкий снимок (только Arc-указатели) для фонового потока сохранения/экспорта.
    pub fn snapshot_for_ids(&self, ids: &[String]) -> AssetStore {
        let mut out = AssetStore::new();
        for id in ids {
            if let Some(img) = self.images.get(id) {
                out.images.insert(id.clone(), Arc::clone(img));
            }
        }
        out
    }

    /// Общий объём несжатых пикселей в хранилище (байт).
    pub fn total_bytes(&self) -> u64 {
        self.images
            .values()
            .map(|img| MemoryPolicy::estimate_rgba_bytes(img.width(), img.height()))
            .sum()
    }

    /// Удаляет ресурсы, не используемые переданным списком ID (при закрытии/очистке).
    pub fn retain_ids(&mut self, keep_ids: &[String]) {
        self.images.retain(|id, _| keep_ids.iter().any(|k| k == id));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LayerCacheKey {
    pub asset_id: String,
    pub crop: CropRect,
    pub rotation_quarters: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    pub adjustments: (i32, i32, i32),
    pub target_w: u32,
    pub target_h: u32,
}

impl LayerCacheKey {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        asset_id: String,
        crop: CropRect,
        rotation_quarters: u8,
        flip_h: bool,
        flip_v: bool,
        adjustments: ImageAdjustments,
        target_w: u32,
        target_h: u32,
    ) -> Self {
        Self {
            asset_id,
            crop,
            rotation_quarters: rotation_quarters % 4,
            flip_h,
            flip_v,
            adjustments: adjustments.cache_key(),
            target_w: target_w.max(1),
            target_h: target_h.max(1),
        }
    }
}

struct CacheEntry {
    image: Arc<RgbaImage>,
    bytes: u64,
    last_used: u64,
}

/// Ограниченный LRU-кэш обработанных растровых слоёв.
pub struct RenderCache {
    entries: HashMap<LayerCacheKey, CacheEntry>,
    max_bytes: u64,
    current_bytes: u64,
    tick: u64,
}

impl RenderCache {
    pub fn new(max_bytes: u64) -> Self {
        Self {
            entries: HashMap::new(),
            max_bytes: max_bytes.max(16 * 1024 * 1024),
            current_bytes: 0,
            tick: 0,
        }
    }

    pub fn set_budget(&mut self, max_bytes: u64) {
        self.max_bytes = max_bytes.max(16 * 1024 * 1024);
        self.evict_if_needed();
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn current_bytes(&self) -> u64 {
        self.current_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current_bytes = 0;
    }

    pub fn get(&mut self, key: &LayerCacheKey) -> Option<Arc<RgbaImage>> {
        self.tick = self.tick.wrapping_add(1);
        let entry = self.entries.get_mut(key)?;
        entry.last_used = self.tick;
        Some(Arc::clone(&entry.image))
    }

    pub fn insert(&mut self, key: LayerCacheKey, image: Arc<RgbaImage>) {
        let bytes = MemoryPolicy::estimate_rgba_bytes(image.width(), image.height());
        if bytes > self.max_bytes {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(old.bytes);
        }
        self.tick = self.tick.wrapping_add(1);
        self.current_bytes = self.current_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CacheEntry {
                image,
                bytes,
                last_used: self.tick,
            },
        );
        self.evict_if_needed();
    }

    fn evict_if_needed(&mut self) {
        while self.current_bytes > self.max_bytes && !self.entries.is_empty() {
            let lru_key = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone());
            if let Some(key) = lru_key {
                if let Some(removed) = self.entries.remove(&key) {
                    self.current_bytes = self.current_bytes.saturating_sub(removed.bytes);
                }
            } else {
                break;
            }
        }
    }
}
