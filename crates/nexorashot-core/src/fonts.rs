use ab_glyph::FontArc;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use ttf_parser::{name_id, Face};

pub const EMBEDDED_DEJAVU_REGULAR: &[u8] =
    include_bytes!("../../../assets/fonts/DejaVuSans.ttf");
pub const EMBEDDED_DEJAVU_BOLD: &[u8] =
    include_bytes!("../../../assets/fonts/DejaVuSans-Bold.ttf");
pub const DEFAULT_FONT_FAMILY: &str = "DejaVu Sans";

/// Контрольный набор кириллицы (русский) для проверки покрытия шрифта.
const RUSSIAN_SAMPLE: &str = "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдеёжзийклмнопрстуфхцчшщъыьэюя";

/// Контрольный набор специфических букв казахского алфавита.
const KAZAKH_SAMPLE: &str = "ӘәҒғҚқҢңӨөҰұҮүҺһІі";

#[derive(Debug, Clone)]
pub struct FontFamilyInfo {
    pub family: String,
    pub supports_russian: bool,
    pub supports_kazakh: bool,
    pub has_bold: bool,
    pub is_embedded: bool,
    pub regular_path: Option<PathBuf>,
    pub bold_path: Option<PathBuf>,
}

/// Реестр встроенных и системных шрифтов с проверкой поддержки русского и казахского языков.
pub struct FontRegistry {
    families: BTreeMap<String, FontFamilyInfo>,
    loaded_cache: HashMap<(String, bool), FontArc>,
    embedded_regular: FontArc,
    embedded_bold: FontArc,
    max_loaded_faces: usize,
}

impl FontRegistry {
    /// Создаёт реестр со встроенным DejaVu Sans (всегда поддерживает русский и казахский)
    /// и сканирует системные каталоги шрифтов Linux.
    pub fn with_system_fonts() -> Self {
        let mut reg = Self::embedded_only();
        reg.scan_system_fonts();
        reg
    }

    /// Создаёт реестр только со встроенными шрифтами (быстрый детерминированный режим для тестов).
    pub fn embedded_only() -> Self {
        let embedded_regular = FontArc::try_from_slice(EMBEDDED_DEJAVU_REGULAR)
            .expect("Встроенный DejaVuSans.ttf должен быть корректным шрифтом");
        let embedded_bold = FontArc::try_from_slice(EMBEDDED_DEJAVU_BOLD)
            .expect("Встроенный DejaVuSans-Bold.ttf должен быть корректным шрифтом");

        let mut families = BTreeMap::new();
        families.insert(
            DEFAULT_FONT_FAMILY.to_string(),
            FontFamilyInfo {
                family: DEFAULT_FONT_FAMILY.to_string(),
                supports_russian: true,
                supports_kazakh: true,
                has_bold: true,
                is_embedded: true,
                regular_path: None,
                bold_path: None,
            },
        );

        Self {
            families,
            loaded_cache: HashMap::new(),
            embedded_regular,
            embedded_bold,
            max_loaded_faces: 24,
        }
    }

    pub fn families(&self) -> Vec<FontFamilyInfo> {
        let mut list: Vec<FontFamilyInfo> = self.families.values().cloned().collect();
        // Сначала встроенный и шрифты с поддержкой русского и казахского, затем остальные по алфавиту.
        list.sort_by(|a, b| {
            let score = |info: &FontFamilyInfo| -> u8 {
                if info.is_embedded {
                    0
                } else if info.supports_russian && info.supports_kazakh {
                    1
                } else if info.supports_russian {
                    2
                } else {
                    3
                }
            };
            score(a)
                .cmp(&score(b))
                .then_with(|| a.family.to_lowercase().cmp(&b.family.to_lowercase()))
        });
        list
    }

    pub fn info(&self, family: &str) -> Option<&FontFamilyInfo> {
        self.families.get(family)
    }

    /// Проверяет, поддерживает ли выбранное семейство все буквы казахского алфавита.
    pub fn family_supports_kazakh(&self, family: &str) -> bool {
        self.families
            .get(family)
            .map(|f| f.supports_kazakh)
            .unwrap_or(true)
    }

    /// Возвращает загруженный шрифт для отрисовки.
    /// При отсутствии файла или сбое безопасно откатывается к встроенному DejaVu Sans.
    /// Второе значение кортежа равно `true`, если использовано настоящее жирное начертание.
    pub fn resolve(&mut self, family: &str, bold: bool) -> (FontArc, bool) {
        if family == DEFAULT_FONT_FAMILY || !self.families.contains_key(family) {
            return if bold {
                (self.embedded_bold.clone(), true)
            } else {
                (self.embedded_regular.clone(), false)
            };
        }

        let key = (family.to_string(), bold);
        if let Some(cached) = self.loaded_cache.get(&key) {
            let is_real_bold = bold
                && self
                    .families
                    .get(family)
                    .map(|i| i.bold_path.is_some())
                    .unwrap_or(false);
            return (cached.clone(), is_real_bold);
        }

        let (chosen_path, used_real_bold) = if let Some(info) = self.families.get(family) {
            if bold {
                if let Some(bp) = &info.bold_path {
                    (Some(bp.clone()), true)
                } else {
                    (info.regular_path.clone(), false)
                }
            } else {
                (info.regular_path.clone(), false)
            }
        } else {
            (None, false)
        };

        if let Some(path) = chosen_path {
            if let Ok(bytes) = std::fs::read(&path) {
                if bytes.len() <= 32 * 1024 * 1024 {
                    if let Ok(font) = FontArc::try_from_vec(bytes) {
                        if self.loaded_cache.len() >= self.max_loaded_faces {
                            self.loaded_cache.clear();
                        }
                        self.loaded_cache.insert(key, font.clone());
                        return (font, used_real_bold);
                    }
                }
            }
        }

        if bold {
            (self.embedded_bold.clone(), true)
        } else {
            (self.embedded_regular.clone(), false)
        }
    }

