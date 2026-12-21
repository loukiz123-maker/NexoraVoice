use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    EspeakNg,
    Piper,
    RhVoice,
}

impl EngineKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::EspeakNg => "espeak-ng",
            Self::Piper => "Piper (нейросетевой)",
            Self::RhVoice => "RHVoice",
        }
    }

    pub fn license_summary(self) -> &'static str {
        match self {
            Self::EspeakNg => "GPL-3.0 (движок и встроенные голоса)",
            Self::Piper => {
                "GPL-3.0-or-later (движок piper1-gpl); лицензия каждого голоса зависит от MODEL_CARD и цепочки обучающих датасетов"
            }
            Self::RhVoice => "GPL-2.0 (движок RHVoice); лицензии голосов зависят от их пакетов",
        }
    }

    pub fn install_hint_cachyos(self) -> &'static str {
        match self {
            Self::EspeakNg => "На Arch Linux / CachyOS: sudo pacman -S espeak-ng",
            Self::Piper => {
                "Установите piper-tts (OHF-Voice/piper1-gpl) и локальные модели .onnx + .onnx.json в ~/.local/share/piper/voices (либо используйте встроенный загрузчик по кнопке «Скачать модели Piper...»)."
            }
            Self::RhVoice => {
                "Установите RHVoice-test и русские голосовые пакеты в /usr/share/RHVoice/voices или ~/.local/share/RHVoice/voices (например, из AUR). Важно: казахского языка (kk) в RHVoice нет."
            }
        }
    }

    pub fn supports_pitch(self) -> bool {
        matches!(self, Self::EspeakNg | Self::Piper | Self::RhVoice)
    }

    pub fn uses_dsp_pitch(self) -> bool {
        matches!(self, Self::Piper)
    }

    pub fn quality_note_ru(self) -> &'static str {
        match self {
            Self::EspeakNg => {
                "Формантный синтез: очень лёгкий и быстрый, полностью офлайн, но звучит механически (не как живой диктор). Подходит для черновой озвучки и проверки таймингов."
            }
            Self::Piper => {
                "Локальный нейросетевой синтез (ONNX): звучание зависит от конкретной установленной модели. Высота тона регулируется локальным DSP-сдвигом (±6 полутонов)."
            }
            Self::RhVoice => {
                "Локальный синтез речи RHVoice (GPL-2.0): есть русские голоса, но отсутствует казахский язык (kk)."
            }
        }
    }
}

/// Преобразует значение ползунка высоты тона (`0..=99`, нейтральное `50`) в полутоны (`-6.0..=+5.88`).
pub fn pitch_to_semitones(pitch: u8) -> f32 {
    let clamped = pitch.clamp(0, 99) as f32;
    (clamped - 50.0) / 50.0 * 6.0
}

#[derive(Debug, Clone)]
pub struct EngineInfo {
    pub kind: EngineKind,
    pub installed: bool,
    pub version: Option<String>,
    pub command_display: Option<String>,
    /// Все поддерживаемые движки работают строго локально без обращения к сети.
    pub local_only: bool,
    pub voice_count: usize,
    pub status_note: String,
    pub license: &'static str,
    pub install_hint: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceInfo {
    /// Уникальный стабильный идентификатор (например, `espeak-ng:ru` или `piper:/path/to/model.onnx#0`).
    pub id: String,
    pub engine: EngineKind,
    /// Короткий нормализованный код языка (`ru`, `kk`, `en`, ...).
    pub lang_short: String,
    /// Полный код языка/региона из движка (`ru`, `ru-LV`, `kk`, `ru_RU`, `kk_KZ`, ...).
    pub lang_code: String,
    pub display_name: String,
    /// Значение, передаваемое движку (`-v` для espeak-ng, имя модели для Piper).
    pub engine_voice_arg: String,
    pub gender_age: Option<String>,
    pub quality_label: String,
    pub sample_rate_hint: Option<u32>,
    pub model_path: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
    pub speaker_id: Option<u32>,
    pub base_length_scale: Option<f32>,
    pub license_note: String,
    pub status_note: Option<String>,
}

impl VoiceInfo {
    pub fn list_label(&self) -> String {
        let lang = language_label_ru(&self.lang_short);
        format!("{} — {} ({})", self.display_name, lang, self.lang_code)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetSampleRate {
    #[default]
    Native,
    Hz44100,
    Hz48000,
}

impl TargetSampleRate {
    pub fn as_opt_hz(self) -> Option<u32> {
        match self {
            Self::Native => None,
            Self::Hz44100 => Some(44100),
            Self::Hz48000 => Some(48000),
        }
    }

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Native => "Исходная частота движка",
            Self::Hz44100 => "44 100 Гц (аудио)",
            Self::Hz48000 => "48 000 Гц (видео / NexoraStudio)",
        }
    }

