use nexoravoice_core::engines::{espeak, piper, rhvoice};
use nexoravoice_core::{
    compute_waveform_buckets, detect_curl, detect_ffmpeg, download_piper_voice_with_curl,
    encode_pcm16_processed, encode_pcm16_with_volume, estimate_duration_secs, export_audio_atomic,
    fetch_catalog_with_curl, generate_sine_wav, load_config_from, normalize_lang_short,
    parse_voices_catalog, parse_wav, pitch_shift_wsola, reprocess_audio, resample_linear,
    sanitize_audio_filename, save_config_to, save_wav_atomic, synthesize, AppConfig, DecodedWav,
    EngineKind, LanguageFilter, OutputFormat, SynthesisRequest, TargetSampleRate, VoiceError,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn wav_roundtrip_extra_chunks_and_corrupt_rejection() {
    let raw = generate_sine_wav(22050, 440.0, 0.25, 0.5);
    let decoded = parse_wav(&raw).expect("valid pcm16 wav");
    assert_eq!(decoded.sample_rate, 22050);
    assert_eq!(decoded.channels, 1);
    assert_eq!(decoded.samples.len(), 5513);

    // Вставляем дополнительный LIST/JUNK чанк перед data, проверяем устойчивость парсера.
    let mut with_junk = Vec::new();
    with_junk.extend_from_slice(&raw[0..36]);
    with_junk.extend_from_slice(b"JUNK");
    with_junk.extend_from_slice(&4u32.to_le_bytes());
    with_junk.extend_from_slice(b"abcd");
    with_junk.extend_from_slice(&raw[36..]);
    let riff_size = (with_junk.len() - 8) as u32;
    with_junk[4..8].copy_from_slice(&riff_size.to_le_bytes());
    let decoded_junk = parse_wav(&with_junk).expect("wav with extra JUNK chunk");
    assert_eq!(decoded_junk.samples.len(), decoded.samples.len());

    // Повреждённые и обрезанные файлы отклоняются с понятной ошибкой.
    assert!(matches!(
        parse_wav(b"not a wav"),
        Err(VoiceError::InvalidWav(_))
    ));
    assert!(matches!(
        parse_wav(&raw[..20]),
        Err(VoiceError::InvalidWav(_))
    ));
    assert!(matches!(
        parse_wav(&raw[..raw.len() - 10]),
        Err(VoiceError::InvalidWav(_))
    ));
}

#[test]
fn wav_float32_parsing() {
    let sr = 16000u32;
    let samples = [0.0_f32, 0.25, -0.5, 0.75, -0.25, 0.0];
    let data_len = (samples.len() * 4) as u32;
    let mut buf = Vec::new();
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&sr.to_le_bytes());
    buf.extend_from_slice(&(sr * 4).to_le_bytes());
    buf.extend_from_slice(&4u16.to_le_bytes());
    buf.extend_from_slice(&32u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }

    let decoded = parse_wav(&buf).expect("valid float32 wav");
    assert_eq!(decoded.sample_rate, 16000);
    assert_eq!(decoded.samples.len(), samples.len());
    assert!((decoded.samples[3] - 0.75).abs() < 1e-5);
}

#[test]
fn volume_scaling_clipping_detection_and_waveform() {
    let raw = generate_sine_wav(16000, 440.0, 0.2, 0.6);
    let decoded = parse_wav(&raw).unwrap();

    let (silent_wav, silent_stats) = encode_pcm16_with_volume(&decoded, 0.0, 32);
    assert!(silent_wav.len() > 44);
    assert_eq!(silent_stats.peak_abs, 0.0);
    assert_eq!(silent_stats.clipped_samples, 0);
    assert_eq!(silent_stats.waveform.len(), 32);

    let (_, normal_stats) = encode_pcm16_with_volume(&decoded, 1.0, 64);
    assert!((normal_stats.peak_abs - 0.6).abs() < 0.02);
    assert_eq!(normal_stats.clipped_samples, 0);
    assert_eq!(normal_stats.waveform.len(), 64);

    let (_, boosted_stats) = encode_pcm16_with_volume(&decoded, 2.0, 64);
    assert_eq!(boosted_stats.peak_abs, 1.0);
    assert!(boosted_stats.clipped_samples > 0);

    let buckets = compute_waveform_buckets(&[0.1, 0.9, 0.2, 0.3], 2);
    assert_eq!(buckets.len(), 2);
    assert!((buckets[0] - 0.9).abs() < 1e-5);
    assert!((buckets[1] - 0.3).abs() < 1e-5);
}

#[test]
fn atomic_save_and_overwrite_guard() {
    let tmp = TempDir::new("nexoravoice-save");
    let target = tmp.0.join("nested").join("voice.wav");
    let wav1 = generate_sine_wav(16000, 300.0, 0.1, 0.4);
    let wav2 = generate_sine_wav(16000, 600.0, 0.2, 0.4);

    save_wav_atomic(&target, &wav1, false).expect("initial save");
    assert_eq!(fs::read(&target).unwrap(), wav1);

    let err = save_wav_atomic(&target, &wav2, false).unwrap_err();
    assert!(matches!(err, VoiceError::FileAlreadyExists(_)));
    assert_eq!(fs::read(&target).unwrap(), wav1);

    save_wav_atomic(&target, &wav2, true).expect("confirmed overwrite");
    assert_eq!(fs::read(&target).unwrap(), wav2);
}

#[test]
fn espeak_voices_table_parser_ru_kk_and_notes() {
    let sample = "\
Pty Language       Age/Gender VoiceName          File                 Other Languages
 5  kk             --/M      Kazakh             trk/kk
 5  ru             --/M      Russian            zle/ru
 2  ru-lv          --/M      Russian_(Latvia)   zle/ru-LV
 2  en-us          --/M      English_(America)  gmw/en-US            (en 2)
 5  badline
";
    let voices = espeak::parse_voices_table(sample);
    assert_eq!(voices.len(), 4);
    assert_eq!(voices[0].lang_code, "ru");
    assert_eq!(voices[0].lang_short, "ru");
    assert_eq!(voices[1].lang_code, "kk");
    assert_eq!(voices[1].lang_short, "kk");
    assert!(voices[1]
        .status_note
        .as_deref()
        .is_some_and(|n| n.contains("testing")));
    assert_eq!(voices[2].lang_code, "ru-lv");
    assert_eq!(voices[3].display_name, "English (America)");
    assert!(LanguageFilter::Russian.matches(&voices[0].lang_short));
    assert!(LanguageFilter::Kazakh.matches(&voices[1].lang_short));
    assert!(!LanguageFilter::Kazakh.matches(&voices[0].lang_short));
}

