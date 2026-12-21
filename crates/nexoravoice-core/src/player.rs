use crate::engines::espeak::which_in_path;
use crate::error::{VoiceError, VoiceResult};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

static PLAY_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerKind {
    PwPlay,
    Paplay,
    Aplay,
    Ffplay,
}

impl PlayerKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::PwPlay => "pw-play (PipeWire)",
            Self::Paplay => "paplay (PulseAudio)",
            Self::Aplay => "aplay (ALSA)",
            Self::Ffplay => "ffplay (FFmpeg)",
        }
    }

    fn bin(self) -> &'static str {
        match self {
            Self::PwPlay => "pw-play",
            Self::Paplay => "paplay",
            Self::Aplay => "aplay",
            Self::Ffplay => "ffplay",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayerInfo {
    pub kind: PlayerKind,
    pub path: PathBuf,
}

pub fn detect_player() -> Option<PlayerInfo> {
    for kind in [
        PlayerKind::PwPlay,
        PlayerKind::Paplay,
        PlayerKind::Aplay,
        PlayerKind::Ffplay,
    ] {
        if let Some(path) = which_in_path(kind.bin()) {
            return Some(PlayerInfo { kind, path });
        }
    }
    None
}

struct PlaybackInner {
    child: Mutex<Option<Child>>,
    temp_path: Mutex<Option<PathBuf>>,
}

impl PlaybackInner {
    fn stop(&self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut ch) = guard.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
        }
        if let Ok(mut guard) = self.temp_path.lock() {
            if let Some(p) = guard.take() {
                let _ = fs::remove_file(p);
            }
        }
    }

    fn is_finished(&self) -> bool {
        let Ok(mut guard) = self.child.lock() else {
            return true;
        };
        let Some(ch) = guard.as_mut() else {
            return true;
        };
        match ch.try_wait() {
            Ok(Some(_)) => {
                *guard = None;
                if let Ok(mut pguard) = self.temp_path.lock() {
                    if let Some(p) = pguard.take() {
                        let _ = fs::remove_file(p);
                    }
                }
                true
            }
            Ok(None) => false,
            Err(_) => {
                if let Some(mut ch) = guard.take() {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                if let Ok(mut pguard) = self.temp_path.lock() {
                    if let Some(p) = pguard.take() {
                        let _ = fs::remove_file(p);
                    }
                }
                true
            }
        }
    }
}

impl Drop for PlaybackInner {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
pub struct PlaybackHandle {
    inner: Arc<PlaybackInner>,
}

impl PlaybackHandle {
    pub fn stop(&self) {
        self.inner.stop();
    }

    pub fn is_finished(&self) -> bool {
        self.inner.is_finished()
    }
}

pub fn start_playback(wav_bytes: &[u8]) -> VoiceResult<(PlaybackHandle, PlayerKind)> {
    let player = detect_player().ok_or(VoiceError::NoAudioPlayer)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = PLAY_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = std::env::temp_dir().join(format!(
        "nexoravoice-play-{}-{stamp}-{seq}.wav",
        std::process::id()
    ));
    fs::write(&temp_path, wav_bytes).map_err(|e| VoiceError::Io {
        context: "Не удалось создать временный аудиофайл для воспроизведения".to_string(),
        message: e.to_string(),
    })?;

    let child = spawn_player(&player, &temp_path).map_err(|e| {
        let _ = fs::remove_file(&temp_path);
        VoiceError::ProcessFailed {
            program: player.kind.bin().to_string(),
            message: e.to_string(),
        }
    })?;

    Ok((
        PlaybackHandle {
            inner: Arc::new(PlaybackInner {
                child: Mutex::new(Some(child)),
                temp_path: Mutex::new(Some(temp_path)),
            }),
        },
        player.kind,
    ))
}

fn spawn_player(player: &PlayerInfo, path: &Path) -> std::io::Result<Child> {
    let mut cmd = Command::new(&player.path);
    match player.kind {
        PlayerKind::PwPlay | PlayerKind::Paplay | PlayerKind::Aplay => {
            cmd.arg(path);
        }
        PlayerKind::Ffplay => {
            cmd.arg("-nodisp")
                .arg("-autoexit")
                .arg("-loglevel")
                .arg("quiet")
                .arg(path);
        }
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}
