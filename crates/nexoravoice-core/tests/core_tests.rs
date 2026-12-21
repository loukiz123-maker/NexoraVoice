use nexoravoice_core::engines::{espeak, piper};
use nexoravoice_core::{
    compute_waveform_buckets, encode_pcm16_processed, encode_pcm16_with_volume,
    estimate_duration_secs, generate_sine_wav, load_config_from, normalize_lang_short, parse_wav,
    reprocess_audio, resample_linear, sanitize_audio_filename, save_config_to, save_wav_atomic,
    synthesize, AppConfig, DecodedWav, EngineKind, LanguageFilter, SynthesisRequest,
    TargetSampleRate, VoiceError,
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
    assert!(matches!(parse_wav(b"not a wav"), Err(VoiceError::InvalidWav(_))));
    assert!(matches!(parse_wav(&raw[..20]), Err(VoiceError::InvalidWav(_))));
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
        favorite_voices: vec!["espeak-ng:ru".to_string(), "espeak-ng:kk".to_string()],
        last_export_dir: Some(PathBuf::from("/tmp/export")),
        custom_piper_dirs: vec![PathBuf::from("/tmp/voices")],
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
    assert_eq!(loaded.favorite_voices.len(), 2);

    // Обратная совместимость со старым форматом конфига без новых полей.
    let legacy_path = tmp.0.join("legacy.json");
    fs::write(&legacy_path, r#"{"speed": 1.1, "volume": 0.8}"#).unwrap();
    let legacy = load_config_from(&legacy_path);
    assert!(!legacy.normalize_peak);
    assert_eq!(legacy.target_sample_rate, TargetSampleRate::Native);
    assert!(legacy.favorite_voices.is_empty());

    assert_eq!(normalize_lang_short("ru_RU"), "ru");
    assert_eq!(normalize_lang_short("kk-KZ"), "kk");
    assert_eq!(sanitize_audio_filename("a/b:c*?\"<>|"), "a_b_c______");
    assert_eq!(sanitize_audio_filename("   "), "nexoravoice-audio");
    assert!(estimate_duration_secs("Привет, мир!", 1.0) > 0.3);
}

#[test]
fn peak_normalization_and_linear_resampling() {
    // Тихий сигнал (−20 dBFS = амплитуда 0.1) должен нормализоваться примерно к −1.0 dBFS.
    let quiet = generate_sine_wav(22050, 440.0, 0.2, 0.1);
    let decoded = parse_wav(&quiet).unwrap();
    let (_, stats_norm) = encode_pcm16_processed(&decoded, 1.0, true, None, 40);
    assert!((stats_norm.peak_dbfs - (-1.0)).abs() < 0.2, "got {} dBFS", stats_norm.peak_dbfs);
    assert_eq!(stats_norm.clipped_samples, 0);

    // Тишина остаётся тишиной (не делится на ноль и не усиливает шум).
    let silence = DecodedWav {
        sample_rate: 16000,
        channels: 1,
        samples: vec![0.0; 1600],
    };
    let (_, stats_sil) = encode_pcm16_processed(&silence, 1.0, true, Some(48000), 16);
    assert_eq!(stats_sil.sample_rate, 48000);
    assert_eq!(stats_sil.peak_abs, 0.0);
    assert_eq!(stats_sil.frames, 4800);

    // Линейная передискретизация 22050 -> 48000 Гц сохраняет длительность и число каналов.
    let stereo = DecodedWav {
        sample_rate: 22050,
        channels: 2,
        samples: (0..4410).map(|i| if i % 2 == 0 { 0.25 } else { -0.25 }).collect(),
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
           if [[ \"$1\" == \"--output_file\" ]]; then out=\"$2\"; shift 2; else shift; fi\n\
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
    let voice = voices.iter().find(|v| v.speaker_id == Some(1)).unwrap().clone();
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
    let ru_48k = reprocess_audio(&ru_audio, 1.0, true, TargetSampleRate::Hz48000);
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