#[test]
fn piper_voice_scanner_single_multi_corrupt_and_license_honesty() {
    let tmp = TempDir::new("nexoravoice-piper");

    // 1. Валидная модель без MODEL_CARD — не должна обещать коммерческую лицензию.
    let kk_onnx = tmp.0.join("kk_KZ-sample-high.onnx");
    let kk_json = tmp.0.join("kk_KZ-sample-high.onnx.json");
    fs::write(&kk_onnx, b"dummy").unwrap();
    fs::write(
        &kk_json,
        r#"{
            "audio": { "sample_rate": 22050, "quality": "high" },
            "language": { "code": "kk_KZ", "name_native": "Қазақша" },
            "dataset": "issai-test",
            "num_speakers": 1,
            "inference": { "length_scale": 1.0 }
        }"#,
    )
    .unwrap();

    // 2. Многодикторная модель с MODEL_CARD.
    let ru_dir = tmp.0.join("ru");
    fs::create_dir_all(&ru_dir).unwrap();
    let ru_onnx = ru_dir.join("ru_RU-multi-medium.onnx");
    let ru_json = ru_dir.join("ru_RU-multi-medium.onnx.json");
    let ru_card = ru_dir.join("MODEL_CARD");
    fs::write(&ru_onnx, b"dummy").unwrap();
    fs::write(
        &ru_json,
        r#"{
            "audio": { "sample_rate": 22050 },
            "language": { "code": "ru_RU", "name_native": "Русский" },
            "dataset": "rus-multi",
            "num_speakers": 2,
            "speaker_id_map": { "irina": 0, "dmitri": 1 }
        }"#,
    )
    .unwrap();
    fs::write(&ru_card, "## Dataset\n* License: CC BY 4.0\n").unwrap();

    // 3. Модель без .onnx.json и модель с повреждённым JSON — должны безопасно пропускаться.
    fs::write(tmp.0.join("orphan.onnx"), b"dummy").unwrap();
    fs::write(tmp.0.join("broken.onnx"), b"dummy").unwrap();
    fs::write(tmp.0.join("broken.onnx.json"), b"{not json").unwrap();

    let voices = piper::scan_voices_in_dirs(std::slice::from_ref(&tmp.0));
    assert_eq!(voices.len(), 3);
    assert_eq!(voices[0].lang_short, "ru");
    assert!(voices[0].license_note.contains("CC BY 4.0"));
    assert_eq!(voices[0].speaker_id, Some(1));
    assert_eq!(voices[1].speaker_id, Some(0));
    assert_eq!(voices[2].lang_short, "kk");
    assert!(voices[2].license_note.contains("MODEL_CARD не найден"));
    assert_eq!(voices[2].quality_label, "Нейросеть (high)");
}

#[test]
fn config_roundtrip_and_helpers() {
    let tmp = TempDir::new("nexoravoice-cfg");
    let cfg_path = tmp.0.join("config.json");
    let cfg = AppConfig {
        last_engine: Some(EngineKind::EspeakNg),
        last_voice_id: Some("espeak-ng:ru".to_string()),
        speed: 1.25,
        volume: 0.9,
        pitch: 58,
        normalize_peak: true,
        target_sample_rate: TargetSampleRate::Hz48000,
        output_format: OutputFormat::Flac,
        favorite_voices: vec!["espeak-ng:ru".to_string(), "espeak-ng:kk".to_string()],
        last_export_dir: Some(PathBuf::from("/tmp/export")),
        custom_piper_dirs: vec![PathBuf::from("/tmp/voices")],
        preferred_player: Some("aplay".to_string()),
    };
    save_config_to(&cfg_path, &cfg).expect("save config");
    let loaded = load_config_from(&cfg_path);
    assert_eq!(loaded.last_engine, Some(EngineKind::EspeakNg));
    assert_eq!(loaded.last_voice_id.as_deref(), Some("espeak-ng:ru"));
    assert!((loaded.speed - 1.25).abs() < 1e-5);
    assert!((loaded.volume - 0.9).abs() < 1e-5);
    assert_eq!(loaded.pitch, 58);
    assert!(loaded.normalize_peak);
    assert_eq!(loaded.target_sample_rate, TargetSampleRate::Hz48000);
    assert_eq!(loaded.output_format, OutputFormat::Flac);
    assert_eq!(loaded.preferred_player.as_deref(), Some("aplay"));
    assert_eq!(loaded.favorite_voices.len(), 2);

    // Обратная совместимость со старым форматом конфига без новых полей.
    let legacy_path = tmp.0.join("legacy.json");
    fs::write(&legacy_path, r#"{"speed": 1.1, "volume": 0.8}"#).unwrap();
    let legacy = load_config_from(&legacy_path);
    assert!(!legacy.normalize_peak);
    assert_eq!(legacy.target_sample_rate, TargetSampleRate::Native);
    assert_eq!(legacy.output_format, OutputFormat::Wav);
    assert!(legacy.favorite_voices.is_empty());

    assert_eq!(normalize_lang_short("ru_RU"), "ru");
    assert_eq!(normalize_lang_short("kk-KZ"), "kk");
    assert_eq!(sanitize_audio_filename("a/b:c*?\"<>|"), "a_b_c______");
    assert_eq!(sanitize_audio_filename("   "), "nexoravoice-audio");
    assert!(estimate_duration_secs("Привет, мир!", 1.0) > 0.3);
}

#[test]
fn normalized_output_does_not_clip_at_high_volume() {
    // Нормализация ставит пик на −1 dBFS; громкость 2.0 не должна вывести его за 0 dBFS.
    let decoded = DecodedWav {
        sample_rate: 8000,
        channels: 1,
        samples: vec![0.0, 0.3, -0.6, 0.6, 0.2, -0.1],
    };
    let (_, stats) = encode_pcm16_processed(&decoded, 2.0, true, None, 0.0, 16);
    assert_eq!(stats.clipped_samples, 0);
    assert!(stats.peak_dbfs <= 0.0, "got {} dBFS", stats.peak_dbfs);

    // Без нормализации громкость 2.0 по-прежнему усиливает и клиппит (поведение не меняется).
    let (_, raw_stats) = encode_pcm16_processed(&decoded, 2.0, false, None, 0.0, 16);
    assert!(raw_stats.clipped_samples > 0);
}

#[test]
fn peak_normalization_and_linear_resampling() {
    // Тихий сигнал (−20 dBFS = амплитуда 0.1) должен нормализоваться примерно к −1.0 dBFS.
    let quiet = generate_sine_wav(22050, 440.0, 0.2, 0.1);
    let decoded = parse_wav(&quiet).unwrap();
    let (_, stats_norm) = encode_pcm16_processed(&decoded, 1.0, true, None, 0.0, 40);
    assert!(
        (stats_norm.peak_dbfs - (-1.0)).abs() < 0.2,
        "got {} dBFS",
        stats_norm.peak_dbfs
    );
    assert_eq!(stats_norm.clipped_samples, 0);

    // Тишина остаётся тишиной (не делится на ноль и не усиливает шум).
    let silence = DecodedWav {
        sample_rate: 16000,
        channels: 1,
        samples: vec![0.0; 1600],
    };
    let (_, stats_sil) = encode_pcm16_processed(&silence, 1.0, true, Some(48000), 0.0, 16);
    assert_eq!(stats_sil.sample_rate, 48000);
    assert_eq!(stats_sil.peak_abs, 0.0);
    assert_eq!(stats_sil.frames, 4800);

    // Линейная передискретизация 22050 -> 48000 Гц сохраняет длительность и число каналов.
    let stereo = DecodedWav {
        sample_rate: 22050,
        channels: 2,
        samples: (0..4410)
            .map(|i| if i % 2 == 0 { 0.25 } else { -0.25 })
            .collect(),
    };
    let up = resample_linear(&stereo, 48000);
    assert_eq!(up.sample_rate, 48000);
    assert_eq!(up.channels, 2);
    let dur_in = (stereo.samples.len() / 2) as f32 / stereo.sample_rate as f32;
    let dur_out = (up.samples.len() / 2) as f32 / up.sample_rate as f32;
    assert!((dur_in - dur_out).abs() < 0.005);

    // Повторный вызов на той же частоте возвращает данные без изменений.
    let same = resample_linear(&stereo, 22050);
    assert_eq!(same.samples.len(), stereo.samples.len());
}

#[cfg(unix)]
#[test]
fn piper_cli_protocol_via_mock_executable() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new("nexoravoice-mock-piper");
    let model = tmp.0.join("kk_KZ-mock-high.onnx");
    let cfg = tmp.0.join("kk_KZ-mock-high.onnx.json");
    fs::write(&model, b"onnx").unwrap();
    fs::write(
        &cfg,
        r#"{
            "audio": { "sample_rate": 22050, "quality": "high" },
            "language": { "code": "kk_KZ", "name_native": "Қазақша" },
            "dataset": "mock-kk",
            "num_speakers": 2,
            "speaker_id_map": { "alpha": 0, "beta": 1 },
            "inference": { "length_scale": 1.0 }
        }"#,
    )
    .unwrap();

    // Подготавливаем эталонный WAV, который скопирует тестовая заглушка Piper.
    let sample_wav = tmp.0.join("sample.wav");
    fs::write(&sample_wav, generate_sine_wav(22050, 523.25, 0.25, 0.4)).unwrap();

    let args_log = tmp.0.join("args.txt");
    let stdin_log = tmp.0.join("stdin.txt");
    let mock_bin = tmp.0.join("mock-piper.sh");
    let script = format!(
        "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         printf '%s\\n' \"$@\" > '{args}'\n\
         cat > '{stdin}'\n\
         out=\"\"\n\
         while [[ $# -gt 0 ]]; do\n\
           if [[ \"$1\" == \"--output_file\" || \"$1\" == \"--output-file\" ]]; then out=\"$2\"; shift 2; else shift; fi\n\
         done\n\
         cp '{sample}' \"$out\"\n",
        args = args_log.display(),
        stdin = stdin_log.display(),
        sample = sample_wav.display()
    );
    fs::write(&mock_bin, script).unwrap();
    let mut perms = fs::metadata(&mock_bin).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&mock_bin, perms).unwrap();

    let voices = piper::scan_voices_in_dirs(std::slice::from_ref(&tmp.0));
    let voice = voices
        .iter()
        .find(|v| v.speaker_id == Some(1))
        .unwrap()
        .clone();
    let req = SynthesisRequest {
        text: "Сәлем, Piper тексеруі!".to_string(),
        voice,
        speed: 1.25,
        volume: 1.0,
        pitch: 50,
        normalize_peak: false,
        target_sample_rate: TargetSampleRate::Native,
    };
    let cancel = AtomicBool::new(false);
    let raw = piper::synthesize_raw_wav_with_command(
        &piper::PiperCommand::Binary(mock_bin),
        &req,
        &cancel,
    )
    .expect("mock piper synthesis");
    let parsed = parse_wav(&raw).expect("valid wav from mock piper");
    assert_eq!(parsed.sample_rate, 22050);

    let logged_args = fs::read_to_string(&args_log).unwrap();
    assert!(logged_args.contains("--model"));
    assert!(logged_args.contains("--config"));
    assert!(logged_args.contains("--length_scale"));
    assert!(logged_args.contains("0.800")); // 1.0 / 1.25
    assert!(logged_args.contains("--speaker"));
    let logged_stdin = fs::read_to_string(&stdin_log).unwrap();
    assert!(logged_stdin.contains("Сәлем, Piper тексеруі!"));

    // Проверка отмены синтеза.
    let pre_cancelled = AtomicBool::new(true);
    let err = piper::synthesize_raw_wav_with_command(
        &piper::PiperCommand::Binary(tmp.0.join("mock-piper.sh")),
        &req,
        &pre_cancelled,
    )
    .unwrap_err();
    assert!(matches!(err, VoiceError::Cancelled));
}

