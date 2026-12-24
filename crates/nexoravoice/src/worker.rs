use eframe::egui;
use nexoravoice_core::{
    detect_ffmpeg, detect_player, discover_engines, discover_voices, download_piper_voice_https,
    export_audio_atomic, fetch_catalog_https, synthesize, EngineInfo, OutputFormat, PlayerInfo,
    RemotePiperVoice, SynthesisRequest, SynthesizedAudio, VoiceError, VoiceInfo,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSynthesis {
    Play,
    SavePrompt,
}

pub enum WorkerEvent {
    DiscoveryDone {
        engines: Vec<EngineInfo>,
        voices: Vec<VoiceInfo>,
        player: Option<PlayerInfo>,
        ffmpeg_installed: bool,
    },
    SynthesisDone {
        job_id: u64,
        audio: SynthesizedAudio,
        after: AfterSynthesis,
    },
    SynthesisFailed {
        job_id: u64,
        error: VoiceError,
    },
    Saved {
        path: PathBuf,
        bytes: usize,
        format: OutputFormat,
    },
    OverwriteNeeded {
        path: PathBuf,
        wav_bytes: Vec<u8>,
        format: OutputFormat,
    },
    SaveFailed(VoiceError),
    CatalogLoaded(Vec<RemotePiperVoice>),
    CatalogFailed(VoiceError),
    ModelDownloaded {
        key: String,
        path: PathBuf,
    },
    ModelDownloadFailed(VoiceError),
}

/// Sends a worker result to the UI only while its job is still wanted.
///
/// A job whose cancel flag is set was either cancelled by the user or superseded
/// by a newer job. Its result must not reach the UI, otherwise a late "Cancelled"
/// event would reset the busy state and cancel handle of the newer job.
/// Returns `true` when the message was sent.
fn deliver_unless_cancelled<T>(cancel: &AtomicBool, tx: &Sender<T>, msg: T) -> bool {
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    tx.send(msg).is_ok()
}

pub struct WorkerPool {
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    ctx: egui::Context,
    synth_job_id: u64,
    active_cancel: Option<Arc<AtomicBool>>,
    dl_cancel: Option<Arc<AtomicBool>>,
    discover_busy: bool,
    synth_busy: bool,
    synth_engine_label: Option<String>,
    save_busy: bool,
    dl_busy: bool,
    dl_label: Option<String>,
}

impl WorkerPool {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            ctx,
            synth_job_id: 0,
            active_cancel: None,
            dl_cancel: None,
            discover_busy: false,
            synth_busy: false,
            synth_engine_label: None,
            save_busy: false,
            dl_busy: false,
            dl_label: None,
        }
    }

    pub fn is_download_busy(&self) -> bool {
        self.dl_busy
    }

    pub fn busy_label(&self) -> Option<String> {
        if self.synth_busy {
            let eng = self.synth_engine_label.as_deref().unwrap_or("TTS");
            Some(format!("Синтез речи ({eng})..."))
        } else if self.save_busy {
            Some("Сохранение аудиофайла...".to_string())
        } else if self.dl_busy {
            Some(
                self.dl_label
                    .clone()
                    .unwrap_or_else(|| "Загрузка модели Piper...".to_string()),
            )
        } else if self.discover_busy {
            Some("Поиск локальных движков и голосов...".to_string())
        } else {
            None
        }
    }

    pub fn poll(&mut self) -> Vec<WorkerEvent> {
        let mut events = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                WorkerEvent::DiscoveryDone { .. } => {
                    self.discover_busy = false;
                }
                WorkerEvent::SynthesisDone { job_id, .. }
                | WorkerEvent::SynthesisFailed { job_id, .. } => {
                    if *job_id != self.synth_job_id {
                        continue;
                    }
                    self.synth_busy = false;
                    self.synth_engine_label = None;
                    self.active_cancel = None;
                }
                WorkerEvent::Saved { .. }
                | WorkerEvent::OverwriteNeeded { .. }
                | WorkerEvent::SaveFailed(_) => {
                    self.save_busy = false;
                }
                WorkerEvent::CatalogLoaded(_)
                | WorkerEvent::CatalogFailed(_)
                | WorkerEvent::ModelDownloaded { .. }
                | WorkerEvent::ModelDownloadFailed(_) => {
                    self.dl_busy = false;
                    self.dl_label = None;
                    self.dl_cancel = None;
                }
            }
            events.push(ev);
        }
        events
    }

    pub fn cancel_synthesis(&mut self) {
        if let Some(flag) = self.active_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.synth_job_id = self.synth_job_id.wrapping_add(1);
        self.synth_busy = false;
        self.synth_engine_label = None;
    }

    pub fn cancel_download(&mut self) {
        if let Some(flag) = self.dl_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.dl_busy = false;
        self.dl_label = None;
    }

    pub fn discover_async(&mut self, custom_piper_dirs: Vec<PathBuf>) {
        self.discover_busy = true;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let engines = discover_engines(&custom_piper_dirs);
            let voices = discover_voices(&custom_piper_dirs);
            let player = detect_player();
            let ffmpeg_installed = detect_ffmpeg().is_some();
            let _ = tx.send(WorkerEvent::DiscoveryDone {
                engines,
                voices,
                player,
                ffmpeg_installed,
            });
            ctx.request_repaint();
        });
    }

    pub fn synthesize_async(&mut self, req: SynthesisRequest, after: AfterSynthesis) -> u64 {
        if let Some(prev_flag) = self.active_cancel.take() {
            prev_flag.store(true, Ordering::Relaxed);
        }
        self.synth_job_id = self.synth_job_id.wrapping_add(1);
        let job_id = self.synth_job_id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_cancel = Some(Arc::clone(&cancel));
        self.synth_busy = true;
        self.synth_engine_label = Some(req.voice.engine.display_name().to_string());

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match synthesize(&req, &cancel) {
                Ok(audio) => {
                    let _ = tx.send(WorkerEvent::SynthesisDone {
                        job_id,
                        audio,
                        after,
                    });
                }
                Err(error) => {
                    let _ = tx.send(WorkerEvent::SynthesisFailed { job_id, error });
                }
            }
            ctx.request_repaint();
        });
        job_id
    }

    pub fn save_audio_async(
        &mut self,
        path: PathBuf,
        wav_bytes: Vec<u8>,
        format: OutputFormat,
        allow_overwrite: bool,
    ) {
        self.save_busy = true;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match export_audio_atomic(&path, &wav_bytes, format, allow_overwrite) {
                Ok(bytes) => {
                    let _ = tx.send(WorkerEvent::Saved {
                        path,
                        bytes,
                        format,
                    });
                }
                Err(VoiceError::FileAlreadyExists(p)) => {
                    let _ = tx.send(WorkerEvent::OverwriteNeeded {
                        path: p,
                        wav_bytes,
                        format,
                    });
                }
                Err(err) => {
                    let _ = tx.send(WorkerEvent::SaveFailed(err));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn fetch_piper_catalog_async(&mut self) {
        if let Some(prev) = self.dl_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.dl_cancel = Some(Arc::clone(&cancel));
        self.dl_busy = true;
        self.dl_label = Some("Загрузка каталога моделей Piper...".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match fetch_catalog_https(&cancel) {
                Ok(list) => {
                    deliver_unless_cancelled(
                        &cancel,
                        &tx,
                        WorkerEvent::CatalogLoaded(list),
                    );
                }
                Err(err) => {
                    deliver_unless_cancelled(&cancel, &tx, WorkerEvent::CatalogFailed(err));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn download_piper_voice_async(&mut self, voice: RemotePiperVoice, dest_dir: PathBuf) {
        if let Some(prev) = self.dl_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.dl_cancel = Some(Arc::clone(&cancel));
        self.dl_busy = true;
        self.dl_label = Some(format!("Скачивание модели {}...", voice.key));
        let key = voice.key.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match download_piper_voice_https(&voice, &dest_dir, &cancel) {
                Ok(path) => {
                    deliver_unless_cancelled(
                        &cancel,
                        &tx,
                        WorkerEvent::ModelDownloaded { key, path },
                    );
                }
                Err(err) => {
                    deliver_unless_cancelled(
                        &cancel,
                        &tx,
                        WorkerEvent::ModelDownloadFailed(err),
                    );
                }
            }
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::deliver_unless_cancelled;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;

    #[test]
    fn cancelled_job_result_is_not_delivered() {
        let (tx, rx) = mpsc::channel::<&'static str>();
        let cancel = AtomicBool::new(true);
        assert!(!deliver_unless_cancelled(&cancel, &tx, "late cancel event"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn active_job_result_is_delivered() {
        let (tx, rx) = mpsc::channel::<&'static str>();
        let cancel = AtomicBool::new(false);
        assert!(deliver_unless_cancelled(&cancel, &tx, "done"));
        assert_eq!(rx.try_recv().unwrap(), "done");
    }
}
