use eframe::egui;
use nexoravoice_core::{
    detect_player, discover_engines, discover_voices, save_wav_atomic, synthesize, EngineInfo,
    PlayerInfo, SynthesisRequest, SynthesizedAudio, VoiceError, VoiceInfo,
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
    },
    SynthesisDone {
        audio: SynthesizedAudio,
        after: AfterSynthesis,
    },
    SynthesisFailed(VoiceError),
    Saved {
        path: PathBuf,
        bytes: usize,
    },
    OverwriteNeeded {
        path: PathBuf,
    },
    SaveFailed(VoiceError),
}

pub struct WorkerPool {
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    ctx: egui::Context,
    cancel_flag: Arc<AtomicBool>,
    pub busy_label: Option<String>,
}

impl WorkerPool {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            ctx,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            busy_label: None,
        }
    }

    pub fn poll(&mut self) -> Vec<WorkerEvent> {
        let mut events = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                WorkerEvent::DiscoveryDone { .. }
                | WorkerEvent::SynthesisDone { .. }
                | WorkerEvent::SynthesisFailed(_)
                | WorkerEvent::Saved { .. }
                | WorkerEvent::OverwriteNeeded { .. }
                | WorkerEvent::SaveFailed(_) => {
                    self.busy_label = None;
                }
            }
            events.push(ev);
        }
        events
    }

    pub fn cancel_synthesis(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    pub fn discover_async(&mut self, custom_piper_dirs: Vec<PathBuf>) {
        self.busy_label = Some("Поиск локальных движков и голосов...".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let engines = discover_engines(&custom_piper_dirs);
            let voices = discover_voices(&custom_piper_dirs);
            let player = detect_player();
            let _ = tx.send(WorkerEvent::DiscoveryDone {
                engines,
                voices,
                player,
            });
            ctx.request_repaint();
        });
    }

    pub fn synthesize_async(&mut self, req: SynthesisRequest, after: AfterSynthesis) {
        self.cancel_flag.store(false, Ordering::Relaxed);
        let cancel = Arc::clone(&self.cancel_flag);
        self.busy_label = Some(format!(
            "Синтез речи ({})...",
            req.voice.engine.display_name()
        ));
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            match synthesize(&req, &cancel) {
                Ok(audio) => {
                    let _ = tx.send(WorkerEvent::SynthesisDone { audio, after });
                }
                Err(err) => {
                    let _ = tx.send(WorkerEvent::SynthesisFailed(err));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn save_wav_async(&mut self, path: PathBuf, wav_bytes: Vec<u8>, allow_overwrite: bool) {
        self.busy_label = Some("Сохранение WAV-файла...".to_string());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let len = wav_bytes.len();
            match save_wav_atomic(&path, &wav_bytes, allow_overwrite) {
                Ok(()) => {
                    let _ = tx.send(WorkerEvent::Saved { path, bytes: len });
                }
                Err(VoiceError::FileAlreadyExists(p)) => {
                    let _ = tx.send(WorkerEvent::OverwriteNeeded { path: p });
                }
                Err(err) => {
                    let _ = tx.send(WorkerEvent::SaveFailed(err));
                }
            }
            ctx.request_repaint();
        });
    }
}