#[test]
fn real_espeak_ng_synthesis_ru_and_kk_when_installed() {
    if espeak::find_binary().is_none() {
        eprintln!("SKIP: espeak-ng not installed in this environment");
        return;
    }
    let voices = espeak::list_voices().expect("list espeak-ng voices");
    assert!(!voices.is_empty(), "espeak-ng returned no voices");

    let cancel = AtomicBool::new(false);
    let ru = voices
        .iter()
        .find(|v| v.lang_code == "ru")
        .expect("espeak-ng Russian voice");
    let ru_audio = synthesize(
        &SynthesisRequest {
            text: "Проверка синтеза речи NexoraVoice на русском языке.".to_string(),
            voice: ru.clone(),
            speed: 1.0,
            volume: 1.0,
            pitch: 50,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &cancel,
    )
    .expect("synthesize Russian WAV");
    assert!(ru_audio.stats.sample_rate >= 8000);
    assert!(ru_audio.stats.duration_secs > 0.5);
    assert!(ru_audio.stats.peak_abs > 0.05);
    assert_eq!(ru_audio.stats.channels, 1);

    // Мгновенный пересчёт на 48 кГц с нормализацией без повторного вызова espeak-ng.
    let ru_48k = reprocess_audio(&ru_audio, 1.0, true, TargetSampleRate::Hz48000, 50);
    assert_eq!(ru_48k.stats.sample_rate, 48000);
    assert!((ru_48k.stats.duration_secs - ru_audio.stats.duration_secs).abs() < 0.02);
    assert!((ru_48k.stats.peak_dbfs - (-1.0)).abs() < 0.25);

    // Быстрый темп должен давать заметно меньшую длительность, чем медленный.
    let ru_slow = synthesize(
        &SynthesisRequest {
            text: "Один два три четыре пять шесть семь восемь.".to_string(),
            voice: ru.clone(),
            speed: 0.7,
            volume: 1.0,
            pitch: 40,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &cancel,
    )
    .expect("slow synth");
    let ru_fast = synthesize(
        &SynthesisRequest {
            text: "Один два три четыре пять шесть семь восемь.".to_string(),
            voice: ru.clone(),
            speed: 1.6,
            volume: 1.0,
            pitch: 65,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &cancel,
    )
    .expect("fast synth");
    assert!(ru_fast.stats.duration_secs < ru_slow.stats.duration_secs);

    let kk = voices
        .iter()
        .find(|v| v.lang_code == "kk")
        .expect("espeak-ng Kazakh voice");
    let kk_audio = synthesize(
        &SynthesisRequest {
            text: "Сәлем! Бұл NexoraVoice қазақ тіліндегі тексеруі: Ә Ғ Қ Ң Ө Ұ Ү Һ І.".to_string(),
            voice: kk.clone(),
            speed: 1.0,
            volume: 0.8,
            pitch: 50,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &cancel,
    )
    .expect("synthesize Kazakh WAV");
    assert!(kk_audio.stats.sample_rate >= 8000);
    assert!(kk_audio.stats.duration_secs > 0.5);
    assert!(kk_audio.stats.peak_abs > 0.05);

    // Проверяем реальный возврат отмены и пустого текста.
    let pre_cancel = AtomicBool::new(true);
    let cancel_err = synthesize(
        &SynthesisRequest {
            text: "Тест отмены".to_string(),
            voice: ru.clone(),
            speed: 1.0,
            volume: 1.0,
            pitch: 50,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &pre_cancel,
    )
    .unwrap_err();
    assert!(matches!(cancel_err, VoiceError::Cancelled));

    let err = synthesize(
        &SynthesisRequest {
            text: "   ".to_string(),
            voice: ru.clone(),
            speed: 1.0,
            volume: 1.0,
            pitch: 50,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(err, VoiceError::EmptyText));

    eprintln!(
        "OK espeak-ng RU: {:.2}s, {} Hz, {} B, peak {:.1} dBFS (48k norm: {:.1} dBFS)",
        ru_audio.stats.duration_secs,
        ru_audio.stats.sample_rate,
        ru_audio.stats.file_bytes,
        ru_audio.stats.peak_dbfs,
        ru_48k.stats.peak_dbfs
    );
    eprintln!(
        "OK espeak-ng KK: {:.2}s, {} Hz, {} B, peak {:.1} dBFS",
        kk_audio.stats.duration_secs,
        kk_audio.stats.sample_rate,
        kk_audio.stats.file_bytes,
        kk_audio.stats.peak_dbfs
    );
}

#[test]
fn concurrent_atomic_wav_saves_and_model_card_variants() {
    let tmp = TempDir::new("nexoravoice-concurrent");
    let wav = generate_sine_wav(22050, 440.0, 0.1, 0.5);

    // 8 параллельных потоков одновременно сохраняют уникальные WAV без коллизий имён.
    std::thread::scope(|s| {
        for idx in 0..8 {
            let dir = tmp.0.clone();
            let bytes = wav.clone();
            s.spawn(move || {
                let target = dir.join(format!("parallel-{idx}.wav"));
                save_wav_atomic(&target, &bytes, false).expect("parallel save");
                assert!(save_wav_atomic(&target, &bytes, false).is_err());
                save_wav_atomic(&target, &bytes, true).expect("overwrite save");
            });
        }
    });
    for idx in 0..8 {
        assert_eq!(
            fs::read(tmp.0.join(format!("parallel-{idx}.wav"))).unwrap(),
            wav
        );
    }

    // Проверка чтения лицензии из варианта <stem>.MODEL_CARD и MODEL_CARD.txt.
    let model_a = tmp.0.join("ru_RU-alpha-medium.onnx");
    fs::write(&model_a, b"onnx").unwrap();
    fs::write(
        tmp.0.join("ru_RU-alpha-medium.onnx.json"),
        r#"{"audio":{"sample_rate":22050},"language":{"code":"ru_RU"},"dataset":"alpha"}"#,
    )
    .unwrap();
    fs::write(
        tmp.0.join("ru_RU-alpha-medium.MODEL_CARD"),
        "# Alpha\n* License: CC-BY-4.0\n",
    )
    .unwrap();

    let dir_b = tmp.0.join("nested");
    fs::create_dir_all(&dir_b).unwrap();
    fs::write(dir_b.join("kk_KZ-beta-low.onnx"), b"onnx").unwrap();
    fs::write(
        dir_b.join("kk_KZ-beta-low.onnx.json"),
        r#"{"audio":{"sample_rate":16000},"language":{"code":"kk_KZ"},"dataset":"beta"}"#,
    )
    .unwrap();
    fs::write(dir_b.join("MODEL_CARD.txt"), "License: Apache-2.0\n").unwrap();

    let voices = piper::scan_voices_in_dirs(std::slice::from_ref(&tmp.0));
    let alpha = voices.iter().find(|v| v.display_name == "alpha").unwrap();
    let beta = voices.iter().find(|v| v.display_name == "beta").unwrap();
    assert!(alpha.license_note.contains("CC-BY-4.0"));
    assert!(beta.license_note.contains("Apache-2.0"));
}

#[test]
fn wsola_pitch_shift_preserves_duration_and_shifts_frequency() {
    let estimate_freq = |wav: &DecodedWav| -> f32 {
        let mut crossings = 0usize;
        // Пропускаем края, где действует огибающая окна.
        let skip = wav.samples.len() / 8;
        let slice = &wav.samples[skip..wav.samples.len() - skip];
        for pair in slice.windows(2) {
            if pair[0] <= 0.0 && pair[1] > 0.0 {
                crossings += 1;
            }
        }
        let dur = slice.len() as f32 / wav.sample_rate as f32;
        crossings as f32 / dur
    };

    let base_bytes = generate_sine_wav(22050, 440.0, 0.5, 0.6);
    let base = parse_wav(&base_bytes).unwrap();
    let f_base = estimate_freq(&base);
    assert!((f_base - 440.0).abs() < 15.0, "base={f_base}");

    // Нейтральный сдвиг не изменяет данные.
    let neutral = pitch_shift_wsola(&base, 0.0);
    assert_eq!(neutral.samples.len(), base.samples.len());

    // +7 полутонов (~659.25 Гц) при сохранении длительности.
    let up = pitch_shift_wsola(&base, 7.0);
    assert_eq!(up.sample_rate, base.sample_rate);
    assert_eq!(up.samples.len(), base.samples.len());
    let f_up = estimate_freq(&up);
    assert!(f_up > 600.0 && f_up < 720.0, "expected ~659 Hz, got {f_up}");

    // −5 полутонов (~329.63 Гц) при сохранении длительности.
    let down = pitch_shift_wsola(&base, -5.0);
    assert_eq!(down.samples.len(), base.samples.len());
    let f_down = estimate_freq(&down);
    assert!(
        f_down > 290.0 && f_down < 370.0,
        "expected ~330 Hz, got {f_down}"
    );
}

#[cfg(unix)]
#[test]
fn rhvoice_voice_info_and_mock_cli_protocol() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new("nexoravoice-mock-rhvoice");
    let anna_dir = tmp.0.join("anna");
    fs::create_dir_all(&anna_dir).unwrap();
    fs::write(
        anna_dir.join("voice.info"),
        "name=Anna\nlanguage=Russian\ngender=female\nformat=4\nrevision=1\n",
    )
    .unwrap();

    let voices = rhvoice::scan_voices_in_dirs(std::slice::from_ref(&tmp.0));
    assert_eq!(voices.len(), 1);
    let voice = voices[0].clone();
    assert_eq!(voice.engine, EngineKind::RhVoice);
    assert_eq!(voice.lang_short, "ru");
    assert_eq!(voice.display_name, "Anna");
    assert!(voice
        .status_note
        .as_deref()
        .is_some_and(|n| n.contains("казахского")));

    let sample_wav = tmp.0.join("sample.wav");
    fs::write(&sample_wav, generate_sine_wav(24000, 440.0, 0.2, 0.5)).unwrap();
    let args_log = tmp.0.join("rh-args.txt");
    let text_log = tmp.0.join("rh-in.txt");
    let mock_bin = tmp.0.join("RHVoice-test");
    let script = format!(
        "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         printf '%s\\n' \"$@\" > '{args}'\n\
         inp=\"\"; out=\"\"\n\
         while [[ $# -gt 0 ]]; do\n\
           case \"$1\" in\n\
             -i) inp=\"$2\"; shift 2 ;;\n\
             -o) out=\"$2\"; shift 2 ;;\n\
             *) shift ;;\n\
           esac\n\
         done\n\
         cp \"$inp\" '{text}'\n\
         cp '{sample}' \"$out\"\n",
        args = args_log.display(),
        text = text_log.display(),
        sample = sample_wav.display()
    );
    fs::write(&mock_bin, script).unwrap();
    let mut perms = fs::metadata(&mock_bin).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&mock_bin, perms).unwrap();

    let req = SynthesisRequest {
        text: "Привет от тестовой заглушки RHVoice!".to_string(),
        voice,
        speed: 1.25,
        volume: 1.0,
        pitch: 65,
        normalize_peak: false,
        target_sample_rate: TargetSampleRate::Native,
    };
    let cancel = AtomicBool::new(false);
    let raw = rhvoice::synthesize_raw_wav_with_binary(&mock_bin, &req, &cancel)
        .expect("mock rhvoice synthesis");
    let parsed = parse_wav(&raw).expect("valid rhvoice wav");
    assert_eq!(parsed.sample_rate, 24000);

    let logged_args = fs::read_to_string(&args_log).unwrap();
    assert!(logged_args.contains("-p\nAnna"));
    assert!(logged_args.contains("-r\n125"));
    assert!(logged_args.contains("-t\n115"));
    assert!(fs::read_to_string(&text_log)
        .unwrap()
        .contains("Привет от тестовой заглушки RHVoice!"));

    let pre_cancel = AtomicBool::new(true);
    assert!(matches!(
        rhvoice::synthesize_raw_wav_with_binary(&mock_bin, &req, &pre_cancel).unwrap_err(),
        VoiceError::Cancelled
    ));
}

#[cfg(unix)]
#[test]
fn piper_downloader_catalog_and_loopback_curl() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    // Проверка отклонения небезопасных путей (..) в каталоге.
    let bad_json = br#"{
        "bad": {
            "language": {"code": "ru_RU"},
            "files": {
                "../evil.onnx": {"size_bytes": 10},
                "ru_RU-bad.onnx.json": {"size_bytes": 10}
            }
        }
    }"#;
    assert!(parse_voices_catalog(bad_json).unwrap().is_empty());

    let Some(curl) = detect_curl() else {
        eprintln!("SKIP piper_downloader_catalog_and_loopback_curl: curl not installed");
        return;
    };

    let catalog_json = r#"{
        "en_US-demo-low": {
            "key": "en_US-demo-low",
            "name": "demo",
            "quality": "low",
            "num_speakers": 1,
            "language": {"code": "en_US", "name_english": "English"},
            "files": {
                "en/en_US/demo/low/en_US-demo-low.onnx": {"size_bytes": 4},
                "en/en_US/demo/low/en_US-demo-low.onnx.json": {"size_bytes": 80}
            }
        },
        "kk_KZ-test-medium": {
            "key": "kk_KZ-test-medium",
            "name": "test",
            "quality": "medium",
            "num_speakers": 1,
            "language": {"code": "kk_KZ", "name_native": "Қазақша"},
            "files": {
                "kk/kk_KZ/test/medium/kk_KZ-test-medium.onnx": {"size_bytes": 12},
                "kk/kk_KZ/test/medium/kk_KZ-test-medium.onnx.json": {"size_bytes": 100},
                "kk/kk_KZ/test/medium/MODEL_CARD": {"size_bytes": 30}
            }
        },
        "ru_RU-sample-high": {
            "key": "ru_RU-sample-high",
            "name": "sample",
            "quality": "high",
            "num_speakers": 1,
            "language": {"code": "ru_RU", "name_native": "Русский"},
            "files": {
                "ru/ru_RU/sample/high/ru_RU-sample-high.onnx": {"size_bytes": 16},
                "ru/ru_RU/sample/high/ru_RU-sample-high.onnx.json": {"size_bytes": 100}
            }
        }
    }"#;
    let kk_cfg = r#"{"audio":{"sample_rate":22050,"quality":"medium"},"language":{"code":"kk_KZ","name_native":"Қазақша"},"dataset":"kk-test"}"#;
    let kk_card = "# Test KZ\nLicense: CC-BY-4.0\n";

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_srv = std::sync::Arc::clone(&stop);
    listener.set_nonblocking(true).unwrap();

    let catalog_owned = catalog_json.to_string();
    let server = std::thread::spawn(move || {
        while !stop_srv.load(std::sync::atomic::Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req_line = String::from_utf8_lossy(&buf[..n])
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let body: Vec<u8> = if req_line.contains("/voices.json") {
                        catalog_owned.as_bytes().to_vec()
                    } else if req_line.contains(".onnx.json") {
                        kk_cfg.as_bytes().to_vec()
                    } else if req_line.contains(".onnx") {
                        b"FAKE_ONNX_MODEL".to_vec()
                    } else if req_line.contains("MODEL_CARD") {
                        kk_card.as_bytes().to_vec()
                    } else {
                        let resp = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(resp);
                        continue;
                    };
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let base_url = format!("http://{addr}");
    let cancel = AtomicBool::new(false);
    let catalog = fetch_catalog_with_curl(&curl, &format!("{base_url}/voices.json"), &cancel)
        .expect("fetch loopback voices.json");
    // Порядок сортировки: сначала RU, затем KK, затем EN.
    assert_eq!(catalog[0].lang_short, "ru");
    assert_eq!(catalog[1].lang_short, "kk");
    assert_eq!(catalog[2].lang_short, "en");

    let tmp = TempDir::new("nexoravoice-dl-test");
    let installed_path =
        download_piper_voice_with_curl(&curl, &base_url, &catalog[1], &tmp.0, &cancel)
            .expect("download loopback voice");
    assert!(installed_path.is_file());
    let scanned = piper::scan_voices_in_dirs(std::slice::from_ref(&tmp.0));
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].lang_short, "kk");
    assert!(scanned[0].license_note.contains("CC-BY-4.0"));

    // Проверка отмены до старта загрузки.
    let pre_cancel = AtomicBool::new(true);
    assert!(matches!(
        download_piper_voice_with_curl(&curl, &base_url, &catalog[1], &tmp.0, &pre_cancel)
            .unwrap_err(),
        VoiceError::Cancelled
    ));

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = server.join();
}

#[test]
fn real_ffmpeg_compressed_export_flac_ogg_mp3_when_installed() {
    if detect_ffmpeg().is_none() {
        eprintln!(
            "SKIP real_ffmpeg_compressed_export_flac_ogg_mp3_when_installed: ffmpeg not installed"
        );
        return;
    }
    let tmp = TempDir::new("nexoravoice-export");
    let wav = generate_sine_wav(48000, 440.0, 0.35, 0.5);

    for fmt in [OutputFormat::Flac, OutputFormat::Ogg, OutputFormat::Mp3] {
        let out = tmp.0.join(format!("sample.{}", fmt.extension()));
        let bytes = export_audio_atomic(&out, &wav, fmt, false).expect("export compressed audio");
        assert!(
            bytes > 1000,
            "too small {} output: {bytes}",
            fmt.extension()
        );
        assert!(out.is_file());
        // Проверка защиты от перезаписи.
        assert!(matches!(
            export_audio_atomic(&out, &wav, fmt, false).unwrap_err(),
            VoiceError::FileAlreadyExists(_)
        ));
        let overwritten = export_audio_atomic(&out, &wav, fmt, true).expect("overwrite export");
        assert!(overwritten > 1000);
        eprintln!(
            "OK ffmpeg export {}: {} bytes",
            fmt.extension().to_ascii_uppercase(),
            overwritten
        );
    }
}

/// Writes a Piper stand-in that answers `--help` with `help_text`, records its argv and
/// stdin, and copies `sample` to whichever output path it is given. Returns the script,
/// argv log and stdin log paths.
#[cfg(unix)]
fn write_piper_mock(
    dir: &std::path::Path,
    help_text: &str,
    sample: &std::path::Path,
) -> (PathBuf, PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let args_log = dir.join("args.txt");
    let stdin_log = dir.join("stdin.txt");
    let script = r#"#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "--help" ]]; then
  printf '%s\n' '@HELP@'
  exit 0
fi
printf '%s\n' "$@" > '@ARGS@'
cat > '@STDIN@'
out=""
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "--output_file" || "$1" == "--output-file" ]]; then out="$2"; shift 2; else shift; fi
done
cp '@SAMPLE@' "$out"
"#
    .replace("@HELP@", help_text)
    .replace("@ARGS@", &args_log.display().to_string())
    .replace("@STDIN@", &stdin_log.display().to_string())
    .replace("@SAMPLE@", &sample.display().to_string());
    let mock_bin = dir.join("mock-piper.sh");
    fs::write(&mock_bin, script).unwrap();
    let mut perms = fs::metadata(&mock_bin).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&mock_bin, perms).unwrap();
    (mock_bin, args_log, stdin_log)
}

