pub mod config;
pub mod engines;
pub mod error;
pub mod model;
pub mod player;
pub mod wav;

pub use config::{config_file_path, load_config, load_config_from, save_config, save_config_to, AppConfig};
pub use engines::{discover_engines, discover_voices, reprocess_audio, synthesize};
pub use error::{VoiceError, VoiceResult};
pub use model::{
    estimate_duration_secs, format_bytes_ru, format_duration_ru, language_label_ru,
    normalize_lang_short, sanitize_audio_filename, AudioStats, EngineInfo, EngineKind,
    LanguageFilter, SynthesisRequest, SynthesizedAudio, TargetSampleRate, VoiceInfo,
};
pub use player::{detect_player, start_playback, PlaybackHandle, PlayerInfo, PlayerKind};
pub use wav::{
    compute_waveform_buckets, encode_pcm16_processed, encode_pcm16_with_volume,
    generate_sine_wav, parse_wav, resample_linear, save_wav_atomic, DecodedWav,
};
