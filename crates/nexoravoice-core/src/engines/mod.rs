pub mod espeak;
pub mod piper;
pub mod rhvoice;

use crate::error::{VoiceError, VoiceResult};
use crate::model::{
    pitch_to_semitones, EngineInfo, EngineKind, SynthesisRequest, SynthesizedAudio,
    TargetSampleRate, VoiceInfo,
};
use crate::wav::{encode_pcm16_processed, parse_wav};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Приватный временный каталог (0700) для файлов обмена с движком.
///
/// Каталог создаётся через `create_dir`: он атомарно завершается ошибкой, если путь уже занят
/// (в том числе симлинком), поэтому чужой пользователь не может подменить файлы внутри.
/// Каталог и всё его содержимое удаляются при выходе из области видимости.
pub(crate) struct TempWorkDir(std::path::PathBuf);

impl TempWorkDir {
    pub(crate) fn create(prefix: &str) -> VoiceResult<Self> {
        let base = std::env::temp_dir();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for attempt in 0..32u32 {
            let dir = base.join(format!("{prefix}-{}-{stamp}-{attempt}", std::process::id()));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(VoiceError::Io {
                        context: "Не удалось создать временный каталог".to_string(),
                        message: e.to_string(),
                    });
                }
            }
        }
        Err(VoiceError::Io {
            context: "Не удалось создать временный каталог".to_string(),
            message: "все варианты имени заняты".to_string(),
        })
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempWorkDir {
    fn drop(&mut self) {
        // remove_dir_all не переходит по симлинкам: удаляется только сам каталог и его содержимое.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn discover_engines(custom_piper_dirs: &[PathBuf]) -> Vec<EngineInfo> {
    vec![
        espeak::probe_engine(),
        piper::probe_engine(custom_piper_dirs),
        rhvoice::probe_engine(),
    ]
}

pub fn discover_voices(custom_piper_dirs: &[PathBuf]) -> Vec<VoiceInfo> {
    let mut voices = Vec::new();
    // Показываем голоса Piper и RHVoice только если соответствующий движок действительно установлен.
    if piper::find_command().is_some() {
        voices.extend(piper::scan_voices(custom_piper_dirs));
    }
    if rhvoice::find_binary().is_some() {
        voices.extend(rhvoice::scan_voices());
    }
    if let Ok(es_voices) = espeak::list_voices() {
        voices.extend(es_voices);
    }
    voices
}

pub fn synthesize(req: &SynthesisRequest, cancel: &AtomicBool) -> VoiceResult<SynthesizedAudio> {
    if req.text.trim().is_empty() {
        return Err(VoiceError::EmptyText);
    }
    let raw_wav = match req.voice.engine {
        EngineKind::EspeakNg => espeak::synthesize_raw_wav(req, cancel)?,
        EngineKind::Piper => piper::synthesize_raw_wav(req, cancel)?,
        EngineKind::RhVoice => rhvoice::synthesize_raw_wav(req, cancel)?,
    };
    let decoded = parse_wav(&raw_wav)?;
    // Для espeak-ng и RHVoice высота тона применяется нативно в движке; для Piper — через WSOLA DSP.
    let pitch_st = if req.voice.engine.uses_dsp_pitch() {
        pitch_to_semitones(req.clamped_pitch())
    } else {
        0.0
    };
    let (wav_bytes, stats) = encode_pcm16_processed(
        &decoded,
        req.clamped_volume(),
        req.normalize_peak,
        req.target_sample_rate.as_opt_hz(),
        pitch_st,
        120,
    );
    Ok(SynthesizedAudio {
        wav_bytes,
        stats,
        voice_id: req.voice.id.clone(),
        voice_label: req.voice.list_label(),
        engine: req.voice.engine,
        raw_decoded: decoded,
    })
}

/// Мгновенно пересобирает WAV из сохранённых исходных сэмплов при изменении громкости,
/// нормализации, целевой частоты дискретизации или DSP-сдвига высоты тона для Piper.
pub fn reprocess_audio(
    audio: &SynthesizedAudio,
    volume: f32,
    normalize_peak: bool,
    target_sample_rate: TargetSampleRate,
    pitch: u8,
) -> SynthesizedAudio {
    let pitch_st = if audio.engine.uses_dsp_pitch() {
        pitch_to_semitones(pitch)
    } else {
        0.0
    };
    let (wav_bytes, stats) = encode_pcm16_processed(
        &audio.raw_decoded,
        volume,
        normalize_peak,
        target_sample_rate.as_opt_hz(),
        pitch_st,
        120,
    );
    SynthesizedAudio {
        wav_bytes,
        stats,
        voice_id: audio.voice_id.clone(),
        voice_label: audio.voice_label.clone(),
        engine: audio.engine,
        raw_decoded: audio.raw_decoded.clone(),
    }
}

#[cfg(test)]
mod temp_work_dir_tests {
    use super::TempWorkDir;

    #[test]
    fn creates_private_dir_and_removes_it_on_drop() {
        let path = {
            let work = TempWorkDir::create("nexoravoice-unit").unwrap();
            let p = work.path().to_path_buf();
            assert!(p.is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700);
            }
            p
        };
        assert!(!path.exists());
    }
}