#[cfg(unix)]
fn piper_test_request(dir: &std::path::Path, text: &str) -> SynthesisRequest {
    let model = dir.join("mock-kk.onnx");
    let cfg = dir.join("mock-kk.onnx.json");
    fs::write(&model, b"placeholder").unwrap();
    fs::write(
        &cfg,
        r#"{
            "audio": { "sample_rate": 22050, "quality": "high" },
            "language": { "code": "kk_KZ", "name_native": "Қазақша" },
            "dataset": "mock-kk",
            "num_speakers": 1,
            "inference": { "length_scale": 1.0 }
        }"#,
    )
    .unwrap();
    let voice = piper::scan_voices_in_dirs(&[dir.to_path_buf()])
        .into_iter()
        .find(|v| v.model_path.as_ref() == Some(&model))
        .expect("mock piper voice discovered");
    SynthesisRequest {
        text: text.to_string(),
        voice,
        speed: 1.0,
        volume: 1.0,
        pitch: 50,
        normalize_peak: false,
        target_sample_rate: TargetSampleRate::Native,
    }
}

#[cfg(unix)]
#[test]
fn piper_output_flag_follows_installed_cli_help() {
    let tmp = TempDir::new("nexoravoice-piper-flag");
    let sample = tmp.0.join("sample.wav");
    fs::write(&sample, generate_sine_wav(22050, 440.0, 0.2, 0.4)).unwrap();
    let cancel = AtomicBool::new(false);

    // Current piper-tts (piper1-gpl) advertises --output-file.
    let modern_dir = tmp.0.join("modern");
    fs::create_dir_all(&modern_dir).unwrap();
    let (modern_bin, modern_args, _) = write_piper_mock(
        &modern_dir,
        "  -f OUTPUT_FILE, --output-file OUTPUT_FILE",
        &sample,
    );
    let req = piper_test_request(&modern_dir, "Сәлем");
    piper::synthesize_raw_wav_with_command(&piper::PiperCommand::Binary(modern_bin), &req, &cancel)
        .expect("modern piper CLI accepts --output-file");
    let argv = fs::read_to_string(&modern_args).unwrap();
    assert!(argv.contains("--output-file"), "argv: {argv}");
    assert!(!argv.contains("--output_file"), "argv: {argv}");

    // Legacy binary advertises only --output_file.
    let legacy_dir = tmp.0.join("legacy");
    fs::create_dir_all(&legacy_dir).unwrap();
    let (legacy_bin, legacy_args, _) = write_piper_mock(
        &legacy_dir,
        "  -f OUTPUT_FILE, --output_file OUTPUT_FILE",
        &sample,
    );
    let req = piper_test_request(&legacy_dir, "Сәлем");
    piper::synthesize_raw_wav_with_command(&piper::PiperCommand::Binary(legacy_bin), &req, &cancel)
        .expect("legacy piper CLI accepts --output_file");
    let argv = fs::read_to_string(&legacy_args).unwrap();
    assert!(argv.contains("--output_file"), "argv: {argv}");
    assert!(!argv.contains("--output-file"), "argv: {argv}");
}