    pub fn all() -> [Self; 3] {
        [Self::Native, Self::Hz44100, Self::Hz48000]
    }
}

#[derive(Debug, Clone)]
pub struct SynthesisRequest {
    pub text: String,
    pub voice: VoiceInfo,
    /// Множитель скорости (`0.5`..=`2.0`, по умолчанию `1.0`).
    pub speed: f32,
    /// Множитель громкости (`0.0`..=`2.0`, по умолчанию `1.0`).
    pub volume: f32,
    /// Высота тона для `espeak-ng` (`0`..=`99`, по умолчанию `50`).
    pub pitch: u8,
    /// Нормализовать пиковый уровень до −1.0 dBFS перед применением громкости.
    pub normalize_peak: bool,
    /// Целевая частота дискретизации выходного WAV.
    pub target_sample_rate: TargetSampleRate,
}

impl SynthesisRequest {
    pub fn clamped_speed(&self) -> f32 {
        self.speed.clamp(0.5, 2.0)
    }

    pub fn clamped_volume(&self) -> f32 {
        self.volume.clamp(0.0, 2.0)
    }

    pub fn clamped_pitch(&self) -> u8 {
        self.pitch.clamp(0, 99)
    }
}

#[derive(Debug, Clone)]
pub struct AudioStats {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub frames: u64,
    pub duration_secs: f32,
    pub file_bytes: usize,
    pub peak_abs: f32,
    pub peak_dbfs: f32,
    pub clipped_samples: u64,
    /// Нормализованные столбцы (0.0..=1.0) для отрисовки формы волны.
    pub waveform: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct SynthesizedAudio {
    pub wav_bytes: Vec<u8>,
    pub stats: AudioStats,
    pub voice_id: String,
    pub voice_label: String,
    pub engine: EngineKind,
    /// Необработанные декодированные сэмплы для мгновенного пересчёта громкости,
    /// нормализации и частоты дискретизации без повторного запуска движка TTS.
    pub raw_decoded: crate::wav::DecodedWav,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageFilter {
    All,
    Russian,
    Kazakh,
    English,
    Other(String),
}

impl LanguageFilter {
    pub fn label_ru(&self) -> String {
        match self {
            Self::All => "Все".to_string(),
            Self::Russian => "Русский (ru)".to_string(),
            Self::Kazakh => "Казахский (kk)".to_string(),
            Self::English => "Английский (en)".to_string(),
            Self::Other(code) => format!("{} ({code})", language_label_ru(code)),
        }
    }

    pub fn matches(&self, lang_short: &str) -> bool {
        match self {
            Self::All => true,
            Self::Russian => lang_short == "ru",
            Self::Kazakh => lang_short == "kk",
            Self::English => lang_short == "en",
            Self::Other(code) => lang_short == code.as_str(),
        }
    }
}

pub fn normalize_lang_short(code: &str) -> String {
    let lower = code.trim().to_ascii_lowercase();
    let head = lower
        .split(['-', '_', '.'])
        .next()
        .unwrap_or("")
        .to_string();
    match head.as_str() {
        "rus" => "ru".to_string(),
        "kaz" => "kk".to_string(),
        "eng" => "en".to_string(),
        other => other.to_string(),
    }
}

pub fn language_label_ru(short: &str) -> &'static str {
    match short {
        "ru" => "Русский",
        "kk" => "Казахский",
        "en" => "Английский",
        "uk" => "Украинский",
        "be" => "Белорусский",
        "ky" => "Киргизский",
        "uz" => "Узбекский",
        "tt" => "Татарский",
        "ba" => "Башкирский",
        "az" => "Азербайджанский",
        "tr" => "Турецкий",
        "de" => "Немецкий",
        "fr" => "Французский",
        "es" => "Испанский",
        "it" => "Итальянский",
        "pl" => "Польский",
        "cs" => "Чешский",
        "zh" => "Китайский",
        "ja" => "Японский",
        "ko" => "Корейский",
        _ => "Другой язык",
    }
}

/// Грубая оценка длительности озвучки для подсказки пользователю (до синтеза).
pub fn estimate_duration_secs(text: &str, speed: f32) -> f32 {
    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
    if chars == 0 {
        return 0.0;
    }
    let s = speed.clamp(0.5, 2.0);
    // Средняя скорость речи ~13 символов без пробелов в секунду при 1.0x.
    (chars as f32 / 13.0) / s
}

pub fn sanitize_audio_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "nexoravoice-audio".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

pub fn format_bytes_ru(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.2} МБ", b / MB)
    } else if b >= KB {
        format!("{:.1} КБ", b / KB)
    } else {
        format!("{bytes} Б")
    }
}

pub fn format_duration_ru(secs: f32) -> String {
    if secs < 60.0 {
        format!("{secs:.1} с")
    } else {
        let total = secs.round() as u64;
        format!("{}:{:02}", total / 60, total % 60)
    }
}
