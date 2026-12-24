use crate::engines::espeak::which_in_path;
use crate::error::{VoiceError, VoiceResult};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static PLAY_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// A player that cannot reach the audio server exits almost at once. Playback is only
/// reported as started after this window has passed without the player exiting.
const EARLY_EXIT_WINDOW: Duration = Duration::from_millis(300);
/// Upper bound for the stderr text kept from a player process.
const STDERR_CAP: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerKind {
    PwPlay,
    Paplay,
    Aplay,
    Ffplay,
}

impl PlayerKind {
    /// Players in automatic-selection priority order.
    pub fn all() -> [PlayerKind; 4] {
        [Self::PwPlay, Self::Paplay, Self::Aplay, Self::Ffplay]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::PwPlay => "pw-play (PipeWire)",
            Self::Paplay => "paplay (PulseAudio)",
            Self::Aplay => "aplay (ALSA)",
            Self::Ffplay => "ffplay (FFmpeg)",
        }
    }

    /// Stable identifier stored in the config file. Also the executable name.
    pub fn id(self) -> &'static str {
        match self {
            Self::PwPlay => "pw-play",
            Self::Paplay => "paplay",
            Self::Aplay => "aplay",
            Self::Ffplay => "ffplay",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::all().into_iter().find(|k| k.id() == id)
    }
}

#[derive(Debug, Clone)]
pub struct PlayerInfo {
    pub kind: PlayerKind,
    pub path: PathBuf,
}

/// Every player executable found on PATH, in automatic-selection priority order.
pub fn detect_all_players() -> Vec<PlayerInfo> {
    PlayerKind::all()
        .into_iter()
        .filter_map(|kind| which_in_path(kind.id()).map(|path| PlayerInfo { kind, path }))
        .collect()
}

/// The player that automatic selection would use.
pub fn detect_player() -> Option<PlayerInfo> {
    detect_all_players().into_iter().next()
}

/// Chooses the preferred player when it is actually installed, otherwise the first
/// available one. Returns `None` only when no player is installed.
pub fn choose_player(
    preferred: Option<PlayerKind>,
    available: &[PlayerInfo],
) -> Option<PlayerInfo> {
    preferred
        .and_then(|kind| available.iter().find(|p| p.kind == kind).cloned())
        .or_else(|| available.first().cloned())
}

/// Human-readable next step for an audio output failure, based on the player's stderr.
pub fn audio_output_hint(stderr: &str) -> &'static str {
    let s = stderr.to_lowercase();
    if s.contains("connection refused")
        || s.contains("connection failure")
        || s.contains("failed to connect")
        || s.contains("pipewire")
        || s.contains("pulse")
        || s.contains("host is down")
    {
        "Звуковой сервер недоступен. Проверьте, что PipeWire запущен (systemctl --user status pipewire) \
         и установлены пакеты pipewire и pipewire-audio (Arch/CachyOS: sudo pacman -S --needed pipewire pipewire-audio)."
    } else if s.contains("no such device")
        || s.contains("device or resource busy")
        || s.contains("cannot open audio device")
        || s.contains("unknown pcm")
    {
        "Выходное аудиоустройство недоступно или занято. Выберите другое устройство вывода в настройках KDE Plasma \
         или закройте программу, которая его занимает."
    } else {
        "Плеер завершился с ошибкой. Попробуйте другой аудиоплеер в настройках программы или проверьте звук в системе."
    }
}

struct PlaybackInner {
    player_name: String,
    child: Mutex<Option<Child>>,
    temp_path: Mutex<Option<PathBuf>>,
    stderr: Arc<Mutex<String>>,
    stopped: AtomicBool,
    failure: Mutex<Option<VoiceError>>,
}