#[cfg(unix)]
#[test]
fn piper_text_goes_only_through_stdin_never_argv_or_shell() {
    let tmp = TempDir::new("nexoravoice-piper-text");
    let sample = tmp.0.join("sample.wav");
    fs::write(&sample, generate_sine_wav(22050, 440.0, 0.2, 0.4)).unwrap();
    let marker = tmp.0.join("must-not-exist");
    let text = format!(
        "--help -s 999 $(touch {m}) `touch {m}` ; \"двойные\" 'одинарные'\n\
         Қазақ тілі: Ә Ғ Қ Ң Ө Ұ Ү Һ І, ’апостроф’ ʼ\n\
         последняя строка",
        m = marker.display()
    );
    let (mock_bin, args_log, stdin_log) = write_piper_mock(
        &tmp.0,
        "  -f OUTPUT_FILE, --output-file OUTPUT_FILE",
        &sample,
    );
    let req = piper_test_request(&tmp.0, &text);
    let cancel = AtomicBool::new(false);
    piper::synthesize_raw_wav_with_command(&piper::PiperCommand::Binary(mock_bin), &req, &cancel)
        .expect("mock piper synthesis with hostile text");

    // The exact text, followed by one newline, arrives on stdin.
    assert_eq!(fs::read_to_string(&stdin_log).unwrap(), format!("{text}\n"));
    // None of the user text reaches argv.
    let argv = fs::read_to_string(&args_log).unwrap();
    for needle in ["touch", "Қазақ", "двойные", "--help", "-s 999", "последняя"]
    {
        assert!(!argv.contains(needle), "user text leaked into argv: {argv}");
    }
    assert!(!marker.exists(), "shell substitution must never run");
}

