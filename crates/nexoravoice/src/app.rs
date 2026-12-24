use crate::theme::{
    self, ACCENT, ACCENT_BG, ACCENT_EMERALD, BG_PANEL, BG_SURFACE, BG_SURFACE_HOVER, BORDER_SUBTLE,
    DANGER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use crate::worker::{AfterSynthesis, WorkerEvent, WorkerPool};
use eframe::egui::{
    self, Align, Color32, ColorImage, CornerRadius, FontFamily, FontId, Key, Layout, Margin, Pos2,
    Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use nexoravoice_core::{
    default_download_dir, detect_curl, estimate_duration_secs, format_bytes_ru, format_duration_ru,
    load_config, reprocess_audio, sanitize_audio_filename, save_config, start_playback_with,
    AppConfig, EngineInfo, EngineKind, LanguageFilter, OutputFormat, PlaybackHandle, PlayerInfo,
    PlayerKind, RemotePiperVoice, SynthesisRequest, SynthesizedAudio, TargetSampleRate, VoiceInfo,
};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const LOGO_PNG: &[u8] = include_bytes!("../../../assets/icons/nexoravoice-128.png");
const MAX_TEXT_FILE_BYTES: u64 = 2 * 1024 * 1024;
const SAMPLE_RU: &str =
    "Привет! Это локальная проверка озвучивания текста в NexoraVoice для NexoraStudio.";
const SAMPLE_KK: &str = "Сәлем! Бұл NexoraVoice бағдарламасында қазақ тілін жергілікті тексеру: Ә, Ғ, Қ, Ң, Ө, Ұ, Ү, Һ, І.";

/// Буквы казахского алфавита, которых нет в русском: по ним распознаётся казахский текст.
fn has_kazakh_letters(text: &str) -> bool {
    text.chars().any(|c| "әғқңөұүһіӘҒҚҢӨҰҮҺІ".contains(c))
}

pub struct NexoraVoiceApp {
    config: AppConfig,
    worker: WorkerPool,
    logo_texture: Option<TextureHandle>,

    engines: Vec<EngineInfo>,
    voices: Vec<VoiceInfo>,
    player: Option<PlayerInfo>,
    available_players: Vec<PlayerInfo>,
    preferred_player: Option<PlayerKind>,
    ffmpeg_installed: bool,
    discovery_done: bool,

    text: String,
    lang_filter: LanguageFilter,
    favorites_only: bool,
    voice_search: String,
    selected_voice_id: Option<String>,
    speed: f32,
    volume: f32,
    pitch: u8,
    normalize_peak: bool,
    target_sample_rate: TargetSampleRate,
    output_format: OutputFormat,

    /// Ключ базовых параметров синтеза (без громкости/нормализации/частоты,
    /// а для Piper — и без высоты тона, так как они мгновенно пересчитываются локально).
    last_synth_key: Option<SynthKey>,
    active_synth_key: Option<(u64, SynthKey)>,
    last_audio: Option<SynthesizedAudio>,
    last_saved_path: Option<PathBuf>,
    playback: Option<PlaybackHandle>,
    active_player_name: Option<String>,

    status_message: Option<(String, bool)>,
    /// Journal file of the most recent logged error, for the "Открыть журнал" action.
    journal_path: Option<PathBuf>,
    pending_overwrite: Option<(PathBuf, Vec<u8>, OutputFormat)>,
    show_info_modal: bool,
    show_downloader_modal: bool,
    dl_catalog: Vec<RemotePiperVoice>,
    dl_status: Option<(String, bool)>,
    dl_search: String,
    dl_only_ru_kk: bool,
    config_dirty: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct SynthKey {
    text: String,
    voice_id: String,
    speed_milli: i32,
    /// Для движков с нативным pitch (`espeak-ng`, `RHVoice`) хранит значение тона;
    /// для Piper (`uses_dsp_pitch`) равно `None`, так как тон меняется мгновенно локально.
    native_pitch: Option<u8>,
}

impl SynthKey {
    fn from_state(text: &str, voice: &VoiceInfo, speed: f32, pitch: u8) -> Self {
        Self {
            text: text.to_string(),
            voice_id: voice.id.clone(),
            speed_milli: (speed * 1000.0).round() as i32,
            native_pitch: if voice.engine.uses_dsp_pitch() {
                None
            } else {
                Some(pitch)
            },
        }
    }
}

impl NexoraVoiceApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_file: Option<PathBuf>) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        let config = load_config();
        let preferred_player = config
            .preferred_player
            .as_deref()
            .and_then(PlayerKind::from_id);
        let logo_texture = image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
            .ok()
            .map(|im| {
                let rgba = im.into_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let ci = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                cc.egui_ctx
                    .load_texture("nexoravoice_logo", ci, TextureOptions::LINEAR)
            });

        let mut worker = WorkerPool::new(cc.egui_ctx.clone());
        worker.discover_async(config.custom_piper_dirs.clone());

        let mut app = Self {
            speed: config.speed,
            volume: config.volume,
            pitch: config.pitch,
            normalize_peak: config.normalize_peak,
            target_sample_rate: config.target_sample_rate,
            output_format: config.output_format,
            selected_voice_id: config.last_voice_id.clone(),
            config,
            worker,
            logo_texture,
            engines: Vec::new(),
            voices: Vec::new(),
            player: None,
            available_players: Vec::new(),
            preferred_player,
            ffmpeg_installed: false,
            discovery_done: false,
            text: String::new(),
            lang_filter: LanguageFilter::All,
            favorites_only: false,
            voice_search: String::new(),
            last_synth_key: None,
            active_synth_key: None,
            last_audio: None,
            last_saved_path: None,
            playback: None,
            active_player_name: None,
            status_message: None,
            journal_path: None,
            pending_overwrite: None,
            show_info_modal: false,
            show_downloader_modal: false,
            dl_catalog: Vec::new(),
            dl_status: None,
            dl_search: String::new(),
            dl_only_ru_kk: true,
            config_dirty: false,
        };

        if let Some(path) = startup_file {
            app.load_text_file(&path);
        }
        app
    }

    /// Выбирает установленный голос языка `lang`, предпочитая Piper. Возвращает false, если голоса нет.
    fn select_voice_for_language(&mut self, lang: &str) -> bool {
        if self.current_voice().is_some_and(|v| v.lang_short == lang) {
            return true;
        }
        let pick = self
            .voices
            .iter()
            .find(|v| v.lang_short == lang && v.engine == EngineKind::Piper)
            .or_else(|| self.voices.iter().find(|v| v.lang_short == lang))
            .map(|v| v.id.clone());
        match pick {
            Some(id) => {
                self.selected_voice_id = Some(id);
                self.config_dirty = true;
                self.persist_config_if_dirty();
                true
            }
            None => false,
        }
    }

    /// Фильтр языка «Русский», «Казахский» или «Английский» сразу выбирает голос этого языка.
    /// Раньше фильтр менял только список, и текст читал прежний голос (часто русский).
    fn follow_language_filter(&mut self) {
        let lang = match &self.lang_filter {
            LanguageFilter::Russian => "ru",
            LanguageFilter::Kazakh => "kk",
            LanguageFilter::English => "en",
            _ => return,
        };
        if !self.select_voice_for_language(lang) {
            self.set_error(format!("Голос для языка «{lang}» не установлен."));
        }
    }

    /// Голос для озвучивания или сохранения текущего текста.
    /// Если в тексте казахские буквы, а выбран другой голос, переключает на казахский.
    /// Без казахского голоса возвращает None с ошибкой: текст не читается неверным голосом.
    fn voice_for_text(&mut self) -> Option<VoiceInfo> {
        let Some(voice) = self.current_voice().cloned() else {
            self.set_error("Сначала выберите доступный установленный голос.");
            return None;
        };
        if voice.lang_short == "kk" || !has_kazakh_letters(&self.text) {
            return Some(voice);
        }
        if self.select_voice_for_language("kk") {
            self.status_message = Some((
                "В тексте казахские буквы: выбран казахский голос.".to_string(),
                false,
            ));
            return self.current_voice().cloned();
        }
        self.set_error(
            "В тексте казахские буквы, но казахский голос не установлен. Установите голос kk или уберите казахские буквы.",
        );
        None
    }

    fn current_voice(&self) -> Option<&VoiceInfo> {
        let id = self.selected_voice_id.as_deref()?;
        self.voices.iter().find(|v| v.id == id)
    }

    fn is_busy(&self) -> bool {
        self.worker.busy_label().is_some()
    }

    fn is_playing(&mut self) -> bool {
        let finished = match &self.playback {
            Some(handle) => handle.is_finished(),
            None => return false,
        };
        if !finished {
            return true;
        }
        let failure = self.playback.take().and_then(|h| h.failure());
        self.active_player_name = None;
        if let Some(err) = failure {
            let text = self.describe_error(&err);
            self.set_error(text);
        }
        false
    }

    fn stop_all(&mut self) {
        self.worker.cancel_synthesis();
        self.active_synth_key = None;
        if let Some(handle) = self.playback.take() {
            handle.stop();
        }
        self.active_player_name = None;
        self.status_message = Some(("Остановлено.".to_string(), false));
    }

    fn current_synth_key(&self) -> Option<SynthKey> {
        let voice = self.current_voice()?;
        Some(SynthKey::from_state(
            &self.text, voice, self.speed, self.pitch,
        ))
    }

    fn reprocess_last_audio(&mut self) {
        if let Some(prev) = &self.last_audio {
            self.last_audio = Some(reprocess_audio(
                prev,
                self.volume,
                self.normalize_peak,
                self.target_sample_rate,
                self.pitch,
            ));
        }
    }

    fn is_favorite(&self, voice_id: &str) -> bool {
        self.config.favorite_voices.iter().any(|id| id == voice_id)
    }

    fn toggle_favorite(&mut self, voice_id: &str) {
        if let Some(pos) = self
            .config
            .favorite_voices
            .iter()
            .position(|id| id == voice_id)
        {
            self.config.favorite_voices.remove(pos);
        } else {
            self.config.favorite_voices.push(voice_id.to_string());
        }
        self.config_dirty = true;
        self.persist_config_if_dirty();
    }

    fn start_listen(&mut self) {
        let Some(voice) = self.voice_for_text() else {
            return;
        };
        if self.text.trim().is_empty() {
            self.set_error("Введите текст для озвучивания.");
            return;
        }
        if let Some(handle) = self.playback.take() {
            handle.stop();
            self.active_player_name = None;
        }

        let key = SynthKey::from_state(&self.text, &voice, self.speed, self.pitch);
        if self.last_synth_key.as_ref() == Some(&key) {
            if let Some(audio) = &self.last_audio {
                let bytes = audio.wav_bytes.clone();
                self.play_wav_bytes(&bytes);
                return;
            }
        }

        let req = SynthesisRequest {
            text: self.text.clone(),
            voice,
            speed: self.speed,
            volume: self.volume,
            pitch: self.pitch,
            normalize_peak: self.normalize_peak,
            target_sample_rate: self.target_sample_rate,
        };
        self.status_message = None;
        let job_id = self.worker.synthesize_async(req, AfterSynthesis::Play);
        self.active_synth_key = Some((job_id, key));
    }

    fn start_save_audio(&mut self) {
        let Some(voice) = self.voice_for_text() else {
            return;
        };
        if self.text.trim().is_empty() {
            self.set_error("Введите текст для сохранения в аудиофайл.");
            return;
        }

        let key = SynthKey::from_state(&self.text, &voice, self.speed, self.pitch);
        if self.last_synth_key.as_ref() == Some(&key) && self.last_audio.is_some() {
            self.prompt_save_wav_dialog();
            return;
        }

        let req = SynthesisRequest {
            text: self.text.clone(),
            voice,
            speed: self.speed,
            volume: self.volume,
            pitch: self.pitch,
            normalize_peak: self.normalize_peak,
            target_sample_rate: self.target_sample_rate,
        };
        self.status_message = None;
        let job_id = self
            .worker
            .synthesize_async(req, AfterSynthesis::SavePrompt);
        self.active_synth_key = Some((job_id, key));
    }

    fn play_wav_bytes(&mut self, wav_bytes: &[u8]) {
        match start_playback_with(wav_bytes, self.preferred_player) {
            Ok((handle, kind)) => {
                self.playback = Some(handle);
                self.active_player_name = Some(kind.name().to_string());
                self.status_message =
                    Some((format!("Воспроизведение через {}...", kind.name()), false));
            }
            Err(err) => {
                let text = self.describe_error(&err);
                self.set_error(text);
            }
        }
    }

    fn prompt_save_wav_dialog(&mut self) {
        let Some(audio) = self.last_audio.clone() else {
            return;
        };
        let snippet: String = self
            .text
            .split_whitespace()
            .take(4)
            .collect::<Vec<_>>()
            .join("_");
        let default_base = if snippet.is_empty() {
            "nexoravoice-audio".to_string()
        } else {
            sanitize_audio_filename(&snippet)
        };
        let fmt = self.output_format;
        let ext = fmt.extension();
        let default_name = format!("{default_base}.{ext}");

        let mut dialog = rfd::FileDialog::new()
            .set_title("Сохранить аудиофайл для NexoraStudio")
            .set_file_name(&default_name)
            .add_filter(fmt.dialog_filter_name(), &[ext]);

        if let Some(dir) = &self.config.last_export_dir {
            if dir.is_dir() {
                dialog = dialog.set_directory(dir);
            }
        }

        let Some(mut target) = dialog.save_file() else {
            return;
        };
        if target.extension().is_none() {
            target.set_extension(ext);
        }
        if let Some(parent) = target.parent() {
            self.config.last_export_dir = Some(parent.to_path_buf());
            self.config_dirty = true;
        }
        self.worker
            .save_audio_async(target, audio.wav_bytes, fmt, false);
    }

    fn pick_text_file_dialog(&mut self) {
        let path = rfd::FileDialog::new()
            .set_title("Загрузить текст из файла")
            .add_filter("Текстовые файлы", &["txt", "md"])
            .pick_file();
        if let Some(p) = path {
            self.load_text_file(&p);
        }
    }

    fn load_text_file(&mut self, path: &Path) {
        let meta = match fs::metadata(path) {
            Ok(m) => m,
            Err(e) => {
                self.set_error(format!("Не удалось открыть файл {}: {e}", path.display()));
                return;
            }
        };
        if meta.len() > MAX_TEXT_FILE_BYTES {
            self.set_error("Текстовый файл слишком большой (лимит 2 МБ).");
            return;
        }
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                self.set_error(format!("Не удалось прочитать файл {}: {e}", path.display()));
                return;
            }
        };
        match String::from_utf8(bytes) {
            Ok(content) => {
                self.text = content;
                self.status_message = Some((
                    format!("Загружен текст из файла: {}", path.display()),
                    false,
                ));
            }
            Err(_) => {
                self.set_error("Файл должен быть в кодировке UTF-8.");
            }
        }
    }

    fn add_custom_piper_dir(&mut self) {
        let dir = rfd::FileDialog::new()
            .set_title("Выберите папку с локальными моделями Piper (.onnx + .onnx.json)")
            .pick_folder();
        if let Some(p) = dir {
            if !self.config.custom_piper_dirs.contains(&p) {
                self.config.custom_piper_dirs.push(p);
                self.config_dirty = true;
                self.persist_config_if_dirty();
            }
            self.worker
                .discover_async(self.config.custom_piper_dirs.clone());
        }
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        self.status_message = Some((msg.into(), true));
    }

    /// Short user-facing description: category, message and next step. Journaled errors
    /// also get the journal path. Cancelling stays a plain message.
    fn describe_error(&mut self, err: &nexoravoice_core::VoiceError) -> String {
        let category = err.category();
        if category == nexoravoice_core::ErrorCategory::Cancelled {
            return err.to_string();
        }
        let mut text = format!(
            "{}. {}\nЧто делать: {}",
            category.title_ru(),
            err,
            category.next_step_ru()
        );
        if let Some(path) = nexoravoice_core::journal::journal_error(err) {
            text.push_str(&format!("\nПодробности в журнале: {}", path.display()));
            self.journal_path = Some(path);
        }
        text
    }

    fn persist_config_if_dirty(&mut self) {
        if !self.config_dirty {
            return;
        }
        self.config.speed = self.speed;
        self.config.volume = self.volume;
        self.config.pitch = self.pitch;
        self.config.normalize_peak = self.normalize_peak;
        self.config.target_sample_rate = self.target_sample_rate;
        self.config.output_format = self.output_format;
        self.config.preferred_player = self.preferred_player.map(|k| k.id().to_string());
        self.config.last_voice_id = self.selected_voice_id.clone();
        self.config.last_engine = self.current_voice().map(|v| v.engine);
        let _ = save_config(&self.config);
        self.config_dirty = false;
    }

    fn poll_worker_events(&mut self) {
        let events = self.worker.poll();
        for ev in events {
            match ev {
                WorkerEvent::DiscoveryDone {
                    engines,
                    voices,
                    player,
                    players,
                    ffmpeg_installed,
                } => {
                    self.engines = engines;
                    self.voices = voices;
                    self.player = player;
                    self.available_players = players;
                    self.ffmpeg_installed = ffmpeg_installed;
                    self.discovery_done = true;

                    // Сохраняем выбранный голос, если он всё ещё установлен;
                    // иначе предпочитаем русский голос, затем казахский, затем первый доступный.
                    let still_valid = self
                        .selected_voice_id
                        .as_deref()
                        .is_some_and(|id| self.voices.iter().any(|v| v.id == id));
                    if !still_valid {
                        let preferred = self
                            .voices
                            .iter()
                            .find(|v| v.engine == EngineKind::Piper && v.lang_short == "ru")
                            .or_else(|| self.voices.iter().find(|v| v.lang_short == "ru"))
                            .or_else(|| self.voices.iter().find(|v| v.lang_short == "kk"))
                            .or_else(|| self.voices.first());
                        self.selected_voice_id = preferred.map(|v| v.id.clone());
                    }
                    if self.voices.is_empty() {
                        self.set_error(
                            "Не найдено ни одного установленного локального голоса. Установите espeak-ng или Piper (см. «Справка / Установка»).",
                        );
                    } else if self.status_message.as_ref().is_some_and(|(msg, is_err)| {
                        *is_err && msg.starts_with("Не найдено ни одного установленного")
                    }) {
                        self.status_message = None;
                    }
                }
                WorkerEvent::SynthesisDone {
                    job_id,
                    audio,
                    after,
                } => {
                    let submitted_key = self.active_synth_key.take().and_then(|(id, key)| {
                        if id == job_id {
                            Some(key)
                        } else {
                            None
                        }
                    });
                    let bytes = audio.wav_bytes.clone();
                    let dur = audio.stats.duration_secs;
                    self.last_synth_key = submitted_key;
                    self.last_audio = Some(audio);
                    match after {
                        AfterSynthesis::Play => self.play_wav_bytes(&bytes),
                        AfterSynthesis::SavePrompt => {
                            self.status_message = Some((
                                format!(
                                    "Аудио готово ({}). Выберите путь сохранения.",
                                    format_duration_ru(dur)
                                ),
                                false,
                            ));
                            self.prompt_save_wav_dialog();
                        }
                    }
                }
                WorkerEvent::SynthesisFailed { job_id, error } => {
                    if self
                        .active_synth_key
                        .as_ref()
                        .is_some_and(|(id, _)| *id == job_id)
                    {
                        self.active_synth_key = None;
                    }
                    let is_cancel = matches!(error, nexoravoice_core::VoiceError::Cancelled);
                    let text = self.describe_error(&error);
                    self.status_message = Some((text, !is_cancel));
                }
                WorkerEvent::Saved {
                    path,
                    bytes,
                    format,
                } => {
                    self.last_saved_path = Some(path.clone());
                    self.persist_config_if_dirty();
                    self.status_message = Some((
                        format!(
                            "Сохранено ({}): {} ({}). Файл готов для импорта в NexoraStudio.",
                            format.extension().to_ascii_uppercase(),
                            path.display(),
                            format_bytes_ru(bytes)
                        ),
                        false,
                    ));
                }
                WorkerEvent::OverwriteNeeded {
                    path,
                    wav_bytes,
                    format,
                } => {
                    self.pending_overwrite = Some((path, wav_bytes, format));
                }
                WorkerEvent::SaveFailed(err) => {
                    let text = self.describe_error(&err);
                    self.set_error(text);
                }
                WorkerEvent::CatalogLoaded(list) => {
                    let count = list.len();
                    self.dl_catalog = list;
                    self.dl_status = Some((
                        format!("Загружен каталог моделей Piper: доступно {count} вариантов."),
                        false,
                    ));
                }
                WorkerEvent::CatalogFailed(err) => {
                    let is_cancel = matches!(err, nexoravoice_core::VoiceError::Cancelled);
                    let text = self.describe_error(&err);
                    self.dl_status = Some((text, !is_cancel));
                }
                WorkerEvent::ModelDownloaded { key, path } => {
                    self.dl_status = Some((
                        format!(
                            "Модель «{key}» установлена: {}. Обновляем список голосов...",
                            path.display()
                        ),
                        false,
                    ));
                    self.worker
                        .discover_async(self.config.custom_piper_dirs.clone());
                }
                WorkerEvent::ModelDownloadFailed(err) => {
                    let is_cancel = matches!(err, nexoravoice_core::VoiceError::Cancelled);
                    let text = self.describe_error(&err);
                    self.dl_status = Some((text, !is_cancel));
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(file) = dropped.into_iter().next() {
            let path = file.path().to_path_buf();
            if path.is_file() {
                self.load_text_file(&path);
            } else if let Ok(bytes) = file.bytes() {
                match String::from_utf8(bytes) {
                    Ok(content) => {
                        self.text = content;
                        self.status_message =
                            Some(("Загружен перетащенный текст.".to_string(), false));
                    }
                    Err(_) => {
                        self.set_error("Перетащенный файл не является UTF-8 текстом.");
                    }
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_info_modal
            && ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::F1))
        {
            self.show_info_modal = false;
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::F1)) {
            self.show_info_modal = true;
            return;
        }
        if self.show_downloader_modal && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.show_downloader_modal = false;
            return;
        }
        if self.pending_overwrite.is_some() || self.show_info_modal || self.show_downloader_modal {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.stop_all();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Enter)) {
            self.start_listen();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::S)) {
            self.start_save_audio();
        }
    }

    fn available_language_filters(&self) -> Vec<LanguageFilter> {
        let mut filters = vec![
            LanguageFilter::All,
            LanguageFilter::Russian,
            LanguageFilter::Kazakh,
        ];
        let mut others = BTreeSet::new();
        for v in &self.voices {
            if v.lang_short == "en" {
                if !filters.contains(&LanguageFilter::English) {
                    filters.push(LanguageFilter::English);
                }
            } else if v.lang_short != "ru" && v.lang_short != "kk" {
                others.insert(v.lang_short.clone());
            }
        }
        for code in others {
            filters.push(LanguageFilter::Other(code));
        }
        filters
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("nv_top_bar")
            .exact_size(52.0)
            .show_separator_line(true)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo_texture {
                        ui.add(egui::Image::from_texture(tex).fit_to_exact_size(Vec2::splat(30.0)));
                        ui.add_space(4.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("NexoraVoice")
                                .font(FontId::new(15.5, FontFamily::Name("bold".into())))
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Локальное озвучивание текста для Arch / CachyOS")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });

                    ui.add_space(12.0);
                    egui::Frame::new()
                        .fill(Color32::from_rgb(16, 48, 44))
                        .stroke(Stroke::new(1.0, ACCENT_EMERALD))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("100% локально • без интернета")
                                    .size(11.5)
                                    .color(ACCENT_EMERALD),
                            );
                        });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new("?").min_size(Vec2::new(30.0, 30.0)))
                            .on_hover_text("Справка, приватность, лицензии и установка (F1)")
                            .clicked()
                        {
                            self.show_info_modal = true;
                        }
                        let busy = self.is_busy();
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new("Обновить голоса")
                                    .min_size(Vec2::new(124.0, 30.0)),
                            )
                            .on_hover_text("Повторно проверить установленные движки и модели")
                            .clicked()
                        {
                            self.worker
                                .discover_async(self.config.custom_piper_dirs.clone());
                        }
                    });
                });
            });
    }

    fn draw_status_bar(&mut self, ui: &mut egui::Ui) {
        let playing = self.is_playing();
        egui::Panel::bottom("nv_status_bar")
            .exact_size(30.0)
            .show_separator_line(true)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::symmetric(14, 5)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let player_label = if let Some(p) = &self.player {
                        format!("Аудиоплеер: {}", p.kind.name())
                    } else if self.discovery_done {
                        "Аудиоплеер не найден (доступно сохранение в WAV)".to_string()
                    } else {
                        "Поиск аудиоплеера...".to_string()
                    };
                    ui.label(RichText::new(player_label).size(11.5).color(
                        if self.player.is_some() {
                            TEXT_SECONDARY
                        } else {
                            WARNING
                        },
                    ));
                    ui.separator();
                    ui.label(
                        RichText::new(format!("Доступно голосов: {}", self.voices.len()))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                    );
                    if playing {
                        ui.separator();
                        let pname = self.active_player_name.as_deref().unwrap_or("плеер");
                        ui.label(
                            RichText::new(format!("● Воспроизведение ({pname})"))
                                .size(11.5)
                                .color(ACCENT_EMERALD),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(
                                "Без отправки в сеть • без сбора голоса • без клонирования",
                            )
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                        if let Some(busy) = self.worker.busy_label() {
                            ui.separator();
                            ui.spinner();
                            ui.label(RichText::new(busy).size(11.5).color(ACCENT));
                        }
                    });
                });
            });
    }

    fn draw_right_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("nv_sidebar")
            .resizable(true)
            .default_size(365.0)
            .min_size(300.0)
            .max_size(470.0)
            .show_separator_line(true)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::symmetric(12, 10)),
            )
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("sidebar_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.draw_engines_card(ui);
                        ui.add_space(10.0);
                        self.draw_controls_card(ui);
                        ui.add_space(10.0);
                        self.draw_voices_card(ui);
                        ui.add_space(10.0);
                        self.draw_selected_voice_info_card(ui);
                        ui.add_space(10.0);
                        self.draw_custom_piper_dirs_card(ui);
                    });
            });
    }

    fn draw_engines_card(&self, ui: &mut egui::Ui) {
        section_card(ui, "Локальные движки синтеза", |ui| {
            if !self.discovery_done {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Проверка системы...").color(TEXT_SECONDARY));
                });
                return;
            }
            for eng in &self.engines {
                let badge_col = if eng.installed {
                    ACCENT_EMERALD
                } else {
                    WARNING
                };
                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(eng.kind.display_name())
                                    .font(FontId::new(13.0, FontFamily::Name("bold".into())))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let status = if eng.installed {
                                    format!("Установлен ({} гол.)", eng.voice_count)
                                } else {
                                    "Не найден".to_string()
                                };
                                ui.label(RichText::new(status).size(11.5).color(badge_col));
                            });
                        });
                        if let Some(ver) = &eng.version {
                            ui.label(RichText::new(ver).size(11.0).color(TEXT_MUTED));
                        }
                        ui.label(
                            RichText::new(if eng.local_only {
                                "Режим: только локально (офлайн)"
                            } else {
                                "Режим: сетевой"
                            })
                            .size(11.0)
                            .color(ACCENT),
                        );
                        ui.label(
                            RichText::new(&eng.status_note)
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        );
                        if !eng.installed {
                            ui.label(RichText::new(eng.install_hint).size(11.0).color(WARNING));
                        }
                    });
                ui.add_space(4.0);
            }
        });
    }

    fn draw_controls_card(&mut self, ui: &mut egui::Ui) {
        let supports_pitch = self
            .current_voice()
            .is_some_and(|v| v.engine.supports_pitch());

        section_card(ui, "Параметры речи", |ui| {
            let spd_resp = ui.add(
                egui::Slider::new(&mut self.speed, 0.5..=2.0)
                    .text("Скорость")
                    .suffix("×")
                    .fixed_decimals(2),
            );
            if spd_resp.changed() {
                self.config_dirty = true;
            }

            let mut vol_pct = self.volume * 100.0;
            let vol_resp = ui.add(
                egui::Slider::new(&mut vol_pct, 0.0..=200.0)
                    .text("Громкость")
                    .suffix("%")
                    .fixed_decimals(0),
            );
            let mut need_reprocess = false;
            if vol_resp.changed() {
                self.volume = (vol_pct / 100.0).clamp(0.0, 2.0);
                self.config_dirty = true;
                need_reprocess = true;
            }
            if vol_pct > 105.0 && (!self.normalize_peak || vol_pct > 112.0) {
                let warn_msg = if self.normalize_peak {
                    "При нормализации до −1 dBFS громкость выше 112% не усиливает звук: она ограничена, чтобы не было клиппинга."
                } else {
                    "Усиление выше 100% может вызвать ограничение пиков (клиппинг)."
                };
                ui.label(RichText::new(warn_msg).size(11.0).color(WARNING));
            }

            if supports_pitch {
                let is_dsp = self
                    .current_voice()
                    .is_some_and(|v| v.engine.uses_dsp_pitch());
                let pitch_label = if is_dsp {
                    "Высота тона (DSP ±6 пт)"
                } else {
                    "Высота тона"
                };
                let mut pitch_f = self.pitch as f32;
                let p_resp = ui
                    .add(
                        egui::Slider::new(&mut pitch_f, 0.0..=99.0)
                            .text(pitch_label)
                            .fixed_decimals(0),
                    )
                    .on_hover_text(if is_dsp {
                        "Для Piper применяется локальный DSP-сдвиг (Hann-windowed WSOLA, 50 = исходный тон). Небольшие значения (±1–3 пт) звучат естественнее."
                    } else {
                        "Нативная высота тона движка (50 = нейтрально)."
                    });
                if p_resp.changed() {
                    self.pitch = pitch_f.round().clamp(0.0, 99.0) as u8;
                    self.config_dirty = true;
                    if is_dsp {
                        need_reprocess = true;
                    }
                }
            }

            if ui
                .checkbox(&mut self.normalize_peak, "Нормализовать до −1 dBFS")
                .on_hover_text(
                    "Выравнивает пиковый уровень записи для монтажа в NexoraStudio без клиппинга",
                )
                .changed()
            {
                self.config_dirty = true;
                need_reprocess = true;
            }

            let prev_sr = self.target_sample_rate;
            egui::ComboBox::from_label("Частота WAV")
                .selected_text(self.target_sample_rate.label_ru())
                .show_ui(ui, |ui| {
                    for opt in TargetSampleRate::all() {
                        ui.selectable_value(&mut self.target_sample_rate, opt, opt.label_ru());
                    }
                });
            if self.target_sample_rate != prev_sr {
                self.config_dirty = true;
                need_reprocess = true;
            }

            let prev_fmt = self.output_format;
            egui::ComboBox::from_label("Формат файла")
                .selected_text(self.output_format.label_ru())
                .show_ui(ui, |ui| {
                    for fmt in OutputFormat::all() {
                        ui.selectable_value(&mut self.output_format, fmt, fmt.label_ru());
                    }
                });
            if self.output_format != prev_fmt {
                self.config_dirty = true;
                self.persist_config_if_dirty();
            }
            if self.output_format.requires_ffmpeg() && !self.ffmpeg_installed {
                ui.label(
                    RichText::new(
                        "Для FLAC/OGG/MP3 требуется ffmpeg (sudo pacman -S ffmpeg). Формат WAV работает без него.",
                    )
                    .size(11.0)
                    .color(WARNING),
                );
            }

            let prev_player = self.preferred_player;
            let player_choices = self.available_players.clone();
            let player_selected_text = match self.preferred_player {
                None => "Авто (рекомендуется)".to_string(),
                Some(kind) => kind.name().to_string(),
            };
            egui::ComboBox::from_label("Аудиоплеер / выход")
                .selected_text(player_selected_text)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.preferred_player, None, "Авто (рекомендуется)");
                    for p in &player_choices {
                        ui.selectable_value(
                            &mut self.preferred_player,
                            Some(p.kind),
                            p.kind.name(),
                        );
                    }
                });
            if self.preferred_player != prev_player {
                self.config_dirty = true;
                self.persist_config_if_dirty();
            }
            if self.discovery_done && player_choices.is_empty() {
                ui.label(
                    RichText::new("Аудиоплееры не найдены: прослушивание недоступно, сохранение в файл работает.")
                        .size(11.0)
                        .color(WARNING),
                );
            } else if let Some(kind) = self.preferred_player {
                if self.discovery_done && !player_choices.iter().any(|p| p.kind == kind) {
                    ui.label(
                        RichText::new("Выбранный плеер не найден в системе — используется авто.")
                            .size(11.0)
                            .color(WARNING),
                    );
                }
            }

            ui.add_space(2.0);
            if ui.small_button("Сбросить параметры").clicked() {
                self.speed = 1.0;
                self.volume = 1.0;
                self.pitch = 50;
                self.normalize_peak = false;
                self.target_sample_rate = TargetSampleRate::Native;
                self.output_format = OutputFormat::Wav;
                self.config_dirty = true;
                need_reprocess = true;
            }

            if need_reprocess {
                self.reprocess_last_audio();
            }
        });
    }

    fn draw_voices_card(&mut self, ui: &mut egui::Ui) {
        let filters = self.available_language_filters();
        let favs_only = self.favorites_only;
        let filtered_ids: Vec<(String, String, String, String, bool)> = self
            .voices
            .iter()
            .filter(|v| self.lang_filter.matches(&v.lang_short))
            .filter(|v| !favs_only || self.is_favorite(&v.id))
            .filter(|v| {
                let q = self.voice_search.trim().to_ascii_lowercase();
                if q.is_empty() {
                    true
                } else {
                    v.display_name.to_ascii_lowercase().contains(&q)
                        || v.lang_code.to_ascii_lowercase().contains(&q)
                        || v.engine.display_name().to_ascii_lowercase().contains(&q)
                }
            })
            .map(|v| {
                let sr = v
                    .sample_rate_hint
                    .map(|r| format!("{r} Гц"))
                    .unwrap_or_default();
                let meta = format!(
                    "{} • {} • {}{}",
                    v.engine.display_name(),
                    v.lang_code,
                    v.quality_label,
                    if sr.is_empty() {
                        String::new()
                    } else {
                        format!(" • {sr}")
                    }
                );
                let is_fav = self.is_favorite(&v.id);
                (
                    v.id.clone(),
                    v.display_name.clone(),
                    meta,
                    v.lang_short.clone(),
                    is_fav,
                )
            })
            .collect();

        section_card(
            ui,
            "Доступные установленные голоса",
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for f in filters {
                        let selected = self.lang_filter == f;
                        if ui
                            .add(egui::Button::selectable(selected, f.label_ru()))
                            .clicked()
                        {
                            self.lang_filter = f;
                            self.follow_language_filter();
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.voice_search)
                            .hint_text("Поиск по имени, языку или движку...")
                            .desired_width((ui.available_width() - 108.0).max(80.0)),
                    );
                    ui.checkbox(&mut self.favorites_only, "Избранные");
                });

                ui.add_space(4.0);
                if filtered_ids.is_empty() {
                    let msg = if self.favorites_only {
                        "В избранных пока нет голосов по текущему фильтру. Нажмите звёздочку рядом с нужным голосом."
                    } else {
                        match &self.lang_filter {
                        LanguageFilter::Kazakh => {
                            "Установленных голосов для казахского языка (kk) сейчас нет. Для быстрого офлайн-синтеза установите espeak-ng (там kk помечен как testing), либо добавьте локальную модель Piper kk_KZ (.onnx + .onnx.json)."
                        }
                        LanguageFilter::Russian => {
                            "Установленных голосов для русского языка (ru) сейчас нет. Установите espeak-ng (sudo pacman -S espeak-ng) или добавьте локальную модель Piper ru_RU."
                        }
                        _ => {
                            "По текущему фильтру установленных голосов не найдено. Показываются только реально присутствующие в системе голоса."
                        }
                    }
                    };
                    egui::Frame::new()
                        .fill(Color32::from_rgb(44, 34, 18))
                        .stroke(Stroke::new(1.0, WARNING))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.label(RichText::new(msg).size(11.5).color(WARNING));
                        });
                    return;
                }

                let mut clicked_id = None;
                let mut toggle_fav_id = None;
                ScrollArea::vertical()
                    .id_salt("voices_list")
                    .max_height(210.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (id, name, meta, lang_short, is_fav) in &filtered_ids {
                            let is_sel = self.selected_voice_id.as_deref() == Some(id.as_str());
                            let fill = if is_sel { ACCENT_BG } else { BG_SURFACE };
                            let stroke = if is_sel { ACCENT } else { BORDER_SUBTLE };
                            let resp = egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0, stroke))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(name).size(12.5).color(if is_sel {
                                            Color32::WHITE
                                        } else {
                                            TEXT_PRIMARY
                                        }));
                                        if lang_short == "kk" {
                                            ui.label(RichText::new("KZ").size(10.5).color(ACCENT));
                                        } else if lang_short == "ru" {
                                            ui.label(
                                                RichText::new("RU")
                                                    .size(10.5)
                                                    .color(ACCENT_EMERALD),
                                            );
                                        }
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let star = if *is_fav { "★" } else { "☆" };
                                                let star_col =
                                                    if *is_fav { WARNING } else { TEXT_MUTED };
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(star)
                                                                .size(13.0)
                                                                .color(star_col),
                                                        )
                                                        .small(),
                                                    )
                                                    .on_hover_text(if *is_fav {
                                                        "Убрать из избранных"
                                                    } else {
                                                        "Добавить в избранные"
                                                    })
                                                    .clicked()
                                                {
                                                    toggle_fav_id = Some(id.clone());
                                                }
                                            },
                                        );
                                    });
                                    ui.label(RichText::new(meta).size(11.0).color(TEXT_MUTED));
                                })
                                .response
                                .interact(Sense::click());
                            if resp.clicked() && toggle_fav_id.is_none() {
                                clicked_id = Some(id.clone());
                            }
                            if resp.hovered() && !is_sel {
                                ui.painter().rect_stroke(
                                    resp.rect,
                                    CornerRadius::same(7),
                                    Stroke::new(1.0, BG_SURFACE_HOVER),
                                    StrokeKind::Inside,
                                );
                            }
                            ui.add_space(3.0);
                        }
                    });

                if let Some(id) = toggle_fav_id {
                    self.toggle_favorite(&id);
                }
                if let Some(id) = clicked_id {
                    self.selected_voice_id = Some(id);
                    self.config_dirty = true;
                    self.persist_config_if_dirty();
                }
            },
        );
    }

    fn draw_selected_voice_info_card(&self, ui: &mut egui::Ui) {
        section_card(
            ui,
            "Сведения о выбранном голосе",
            |ui| {
                let Some(v) = self.current_voice() else {
                    ui.label(
                        RichText::new("Голос не выбран.")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                    return;
                };
                ui.label(
                    RichText::new(v.list_label())
                        .font(FontId::new(12.5, FontFamily::Name("bold".into())))
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!(
                        "Движок: {} (работает локально)",
                        v.engine.display_name()
                    ))
                    .size(11.5)
                    .color(TEXT_SECONDARY),
                );
                ui.label(
                    RichText::new(format!("Тип звучания: {}", v.quality_label))
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
                ui.label(
                    RichText::new(v.engine.quality_note_ru())
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                if let Some(note) = &v.status_note {
                    ui.add_space(2.0);
                    ui.label(RichText::new(note).size(11.0).color(WARNING));
                }
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("Лицензия: {}", v.license_note))
                        .size(11.0)
                        .color(TEXT_SECONDARY),
                );
            },
        );
    }

    fn draw_custom_piper_dirs_card(&mut self, ui: &mut egui::Ui) {
        section_card(ui, "Папки моделей Piper (.onnx)", |ui| {
            ui.label(
                RichText::new("По умолчанию проверяются ~/.local/share/piper/voices, ~/.local/share/nexoravoice/voices и /usr/share/piper-voices.")
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
            let mut remove_idx = None;
            for (i, d) in self.config.custom_piper_dirs.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(d.display().to_string())
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                    if ui
                        .small_button("Убрать из списка")
                        .on_hover_text("Файлы на диске не удаляются")
                        .clicked()
                    {
                        remove_idx = Some(i);
                    }
                });
            }
            if let Some(i) = remove_idx {
                self.config.custom_piper_dirs.remove(i);
                self.config_dirty = true;
                self.worker
                    .discover_async(self.config.custom_piper_dirs.clone());
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Добавить папку с моделями...").clicked() {
                    self.add_custom_piper_dir();
                }
                if ui
                    .button("Скачать модели Piper...")
                    .on_hover_text("Открыть каталог (сеть используется только по вашему нажатию)")
                    .clicked()
                {
                    self.show_downloader_modal = true;
                }
            });
        });
    }

    fn draw_center_workspace(&mut self, ui: &mut egui::Ui) {
        let playing = self.is_playing();
        let busy = self.is_busy();

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_WINDOW)
                    .inner_margin(Margin::same(16)),
            )
            .show(ui, |ui| {
                // Заголовок и быстрые действия для текста
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Текст для озвучивания")
                            .font(FontId::new(16.0, FontFamily::Name("bold".into())))
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Очистить").clicked() {
                            self.text.clear();
                        }
                        if ui.button("Загрузить .txt").clicked() {
                            self.pick_text_file_dialog();
                        }
                        if ui
                            .button("Тест KZ")
                            .on_hover_text("Подставить пример на казахском языке")
                            .clicked()
                        {
                            self.text = SAMPLE_KK.to_string();
                            self.lang_filter = LanguageFilter::Kazakh;
                            self.follow_language_filter();
                        }
                        if ui
                            .button("Тест RU")
                            .on_hover_text("Подставить пример на русском языке")
                            .clicked()
                        {
                            self.text = SAMPLE_RU.to_string();
                            self.lang_filter = LanguageFilter::Russian;
                            self.follow_language_filter();
                        }
                    });
                });

                ui.add_space(6.0);

                // Основное поле ввода текста
                let text_h = (ui.available_height() - 265.0).max(160.0);
                egui::Frame::new()
                    .fill(Color32::from_rgb(10, 15, 21))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("text_editor_scroll")
                            .max_height(text_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.text)
                                        .font(FontId::new(15.0, FontFamily::Proportional))
                                        .frame(egui::Frame::NONE)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(10)
                                        .hint_text(
                                            "Введите или перетащите сюда текст на русском, казахском или другом языке. Текст обрабатывается только локально на вашем компьютере.",
                                        ),
                                );
                            });
                    });

                ui.add_space(6.0);
                let char_count = self.text.chars().count();
                let word_count = self.text.split_whitespace().count();
                let est = estimate_duration_secs(&self.text, self.speed);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Символов: {char_count}  •  Слов: {word_count}  •  Ориентировочная длительность: {}",
                            format_duration_ru(est)
                        ))
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                    );
                });

                ui.add_space(12.0);

                // Главные кнопки управления
                let has_voice = self.current_voice().is_some();
                let has_text = !self.text.trim().is_empty();
                let can_act = !busy && has_voice && has_text;
                let can_stop = busy || playing;

                ui.horizontal_wrapped(|ui| {
                    let listen_btn = egui::Button::new(
                        RichText::new("Прослушать")
                            .font(FontId::new(14.5, FontFamily::Name("bold".into())))
                            .color(if can_act { Color32::from_rgb(8, 22, 26) } else { TEXT_MUTED }),
                    )
                    .fill(if can_act { ACCENT } else { BG_SURFACE })
                    .min_size(Vec2::new(156.0, 42.0));
                    if ui
                        .add_enabled(can_act, listen_btn)
                        .on_hover_text("Синтезировать (при необходимости) и воспроизвести локально")
                        .clicked()
                    {
                        self.start_listen();
                    }

                    let stop_btn = egui::Button::new(
                        RichText::new("Остановить")
                            .font(FontId::new(14.0, FontFamily::Name("bold".into())))
                            .color(if can_stop { Color32::WHITE } else { TEXT_MUTED }),
                    )
                    .fill(if can_stop { Color32::from_rgb(138, 42, 52) } else { BG_SURFACE })
                    .min_size(Vec2::new(138.0, 42.0));
                    if ui
                        .add_enabled(can_stop, stop_btn)
                        .on_hover_text("Немедленно остановить синтез или воспроизведение (Esc)")
                        .clicked()
                    {
                        self.stop_all();
                    }

                    let save_btn = egui::Button::new(
                        RichText::new("Сохранить аудио")
                            .font(FontId::new(14.0, FontFamily::Name("bold".into())))
                            .color(if can_act { Color32::from_rgb(8, 26, 20) } else { TEXT_MUTED }),
                    )
                    .fill(if can_act { ACCENT_EMERALD } else { BG_SURFACE })
                    .min_size(Vec2::new(178.0, 42.0));
                    if ui
                        .add_enabled(can_act, save_btn)
                        .on_hover_text("Сохранить аудиофайл (WAV / FLAC / OGG / MP3) для импорта в NexoraStudio (Ctrl+S)")
                        .clicked()
                    {
                        self.start_save_audio();
                    }
                });

                ui.add_space(12.0);

                // Область формы волны и характеристик готового WAV
                self.draw_waveform_card(ui);

                // Баннер статуса / ошибки
                let mut copy_saved_path: Option<String> = None;
                let mut open_saved_folder: Option<PathBuf> = None;
                let mut open_journal_folder = false;
                if let Some((msg, is_err)) = &self.status_message {
                    ui.add_space(8.0);
                    let (fill, stroke, text_col) = if *is_err {
                        (Color32::from_rgb(56, 24, 28), DANGER, Color32::from_rgb(255, 198, 202))
                    } else {
                        (Color32::from_rgb(17, 42, 46), ACCENT, TEXT_PRIMARY)
                    };
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0, stroke))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(msg).size(12.5).color(text_col));
                                if *is_err && self.journal_path.is_some() && ui.small_button("Открыть журнал").clicked() {
                                    open_journal_folder = true;
                                }
                                if !*is_err && (msg.starts_with("Сохранено") || msg.starts_with("Путь к WAV")) {
                                    if let Some(saved) = &self.last_saved_path {
                                        if ui.small_button("Копировать путь").clicked() {
                                            copy_saved_path = Some(saved.display().to_string());
                                        }
                                        if let Some(parent) = saved.parent() {
                                            if parent.is_dir()
                                                && ui.small_button("Открыть папку").clicked()
                                            {
                                                open_saved_folder = Some(parent.to_path_buf());
                                            }
                                        }
                                    }
                                }
                            });
                        });
                }
                if let Some(p) = copy_saved_path {
                    ui.ctx().copy_text(p);
                    self.status_message = Some(("Путь к WAV скопирован в буфер обмена.".to_string(), false));
                }
                if let Some(folder) = open_saved_folder {
                    let _ = Command::new("xdg-open").arg(folder).spawn();
                }
                if open_journal_folder {
                    if let Some(journal) = self.journal_path.clone() {
                        let folder = journal.parent().map(PathBuf::from).unwrap_or_default();
                        if Command::new("xdg-open").arg(folder).spawn().is_err() {
                            self.status_message = Some((
                                format!("Не удалось открыть папку журнала: {}", journal.display()),
                                true,
                            ));
                        }
                    }
                }
            });
    }

    fn draw_waveform_card(&self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(BG_PANEL)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Результат (WAV для NexoraStudio)")
                            .font(FontId::new(13.0, FontFamily::Name("bold".into())))
                            .color(TEXT_PRIMARY),
                    );
                    if let Some(audio) = &self.last_audio {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let is_stale =
                                self.current_synth_key().as_ref() != self.last_synth_key.as_ref();
                            if is_stale {
                                ui.label(
                                    RichText::new(
                                        "Текст/голос/скорость изменились — при запуске обновится",
                                    )
                                    .size(11.0)
                                    .color(WARNING),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Актуально").size(11.0).color(ACCENT_EMERALD),
                                );
                            }
                            ui.separator();
                            ui.label(
                                RichText::new(format!(
                                    "{} • {} Гц • {} кан. • {} бит • {}",
                                    format_duration_ru(audio.stats.duration_secs),
                                    audio.stats.sample_rate,
                                    audio.stats.channels,
                                    audio.stats.bits_per_sample,
                                    format_bytes_ru(audio.stats.file_bytes),
                                ))
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            );
                        });
                    }
                });

                ui.add_space(6.0);
                let wave_size = Vec2::new(ui.available_width().max(120.0), 74.0);
                let (rect, _) = ui.allocate_exact_size(wave_size, Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, CornerRadius::same(7), Color32::from_rgb(10, 14, 19));
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(7),
                    Stroke::new(1.0, BORDER_SUBTLE),
                    StrokeKind::Inside,
                );
                let mid_y = rect.center().y;
                painter.line_segment(
                    [
                        Pos2::new(rect.left() + 8.0, mid_y),
                        Pos2::new(rect.right() - 8.0, mid_y),
                    ],
                    Stroke::new(1.0, Color32::from_rgb(30, 42, 54)),
                );

                if let Some(audio) = &self.last_audio {
                    let bars = &audio.stats.waveform;
                    if !bars.is_empty() {
                        let inner = rect.shrink2(Vec2::new(10.0, 8.0));
                        let step = inner.width() / bars.len() as f32;
                        let bar_w = (step * 0.65).clamp(1.5, 6.0);
                        for (i, &v) in bars.iter().enumerate() {
                            let x = inner.left() + (i as f32 + 0.5) * step;
                            let half_h = (v * inner.height() * 0.5).max(1.5);
                            let bar_rect = Rect::from_min_max(
                                Pos2::new(x - bar_w * 0.5, mid_y - half_h),
                                Pos2::new(x + bar_w * 0.5, mid_y + half_h),
                            );
                            let col = if v >= 0.99 {
                                WARNING
                            } else {
                                Color32::from_rgb(34, 211, 238)
                            };
                            painter.rect_filled(bar_rect, CornerRadius::same(2), col);
                        }
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Озвучено голосом: {}  •  Пик: {:.1} dBFS",
                                audio.voice_label, audio.stats.peak_dbfs
                            ))
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                        if audio.stats.clipped_samples > 0 {
                            ui.label(
                                RichText::new(format!(
                                    "• Ограничено пиков: {} (уменьшите громкость)",
                                    audio.stats.clipped_samples
                                ))
                                .size(11.0)
                                .color(WARNING),
                            );
                        }
                    });
                } else {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Нажмите «Прослушать» или «Сохранить аудио», чтобы создать запись",
                        FontId::new(12.0, FontFamily::Proportional),
                        TEXT_MUTED,
                    );
                }
            });
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        if let Some((target_path, wav_bytes, format)) = self.pending_overwrite.clone() {
            let mut close = false;
            let mut confirm = false;
            egui::Modal::new(egui::Id::unique("nv_overwrite_modal")).show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.label(
                    RichText::new("Файл уже существует")
                        .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                        .color(WARNING),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "Перезаписать существующий файл?\n{}",
                        target_path.display()
                    ))
                    .size(12.5)
                    .color(TEXT_SECONDARY),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new("Перезаписать")
                                .fill(Color32::from_rgb(138, 42, 52))
                                .min_size(Vec2::new(120.0, 32.0)),
                        )
                        .clicked()
                    {
                        confirm = true;
                        close = true;
                    }
                    if ui
                        .add(egui::Button::new("Отмена").min_size(Vec2::new(96.0, 32.0)))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            if confirm {
                self.worker
                    .save_audio_async(target_path, wav_bytes, format, true);
            }
            if close {
                self.pending_overwrite = None;
            }
        }

        if self.show_downloader_modal {
            self.draw_downloader_modal(ctx);
        }

        if self.show_info_modal {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("nv_info_modal")).show(ctx, |ui| {
                ui.set_min_width(540.0);
                ui.label(
                    RichText::new("NexoraVoice — приватность, движки и лицензии")
                        .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new("• Озвучивание работает строго локально: ваш текст никогда не отправляется в интернет.\n• Нет телеметрии, нет сбора голосовых данных, нет клонирования голоса.\n• Встроенный загрузчик моделей Piper подключается к huggingface.co только по вашему явному нажатию.\n• Экспорт: WAV (PCM 16-bit, встроен) и FLAC / OGG / MP3 (через локальный ffmpeg).")
                        .size(12.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Поддерживаемые движки")
                        .font(FontId::new(13.5, FontFamily::Name("bold".into())))
                        .color(ACCENT),
                );
                ui.label(
                    RichText::new("• espeak-ng (GPL-3.0, локально): sudo pacman -S espeak-ng. Русский (ru) и казахский (kk, статус testing). Звучание механическое.\n• Piper / OHF-Voice/piper1-gpl (GPL-3.0-or-later, локально): нейросетевой ONNX-синтез. Высота тона регулируется локальным DSP-сдвигом (±6 пт, WSOLA). Лицензия каждой модели определяется её MODEL_CARD.\n• RHVoice (GPL-2.0, локально): RHVoice-test + голосовые пакеты (voice.info). Русский поддерживается; казахский язык (kk) в RHVoice отсутствует.")
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Горячие клавиши: Ctrl+Enter — прослушать • Ctrl+S — сохранить аудио • Esc — остановить • F1 — эта справка.")
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
                ui.add_space(12.0);
                if ui
                    .add(egui::Button::new("Закрыть").min_size(Vec2::new(100.0, 32.0)))
                    .clicked()
                {
                    close = true;
                }
            });
            if close {
                self.show_info_modal = false;
            }
        }
    }

    fn draw_downloader_modal(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let mut trigger_fetch = false;
        let mut trigger_cancel = false;
        let mut download_target: Option<RemotePiperVoice> = None;
        let dl_busy = self.worker.is_download_busy();
        let has_curl = detect_curl().is_some();
        let dest_dir = default_download_dir().ok();

        egui::Modal::new(egui::Id::unique("nv_piper_downloader_modal")).show(ctx, |ui| {
            ui.set_min_width(600.0);
            ui.label(
                RichText::new("Загрузка моделей Piper (только по запросу)")
                    .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Программа НЕ отправляет ваш текст и НЕ обращается к сети автоматически. \
                     Загрузка выполняется через системный curl только с официального репозитория \
                     huggingface.co/rhasspy/piper-voices после вашего нажатия. \
                     Перед использованием проверяйте лицензию в MODEL_CARD каждой модели.",
                )
                .size(11.5)
                .color(WARNING),
            );
            if let Some(dir) = &dest_dir {
                ui.label(
                    RichText::new(format!("Папка сохранения: {}", dir.display()))
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
            }
            if !has_curl {
                ui.label(
                    RichText::new(
                        "Утилита curl не найдена. Установите: sudo pacman -S curl (либо скачайте модели вручную).",
                    )
                    .size(11.5)
                    .color(DANGER),
                );
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let fetch_label = if self.dl_catalog.is_empty() {
                    "Согласен — загрузить каталог моделей"
                } else {
                    "Обновить каталог"
                };
                if ui
                    .add_enabled(has_curl && !dl_busy, egui::Button::new(fetch_label))
                    .clicked()
                {
                    trigger_fetch = true;
                }
                if dl_busy && ui.button("Отменить загрузку").clicked() {
                    trigger_cancel = true;
                }
                ui.checkbox(&mut self.dl_only_ru_kk, "Только RU / KZ");
                ui.add(
                    egui::TextEdit::singleline(&mut self.dl_search)
                        .hint_text("Поиск модели...")
                        .desired_width(180.0),
                );
            });

            if let Some((msg, is_err)) = &self.dl_status {
                ui.add_space(6.0);
                let col = if *is_err { DANGER } else { ACCENT_EMERALD };
                ui.horizontal(|ui| {
                    if dl_busy {
                        ui.spinner();
                    }
                    ui.label(RichText::new(msg).size(11.5).color(col));
                });
            } else if dl_busy {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Выполняется загрузка...").size(11.5).color(ACCENT));
                });
            }

            ui.add_space(8.0);
            let q = self.dl_search.trim().to_ascii_lowercase();
            let filtered: Vec<RemotePiperVoice> = self
                .dl_catalog
                .iter()
                .filter(|v| !self.dl_only_ru_kk || v.lang_short == "ru" || v.lang_short == "kk")
                .filter(|v| {
                    q.is_empty()
                        || v.key.to_ascii_lowercase().contains(&q)
                        || v.lang_label.to_ascii_lowercase().contains(&q)
                        || v.quality.to_ascii_lowercase().contains(&q)
                })
                .cloned()
                .collect();

            ScrollArea::vertical()
                .id_salt("dl_catalog_scroll")
                .max_height(280.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if self.dl_catalog.is_empty() {
                        ui.label(
                            RichText::new("Каталог ещё не загружен. Нажмите «Согласен — загрузить каталог моделей» выше.")
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                        return;
                    }
                    if filtered.is_empty() {
                        ui.label(
                            RichText::new("По текущему фильтру моделей не найдено.")
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                        return;
                    }
                    for item in &filtered {
                        let expected_onnx = dest_dir
                            .as_ref()
                            .map(|d| d.join(format!("{}.onnx", item.file_stem())));
                        let installed = expected_onnx.as_ref().is_some_and(|p| p.is_file());
                        egui::Frame::new()
                            .fill(BG_SURFACE)
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} ({}, {})",
                                                item.key, item.lang_label, item.quality
                                            ))
                                            .size(12.5)
                                            .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "Дикторов: {} • Размер: {}",
                                                item.num_speakers,
                                                format_bytes_ru(item.total_size_bytes as usize)
                                            ))
                                            .size(11.0)
                                            .color(TEXT_MUTED),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let label = if installed {
                                            "Перекачать"
                                        } else {
                                            "Скачать"
                                        };
                                        if ui
                                            .add_enabled(
                                                has_curl && !dl_busy && dest_dir.is_some(),
                                                egui::Button::new(label),
                                            )
                                            .clicked()
                                        {
                                            download_target = Some(item.clone());
                                        }
                                        if installed {
                                            ui.label(
                                                RichText::new("Установлена")
                                                    .size(11.0)
                                                    .color(ACCENT_EMERALD),
                                            );
                                        }
                                    });
                                });
                            });
                        ui.add_space(4.0);
                    }
                });

            ui.add_space(10.0);
            if ui
                .add(egui::Button::new("Закрыть").min_size(Vec2::new(100.0, 32.0)))
                .clicked()
            {
                close = true;
            }
        });

        if trigger_fetch {
            self.dl_status = None;
            self.worker.fetch_piper_catalog_async();
        }
        if trigger_cancel {
            self.worker.cancel_download();
            self.dl_status = Some(("Загрузка отменена пользователем.".to_string(), false));
        }
        if let (Some(voice), Some(dir)) = (download_target, dest_dir) {
            self.dl_status = None;
            self.worker.download_piper_voice_async(voice, dir);
        }
        if close {
            self.show_downloader_modal = false;
        }
    }
}

fn section_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(Color32::from_rgb(21, 29, 38))
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .font(FontId::new(13.0, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            add_contents(ui);
        });
}

impl eframe::App for NexoraVoiceApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_worker_events();
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);

        // Обновляем статус проигрывателя, пока идёт воспроизведение или фоновая задача.
        if self.is_playing() || self.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }

        self.draw_top_bar(ui);
        self.draw_status_bar(ui);
        self.draw_right_sidebar(ui);
        self.draw_center_workspace(ui);
        self.draw_modals(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_all();
        self.persist_config_if_dirty();
    }
}

#[cfg(test)]
mod language_tests {
    use super::has_kazakh_letters;

    #[test]
    fn detects_kazakh_only_letters() {
        assert!(has_kazakh_letters("Сәлем"));
        assert!(has_kazakh_letters("Қазақстан"));
        assert!(has_kazakh_letters("Ңұрсұлтан"));
        assert!(!has_kazakh_letters("Привет, мир! Ёж 123"));
    }
}