impl PlaybackInner {
    fn remove_temp(&self) {
        if let Ok(mut guard) = self.temp_path.lock() {
            if let Some(p) = guard.take() {
                let _ = fs::remove_file(p);
            }
        }
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut ch) = guard.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
        }
        self.remove_temp();
    }

    fn is_finished(&self) -> bool {
        let Ok(mut guard) = self.child.lock() else {
            return true;
        };
        let Some(ch) = guard.as_mut() else {
            return true;
        };
        match ch.try_wait() {
            Ok(None) => false,
            Ok(Some(status)) => {
                *guard = None;
                drop(guard);
                if !status.success() && !self.stopped.load(Ordering::Relaxed) {
                    // Let the reader thread collect the last bytes before reading them.
                    thread::sleep(Duration::from_millis(50));
                    let stderr = read_stderr(&self.stderr);
                    if let Ok(mut f) = self.failure.lock() {
                        *f = Some(VoiceError::AudioOutputFailed {
                            player: self.player_name.clone(),
                            exit_code: status.code(),
                            stderr,
                        });
                    }
                }
                self.remove_temp();
                true
            }
            Err(_) => {
                if let Some(mut ch) = guard.take() {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                drop(guard);
                self.remove_temp();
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

    /// The error that ended playback early, if the player exited with a failure
    /// without being stopped by the user.
    pub fn failure(&self) -> Option<VoiceError> {
        self.inner.failure.lock().ok().and_then(|f| f.clone())
    }
}

fn read_stderr(sink: &Arc<Mutex<String>>) -> String {
    sink.lock().map(|s| s.clone()).unwrap_or_default()
}

fn new_handle(
    player_name: String,
    child: Option<Child>,
    temp_path: Option<PathBuf>,
    stderr: Arc<Mutex<String>>,
) -> PlaybackHandle {
    PlaybackHandle {
        inner: Arc::new(PlaybackInner {
            player_name,
            child: Mutex::new(child),
            temp_path: Mutex::new(temp_path),
            stderr,
            stopped: AtomicBool::new(false),
            failure: Mutex::new(None),
        }),
    }
}

fn write_temp_wav(wav_bytes: &[u8]) -> VoiceResult<PathBuf> {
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
    Ok(temp_path)
}

/// Starts playback with the first installed player (automatic selection).
pub fn start_playback(wav_bytes: &[u8]) -> VoiceResult<(PlaybackHandle, PlayerKind)> {
    start_playback_with(wav_bytes, None)
}

/// Starts playback with `preferred` when it is installed, otherwise with automatic selection.
pub fn start_playback_with(
    wav_bytes: &[u8],
    preferred: Option<PlayerKind>,
) -> VoiceResult<(PlaybackHandle, PlayerKind)> {
    let available = detect_all_players();
    let player = choose_player(preferred, &available).ok_or(VoiceError::NoAudioPlayer)?;
    start_playback_with_player(wav_bytes, &player)
}

/// Starts playback with one specific player executable.
///
/// The player's stderr is collected. If the player exits with an error inside the early
/// window, the error is returned right away (so the UI never shows "playing" for a
/// player that failed). A later failure is available through [`PlaybackHandle::failure`].
/// The temporary WAV file is removed on early failure, on stop, on completion and on drop.
pub fn start_playback_with_player(
    wav_bytes: &[u8],
    player: &PlayerInfo,
) -> VoiceResult<(PlaybackHandle, PlayerKind)> {
    let temp_path = write_temp_wav(wav_bytes)?;
    let mut child = match spawn_player(player, &temp_path) {
        Ok(child) => child,
        Err(e) => {
            let _ = fs::remove_file(&temp_path);
            return Err(VoiceError::ProcessFailed {
                program: player.kind.id().to_string(),
                message: e.to_string(),
            });
        }
    };

    let stderr = Arc::new(Mutex::new(String::new()));
    if let Some(mut pipe) = child.stderr.take() {
        let sink = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if let Ok(mut buf) = sink.lock() {
                            if buf.len() < STDERR_CAP {
                                buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
                            }
                        }
                    }
                }
            }
        });
    }

    let player_name = player.kind.name().to_string();
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                // Give the reader thread a moment to collect the last bytes.
                thread::sleep(Duration::from_millis(50));
                let text = read_stderr(&stderr);
                let _ = fs::remove_file(&temp_path);
                if status.success() {
                    // Very short audio can finish inside the window: nothing went wrong.
                    let handle = new_handle(player_name, None, None, stderr);
                    return Ok((handle, player.kind));
                }
                return Err(VoiceError::AudioOutputFailed {
                    player: player_name,
                    exit_code: status.code(),
                    stderr: text,
                });
            }
            Ok(None) => {
                if started.elapsed() >= EARLY_EXIT_WINDOW {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&temp_path);
                return Err(VoiceError::ProcessFailed {
                    program: player.kind.id().to_string(),
                    message: e.to_string(),
                });
            }
        }
    }

    let handle = new_handle(player_name, Some(child), Some(temp_path), stderr);
    Ok((handle, player.kind))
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
                .arg("error")
                .arg(path);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
}