#[test]
fn real_espeak_text_with_shell_and_option_like_content_is_spoken_not_executed() {
    if espeak::find_binary().is_none() {
        eprintln!("SKIP: espeak-ng not installed in this environment");
        return;
    }
    let voices = espeak::list_voices().expect("list espeak-ng voices");
    let ru = voices
        .iter()
        .find(|v| v.lang_code == "ru")
        .expect("espeak-ng Russian voice")
        .clone();
    let tmp = TempDir::new("nexoravoice-espeak-text");
    let marker = tmp.0.join("must-not-exist");
    let text = format!(
        "--help -s 999 $(touch {m}) `touch {m}` ; {m} \"двойные\" 'одинарные'\n\
         Сәлем, Қазақстан: Ә Ғ Қ Ң Ө Ұ Ү Һ І.",
        m = marker.display()
    );
    let cancel = AtomicBool::new(false);
    let audio = synthesize(
        &SynthesisRequest {
            text,
            voice: ru,
            speed: 1.0,
            volume: 1.0,
            pitch: 50,
            normalize_peak: false,
            target_sample_rate: TargetSampleRate::Native,
        },
        &cancel,
    )
    .expect("espeak-ng speaks hostile text without treating it as options");
    assert!(audio.stats.duration_secs > 0.5);
    assert!(!marker.exists(), "shell substitution must never run");
}

