pub mod espeak;
pub mod piper;

use crate::error::{VoiceError, VoiceResult};
use crate::model::{
    EngineInfo, EngineKind, SynthesisRequest, SynthesizedAudio, TargetSampleRate, VoiceInfo,
};
use crate::wav::{encode_pcm16_processed, parse_wav};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

pub fn discover_engines(custom_piper_dirs: &[PathBuf]) -> Vec<EngineInfo> {
    vec![espeak::probe_engine(), piper::probe_engine(custom_piper_dirs)]
}

pub fn discover_voices(custom_piper_dirs: &[PathBuf]) -> Vec<VoiceInfo> {
    let mut voices = Vec::new();
    // Показываем голоса Piper только если сам движок Piper действительно установлен.
    if piper::find_command().is_some() {
        voices.extend(piper::scan_voices(custom_piper_dirs));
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
    };
    let decoded = parse_wav(&raw_wav)?;
    let (wav_bytes, stats) = encode_pcm16_processed(
        &decoded,
        req.clamped_volume(),
        req.normalize_peak,
        req.target_sample_rate.as_opt_hz(),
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
/// нормализации или целевой частоты дискретизации (без повторного вызова движка TTS).
pub fn reprocess_audio(
    audio: &SynthesizedAudio,
    volume: f32,
    normalize_peak: bool,
    target_sample_rate: TargetSampleRate,
) -> SynthesizedAudio {
    let (wav_bytes, stats) = encode_pcm16_processed(
        &audio.raw_decoded,
        volume,
        normalize_peak,
        target_sample_rate.as_opt_hz(),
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
