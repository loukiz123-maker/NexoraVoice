pub mod config;
pub mod downloader;
pub mod engines;
pub mod error;
pub mod export;
pub mod model;
pub mod journal;
pub mod player;
pub mod wav;

pub use config::{
    config_file_path, load_config, load_config_from, save_config, save_config_to, AppConfig,
};
pub use downloader::{
    default_download_dir, detect_curl, download_piper_voice_https, download_piper_voice_with_curl,
    fetch_catalog_https, fetch_catalog_with_curl, parse_voices_catalog, RemotePiperVoice,
    PIPER_RESOLVE_BASE_URL, PIPER_VOICES_JSON_URL,
};
pub use engines::{discover_engines, discover_voices, reprocess_audio, synthesize};
pub use error::{ErrorCategory, VoiceError, VoiceResult};
pub use export::{detect_ffmpeg, export_audio_atomic, export_audio_with_ffmpeg, OutputFormat};
pub use model::{
    estimate_duration_secs, format_bytes_ru, format_duration_ru, language_label_ru,
    normalize_lang_short, pitch_to_semitones, sanitize_audio_filename, AudioStats, EngineInfo,
    EngineKind, LanguageFilter, SynthesisRequest, SynthesizedAudio, TargetSampleRate, VoiceInfo,
};
pub use player::{
    audio_output_hint, choose_player, detect_all_players, detect_player, start_playback,
    start_playback_with, start_playback_with_player, PlaybackHandle, PlayerInfo, PlayerKind,
};
pub use wav::{
    compute_waveform_buckets, encode_pcm16_processed, encode_pcm16_with_volume, generate_sine_wav,
    parse_wav, pitch_shift_wsola, resample_linear, save_wav_atomic, DecodedWav,
};