// ---------- Audio output (player) protocol ----------

use nexoravoice_core::player::{
    audio_output_hint, choose_player, start_playback_with_player, PlayerInfo, PlayerKind,
};

/// Writes an executable named `name` with a bash body (test stand-in for a sound player).
#[cfg(unix)]
fn write_player_script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, format!("#!/usr/bin/env bash\n{body}\n")).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
    path
}

#[cfg(unix)]
fn logged_temp_wav(log: &std::path::Path) -> PathBuf {
    PathBuf::from(fs::read_to_string(log).unwrap().trim())
}

#[cfg(unix)]
#[test]
fn player_protocol_plays_then_stop_removes_temp_file() {
    let tmp = TempDir::new("nexoravoice-player-ok");
    let log = tmp.0.join("argv.txt");
    let script = write_player_script(
        &tmp.0,
        "pw-play",
        &format!("printf '%s\\n' \"$@\" > '{}'\nsleep 3", log.display()),
    );
    let info = PlayerInfo {
        kind: PlayerKind::PwPlay,
        path: script,
    };
    let wav = generate_sine_wav(22050, 440.0, 0.3, 0.4);
    let (handle, kind) =
        start_playback_with_player(&wav, &info).expect("playback starts with mock player");
    assert_eq!(kind, PlayerKind::PwPlay);
    assert!(!handle.is_finished(), "mock player is still running");

    let played = logged_temp_wav(&log);
    assert!(played.exists(), "temp WAV exists while playing");
    assert_eq!(
        fs::read(&played).unwrap(),
        wav,
        "player received the WAV bytes"
    );

    handle.stop();
    assert!(handle.is_finished());
    assert!(!played.exists(), "temp WAV removed on stop");
    assert!(handle.failure().is_none(), "user stop is not a failure");
}