    /// Проверяет, содержит ли семейство нужные глифы (если шрифт неизвестен, проверяется fallback).
    pub fn fallback_font(&self, bold: bool) -> FontArc {
        if bold {
            self.embedded_bold.clone()
        } else {
            self.embedded_regular.clone()
        }
    }

    fn scan_system_fonts(&mut self) {
        let mut dirs: Vec<PathBuf> = vec![
            PathBuf::from("/usr/share/fonts"),
            PathBuf::from("/usr/local/share/fonts"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(home);
            dirs.push(h.join(".local/share/fonts"));
            dirs.push(h.join(".fonts"));
        }

        let mut font_files = Vec::new();
        for dir in dirs {
            collect_font_files(&dir, 0, &mut font_files, 600);
        }

        for path in font_files {
            // Ограничиваем чтение подозрительно огромных файлов шрифтов (например, > 24 МБ).
            let meta = match std::fs::metadata(&path) {
                Ok(m) if m.is_file() && m.len() <= 24 * 1024 * 1024 => m,
                _ => continue,
            };
            let _ = meta;
            let bytes = match std::fs::read(&path) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let face = match Face::parse(&bytes, 0) {
                Ok(f) => f,
                Err(_) => continue,
            };

            // Пропускаем курсивные/наклонные начертания при автовыборе базовой и жирной версий.
            if face.is_italic() || face.is_oblique() {
                continue;
            }

            let family = extract_family_name(&face);
            let Some(family) = family else { continue };
            if family.trim().is_empty() {
                continue;
            }

            let subfamily = extract_subfamily_name(&face)
                .unwrap_or_default()
                .to_lowercase();
            let weight = face.weight().to_number();
            let is_bold = face.is_bold()
                || weight >= 600
                || subfamily.contains("bold")
                || subfamily.contains("semibold");
            let is_regular = !is_bold
                && (weight == 400
                    || subfamily.is_empty()
                    || subfamily.contains("regular")
                    || subfamily.contains("book")
                    || subfamily.contains("normal"));

            if !is_bold && !is_regular {
                continue;
            }

            // Показываем только шрифты, которые хотя бы поддерживают русскую кириллицу
            // (или уже встроенный DejaVu Sans).
            let supports_russian = has_all_chars(&face, RUSSIAN_SAMPLE);
            if !supports_russian {
                continue;
            }
            let supports_kazakh = has_all_chars(&face, KAZAKH_SAMPLE);

            // Проверяем, что ab_glyph также успешно парсит этот файл.
            if FontArc::try_from_vec(bytes).is_err() {
                continue;
            }

            let entry = self
                .families
                .entry(family.clone())
                .or_insert_with(|| FontFamilyInfo {
                    family,
                    supports_russian,
                    supports_kazakh,
                    has_bold: false,
                    is_embedded: false,
                    regular_path: None,
                    bold_path: None,
                });

            if entry.is_embedded {
                continue;
            }

            entry.supports_russian |= supports_russian;
            entry.supports_kazakh |= supports_kazakh;

            if is_bold && entry.bold_path.is_none() {
                entry.bold_path = Some(path);
                entry.has_bold = true;
            } else if is_regular && entry.regular_path.is_none() {
                entry.regular_path = Some(path);
            }
        }

        // Убираем семейства без обычного начертания (кроме встроенного).
        self.families
            .retain(|_, info| info.is_embedded || info.regular_path.is_some());
    }
}

fn collect_font_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, limit: usize) {
    if depth > 6 || out.len() >= limit {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        if out.len() >= limit {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_font_files(&path, depth + 1, out, limit);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let lower = ext.to_ascii_lowercase();
            if lower == "ttf" || lower == "otf" {
                out.push(path);
            }
        }
    }
}

fn extract_family_name(face: &Face<'_>) -> Option<String> {
    let mut fallback = None;
    for name in face.names() {
        if !name.is_unicode() {
            continue;
        }
        if name.name_id == name_id::TYPOGRAPHIC_FAMILY {
            if let Some(s) = name.to_string() {
                if !s.trim().is_empty() {
                    return Some(s.trim().to_string());
                }
            }
        } else if name.name_id == name_id::FAMILY && fallback.is_none() {
            if let Some(s) = name.to_string() {
                if !s.trim().is_empty() {
                    fallback = Some(s.trim().to_string());
                }
            }
        }
    }
    fallback
}

fn extract_subfamily_name(face: &Face<'_>) -> Option<String> {
    for name in face.names() {
        if !name.is_unicode() {
            continue;
        }
        if name.name_id == name_id::TYPOGRAPHIC_SUBFAMILY || name.name_id == name_id::SUBFAMILY {
            if let Some(s) = name.to_string() {
                if !s.trim().is_empty() {
                    return Some(s.trim().to_string());
                }
            }
        }
    }
    None
}

fn has_all_chars(face: &Face<'_>, sample: &str) -> bool {
    sample.chars().all(|c| face.glyph_index(c).is_some())
}