#[cfg(unix)]
#[test]
fn player_early_failure_is_reported_with_stderr_and_temp_removed() {
    let tmp = TempDir::new("nexoravoice-player-early");
    let log = tmp.0.join("argv.txt");
    let script = write_player_script(
        &tmp.0,
        "pw-play",
        &format!(
            "printf '%s\\n' \"$@\" > '{}'\n\
             echo 'pw_context_connect() failed: Connection refused' >&2\n\
             exit 1",
            log.display()
        ),
    );
    let info = PlayerInfo {
        kind: PlayerKind::PwPlay,
        path: script,
    };
    let wav = generate_sine_wav(22050, 440.0, 0.3, 0.4);
    let err = start_playback_with_player(&wav, &info)
        .err()
        .expect("early failure must be reported, not shown as playing");
    match &err {
        VoiceError::AudioOutputFailed {
            player,
            exit_code,
            stderr,
        } => {
            assert!(player.contains("PipeWire"), "player: {player}");
            assert_eq!(*exit_code, Some(1));
            assert!(stderr.contains("Connection refused"), "stderr: {stderr}");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    let message = err.to_string();
    assert!(message.contains("PipeWire"), "message: {message}");
    assert!(message.contains("pipewire-audio"), "message: {message}");
    assert!(message.contains("Connection refused"), "message: {message}");
    assert!(
        !logged_temp_wav(&log).exists(),
        "temp WAV removed after failure"
    );
}

#[cfg(unix)]
#[test]
fn player_late_failure_is_available_after_playback_ends() {
    let tmp = TempDir::new("nexoravoice-player-late");
    let script = write_player_script(
        &tmp.0,
        "paplay",
        "sleep 0.6\necho 'device busy' >&2\nexit 3",
    );
    let info = PlayerInfo {
        kind: PlayerKind::Paplay,
        path: script,
    };
    let wav = generate_sine_wav(22050, 440.0, 0.3, 0.4);
    let (handle, _) =
        start_playback_with_player(&wav, &info).expect("player is still running after window");
    let started = std::time::Instant::now();
    while !handle.is_finished() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "mock player did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    match handle.failure() {
        Some(VoiceError::AudioOutputFailed {
            exit_code, stderr, ..
        }) => {
            assert_eq!(exit_code, Some(3));
            assert!(stderr.contains("device busy"), "stderr: {stderr}");
        }
        other => panic!("expected late audio output failure, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn player_short_clean_exit_is_not_an_error() {
    let tmp = TempDir::new("nexoravoice-player-clean");
    let script = write_player_script(&tmp.0, "aplay", "exit 0");
    let info = PlayerInfo {
        kind: PlayerKind::Aplay,
        path: script,
    };
    let wav = generate_sine_wav(22050, 440.0, 0.05, 0.4);
    let (handle, _) = start_playback_with_player(&wav, &info).expect("clean exit is fine");
    let started = std::time::Instant::now();
    while !handle.is_finished() {
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(handle.failure().is_none());
}

#[test]
fn preferred_player_is_used_only_when_installed() {
    let pw = PlayerInfo {
        kind: PlayerKind::PwPlay,
        path: PathBuf::from("/usr/bin/pw-play"),
    };
    let aplay = PlayerInfo {
        kind: PlayerKind::Aplay,
        path: PathBuf::from("/usr/bin/aplay"),
    };
    let available = vec![pw.clone(), aplay.clone()];
    assert_eq!(
        choose_player(Some(PlayerKind::Aplay), &available)
            .unwrap()
            .kind,
        PlayerKind::Aplay
    );
    // Not installed: automatic selection (first available) instead of a silent failure.
    assert_eq!(
        choose_player(Some(PlayerKind::Ffplay), &available)
            .unwrap()
            .kind,
        PlayerKind::PwPlay
    );
    assert_eq!(
        choose_player(None, &available).unwrap().kind,
        PlayerKind::PwPlay
    );
    assert!(choose_player(Some(PlayerKind::Aplay), &[]).is_none());
}

#[test]
fn audio_output_hints_point_to_the_next_step() {
    assert!(
        audio_output_hint("pw_context_connect() failed: Connection refused").contains("PipeWire")
    );
    assert!(
        audio_output_hint("alsa: snd_pcm_open failed: No such device").contains("аудиоустройство")
    );
    assert!(audio_output_hint("unknown problem").contains("другой аудиоплеер"));
}

// ---------- User-facing error categories and the local journal ----------

use nexoravoice_core::journal::{append_error_to, journal_error};
use nexoravoice_core::ErrorCategory;

#[test]
fn error_variants_map_to_user_facing_categories() {
    let engine_missing = VoiceError::EngineNotInstalled {
        engine: "espeak-ng",
        hint: "sudo pacman -S espeak-ng",
    };
    assert_eq!(engine_missing.category(), ErrorCategory::EngineMissing);
    let ffmpeg_missing = VoiceError::EngineNotInstalled {
        engine: "ffmpeg (для экспорта FLAC/OGG/MP3)",
        hint: "sudo pacman -S ffmpeg",
    };
    assert_eq!(ffmpeg_missing.category(), ErrorCategory::Conversion);
    assert_eq!(
        VoiceError::ProcessFailed {
            program: "ffmpeg".to_string(),
            message: "boom".to_string()
        }
        .category(),
        ErrorCategory::Conversion
    );
    assert_eq!(VoiceError::EmptyText.category(), ErrorCategory::EmptyText);
    assert_eq!(
        VoiceError::VoiceNotFound("piper:x".to_string()).category(),
        ErrorCategory::VoiceUnavailable
    );
    assert_eq!(VoiceError::Cancelled.category(), ErrorCategory::Cancelled);
    assert_eq!(
        VoiceError::ProcessFailed {
            program: "espeak-ng".to_string(),
            message: String::new()
        }
        .category(),
        ErrorCategory::EngineFailed
    );
    assert_eq!(
        VoiceError::AudioOutputFailed {
            player: "pw-play".to_string(),
            exit_code: Some(1),
            stderr: String::new()
        }
        .category(),
        ErrorCategory::AudioOutput
    );
    assert_eq!(
        VoiceError::NoAudioPlayer.category(),
        ErrorCategory::AudioOutput
    );
    assert_eq!(
        VoiceError::Config("Разрешён только защищённый протокол HTTPS.".to_string()).category(),
        ErrorCategory::ModelDownload
    );
    assert_eq!(
        VoiceError::Config("Ошибка настроек".to_string()).category(),
        ErrorCategory::Settings
    );
    assert_eq!(
        VoiceError::FileAlreadyExists(PathBuf::from("/tmp/x.wav")).category(),
        ErrorCategory::FileExists
    );
    assert_eq!(
        VoiceError::Io {
            context: "c".to_string(),
            message: "m".to_string()
        }
        .category(),
        ErrorCategory::FileWrite
    );
}

#[test]
fn every_category_has_a_title_and_a_next_step_and_only_real_problems_are_journaled() {
    let all = [
        ErrorCategory::EmptyText,
        ErrorCategory::EngineMissing,
        ErrorCategory::VoiceUnavailable,
        ErrorCategory::EngineFailed,
        ErrorCategory::AudioOutput,
        ErrorCategory::Conversion,
        ErrorCategory::ModelDownload,
        ErrorCategory::FileWrite,
        ErrorCategory::FileExists,
        ErrorCategory::Cancelled,
        ErrorCategory::Settings,
    ];
    for c in all {
        assert!(!c.title_ru().is_empty(), "{c:?} has a title");
        assert!(!c.next_step_ru().is_empty(), "{c:?} has a next step");
    }
    assert!(!ErrorCategory::Cancelled.is_journaled());
    assert!(!ErrorCategory::EmptyText.is_journaled());
    assert!(!ErrorCategory::FileExists.is_journaled());
    assert!(ErrorCategory::AudioOutput.is_journaled());
    assert!(journal_error(&VoiceError::Cancelled).is_none());
}

#[test]
fn journal_appends_one_line_per_error_and_rotates_when_large() {
    let tmp = TempDir::new("nexoravoice-journal");
    let path = tmp
        .0
        .join("state")
        .join("nexoravoice")
        .join("nexoravoice.log");

    append_error_to(
        &path,
        ErrorCategory::AudioOutput,
        "first line\nsecond line of the same error",
    )
    .expect("append first entry");
    append_error_to(&path, ErrorCategory::ModelDownload, "second").expect("append second entry");
    let text = fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "one line per entry: {text:?}");
    assert!(lines[0].contains("AudioOutput: first line | second line"));
    assert!(lines[1].contains("ModelDownload: second"));

    // Above 1 MiB the journal is rotated to `.log.1` and a new file starts.
    fs::write(&path, vec![b'x'; 1024 * 1024 + 10]).unwrap();
    append_error_to(&path, ErrorCategory::FileWrite, "after rotation").unwrap();
    let rotated = path.with_extension("log.1");
    assert!(rotated.exists(), "old journal kept as .log.1");
    let fresh = fs::read_to_string(&path).unwrap();
    assert!(fresh.contains("after rotation"));
    assert!(fresh.len() < 1024, "new journal is small: {}", fresh.len());
}

#[test]
fn journal_truncates_very_long_details() {
    let tmp = TempDir::new("nexoravoice-journal-long");
    let path = tmp.0.join("nexoravoice.log");
    let long = "я".repeat(5000);
    append_error_to(&path, ErrorCategory::EngineFailed, &long).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.chars().count() < 2100, "entry is truncated");
}

#[test]
fn parse_wav_accepts_extensible_pcm() {
    // WAVE_FORMAT_EXTENSIBLE (0xFFFE) с субформатом PCM: обычные 16-bit отсчёты должны читаться.
    let samples: [i16; 4] = [0, 16384, -16384, 32767];
    let mut data = Vec::new();
    for s in samples {
        data.extend_from_slice(&s.to_le_bytes());
    }
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&0xFFFEu16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&8000u32.to_le_bytes());
    fmt.extend_from_slice(&16000u32.to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    fmt.extend_from_slice(&22u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    fmt.extend_from_slice(&4u32.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
    ]);
    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    body.extend_from_slice(&fmt);
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(&data);
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(body.len() as u32).to_le_bytes());
    wav.extend_from_slice(&body);

    let decoded = parse_wav(&wav).unwrap();
    assert_eq!(decoded.samples.len(), 4);
    assert!((decoded.samples[1] - 0.5).abs() < 1e-4);
}
