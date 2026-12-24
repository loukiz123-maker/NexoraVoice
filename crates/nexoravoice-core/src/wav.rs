use crate::error::{VoiceError, VoiceResult};
use crate::model::AudioStats;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_WAV_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct DecodedWav {
    pub sample_rate: u32,
    pub channels: u16,
    /// Нормализованные сэмплы в диапазоне `-1.0..=1.0` (перемежённые по каналам).
    pub samples: Vec<f32>,
}

/// Читает стандартный RIFF/WAVE файл (PCM 16-bit integer или IEEE Float 32-bit).
pub fn parse_wav(bytes: &[u8]) -> VoiceResult<DecodedWav> {
    if bytes.len() < 44 {
        return Err(VoiceError::InvalidWav(
            "файл слишком короткий (меньше 44 байт)".to_string(),
        ));
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(VoiceError::InvalidWav(
            "отсутствует заголовок RIFF/WAVE".to_string(),
        ));
    }

    let mut pos = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut sub_format: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;

        // Некоторые потоковые генераторы (например, espeak-ng при выводе в stdout)
        // ставят 0xFFFF_FFFF в размере чанка; для обычных файлов проверяем границы.
        let avail = bytes.len().saturating_sub(pos);
        let actual_size =
            if chunk_id == b"data" && chunk_size > avail && chunk_size == u32::MAX as usize {
                avail
            } else if chunk_size > avail {
                return Err(VoiceError::InvalidWav(
                    "данные файла обрезаны или повреждены".to_string(),
                ));
            } else {
                chunk_size
            };
        let chunk_data = &bytes[pos..pos + actual_size];
        // RIFF чанки выравнены по границе 2 байт.
        pos = pos.saturating_add(actual_size + (actual_size & 1));

        match chunk_id {
            b"fmt " => {
                if chunk_data.len() < 16 {
                    return Err(VoiceError::InvalidWav(
                        "повреждён блок формата fmt".to_string(),
                    ));
                }
                audio_format = Some(u16::from_le_bytes([chunk_data[0], chunk_data[1]]));
                channels = Some(u16::from_le_bytes([chunk_data[2], chunk_data[3]]));
                sample_rate = Some(u32::from_le_bytes([
                    chunk_data[4],
                    chunk_data[5],
                    chunk_data[6],
                    chunk_data[7],
                ]));
                bits_per_sample = Some(u16::from_le_bytes([chunk_data[14], chunk_data[15]]));
                // WAVE_FORMAT_EXTENSIBLE (0xFFFE): настоящий формат — первые два байта SubFormat (смещение 24).
                if chunk_data.len() >= 26 {
                    sub_format = Some(u16::from_le_bytes([chunk_data[24], chunk_data[25]]));
                }
            }
            b"data" => {
                data_slice = Some(chunk_data);
            }
            _ => {}
        }
    }

    let fmt = audio_format
        .ok_or_else(|| VoiceError::InvalidWav("отсутствует блок формата fmt".to_string()))?;
    let fmt = if fmt == 0xFFFE {
        sub_format.unwrap_or(fmt)
    } else {
        fmt
    };
    let ch = channels.unwrap_or(0);
    let sr = sample_rate.unwrap_or(0);
    let bps = bits_per_sample.unwrap_or(0);
    let data = data_slice
        .ok_or_else(|| VoiceError::InvalidWav("отсутствует блок аудиоданных data".to_string()))?;

    if ch == 0 || sr == 0 {
        return Err(VoiceError::InvalidWav(
            "нулевая частота дискретизации или число каналов".to_string(),
        ));
    }

    let samples = match (fmt, bps) {
        (1, 16) => {
            if !data.len().is_multiple_of(2) {
                return Err(VoiceError::InvalidWav(
                    "нечётный размер блока PCM 16-bit".to_string(),
                ));
            }
            data.as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
                .collect::<Vec<f32>>()
        }
        (1, 24) => {
            if !data.len().is_multiple_of(3) {
                return Err(VoiceError::InvalidWav(
                    "некорректный размер блока PCM 24-bit".to_string(),
                ));
            }
            data.as_chunks::<3>()
                .0
                .iter()
                .map(|b| {
                    let raw = (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i32) << 16);
                    let signed = if raw & 0x80_0000 != 0 {
                        raw | !0xFF_FFFF
                    } else {
                        raw
                    };
                    signed as f32 / 8_388_608.0
                })
                .collect::<Vec<f32>>()
        }
        (3, 32) => {
            if !data.len().is_multiple_of(4) {
                return Err(VoiceError::InvalidWav(
                    "некорректный размер блока IEEE Float 32-bit".to_string(),
                ));
            }
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|b| {
                    let v = f32::from_le_bytes(*b);
                    if v.is_finite() {
                        v
                    } else {
                        0.0
                    }
                })
                .collect::<Vec<f32>>()
        }
        _ => {
            return Err(VoiceError::InvalidWav(format!(
                "неподдерживаемый формат WAV (код={fmt}, бит={bps}); поддерживаются PCM 16/24-bit и Float 32-bit"
            )));
        }
    };

    if samples.is_empty() {
        return Err(VoiceError::InvalidWav("аудиоданные пусты".to_string()));
    }

    Ok(DecodedWav {
        sample_rate: sr,
        channels: ch,
        samples,
    })
}

/// Применяет множитель громкости (`0.0..=2.0`), кодирует обратно в PCM 16-bit WAV
/// и рассчитывает статистику + форму волны для интерфейса.
pub fn encode_pcm16_with_volume(
    decoded: &DecodedWav,
    volume: f32,
    waveform_buckets: usize,
) -> (Vec<u8>, AudioStats) {
    encode_pcm16_processed(decoded, volume, false, None, 0.0, waveform_buckets)
}

/// Изменяет высоту тона на `semitones` (`-12.0..=+12.0`) с сохранением длительности
/// методом Hann-windowed WSOLA (чистый Rust, без внешних библиотек).
pub fn pitch_shift_wsola(decoded: &DecodedWav, semitones: f32) -> DecodedWav {
    let st = semitones.clamp(-12.0, 12.0);
    if st.abs() < 0.05 {
        return decoded.clone();
    }
    let ch = decoded.channels.max(1) as usize;
    let src_frames = decoded.samples.len() / ch;
    let sr = decoded.sample_rate.max(8000) as usize;
    let win_len = ((sr * 32) / 1000).clamp(256, 2048) & !1;
    if src_frames <= win_len + 4 {
        return decoded.clone();
    }

    let factor = 2.0_f64.powf(st as f64 / 12.0);
    let stretched_frames = ((src_frames as f64) * factor)
        .round()
        .max((win_len + 1) as f64) as usize;
    let syn_hop = win_len / 2;
    let search_rad = ((sr * 8) / 1000).clamp(24, 384) as isize;
    let ana_hop = syn_hop as f64 / factor;

    let window: Vec<f32> = (0..win_len)
        .map(|i| {
            let phase = 2.0 * std::f32::consts::PI * (i as f32) / (win_len as f32);
            0.5 * (1.0 - phase.cos())
        })
        .collect();

    let mut out = vec![0.0_f32; stretched_frames * ch];
    let mut weight = vec![0.0_f32; stretched_frames];

    let max_start = src_frames.saturating_sub(win_len) as isize;
    let mut prev_pos: usize = 0;
    let mut out_pos: usize = 0;
    let mut grain_idx: usize = 0;

    while out_pos < stretched_frames {
        let best_pos = if grain_idx == 0 {
            0usize
        } else {
            let nom = (grain_idx as f64 * ana_hop).round() as isize;
            let ref_start = (prev_pos + syn_hop).min(src_frames.saturating_sub(syn_hop));
            let lo = (nom - search_rad).clamp(0, max_start);
            let hi = (nom + search_rad).clamp(0, max_start);

            let mut best = nom.clamp(0, max_start) as usize;
            let mut best_score = f32::NEG_INFINITY;

            // Ищем фазово-согласованное положение по взаимной корреляции перекрытия (по каналу 0).
            for cand in lo..=hi {
                let c = cand as usize;
                let mut dot = 0.0_f32;
                let mut energy = 1e-6_f32;
                let mut k = 0;
                while k < syn_hop {
                    let r = decoded.samples[(ref_start + k) * ch];
                    let s = decoded.samples[(c + k) * ch];
                    dot += r * s;
                    energy += s * s;
                    k += 2;
                }
                let score = dot / energy.sqrt();
                if score > best_score {
                    best_score = score;
                    best = c;
                }
            }
            best
        };

        let copy_len = win_len
            .min(stretched_frames - out_pos)
            .min(src_frames - best_pos);
        for j in 0..copy_len {
            let w = window[j];
            let oi = out_pos + j;
            weight[oi] += w;
            for c in 0..ch {
                out[oi * ch + c] += decoded.samples[(best_pos + j) * ch + c] * w;
            }
        }

        prev_pos = best_pos;
        out_pos = out_pos.saturating_add(syn_hop);
        grain_idx += 1;
    }

    for i in 0..stretched_frames {
        let w = weight[i];
        if w > 1e-4 {
            let inv = 1.0 / w;
            for c in 0..ch {
                out[i * ch + c] *= inv;
            }
        }
    }

    // Возвращаем исходное число кадров (и исходную длительность) линейной интерполяцией.
    let mut final_samples = Vec::with_capacity(src_frames * ch);
    let last_stretched = (stretched_frames - 1) as f64;
    let ratio = if src_frames > 1 {
        last_stretched / (src_frames - 1) as f64
    } else {
        0.0
    };
    for i in 0..src_frames {
        let pos = (i as f64 * ratio).min(last_stretched);
        let idx0 = pos.floor() as usize;
        let idx1 = (idx0 + 1).min(stretched_frames - 1);
        let frac = (pos - idx0 as f64) as f32;
        for c in 0..ch {
            let s0 = out[idx0 * ch + c];
            let s1 = out[idx1 * ch + c];
            final_samples.push(s0 + (s1 - s0) * frac);
        }
    }

    DecodedWav {
        sample_rate: decoded.sample_rate,
        channels: decoded.channels,
        samples: final_samples,
    }
}

/// Передискретизация аудио линейной интерполяцией с сохранением числа каналов.
pub fn resample_linear(decoded: &DecodedWav, target_sr: u32) -> DecodedWav {
    let src_sr = decoded.sample_rate.max(1);
    let dst_sr = target_sr.clamp(8000, 96000);
    let ch = decoded.channels.max(1) as usize;
    let src_frames = decoded.samples.len() / ch;
    if src_sr == dst_sr || src_frames <= 1 {
        return decoded.clone();
    }

    let ratio = dst_sr as f64 / src_sr as f64;
    let dst_frames = ((src_frames as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * ch);
    let last_src = (src_frames - 1) as f64;

    for i in 0..dst_frames {
        let src_pos = (i as f64 / ratio).min(last_src);
        let idx0 = src_pos.floor() as usize;
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;
        for c in 0..ch {
            let s0 = decoded.samples[idx0 * ch + c];
            let s1 = decoded.samples[idx1 * ch + c];
            out.push(s0 + (s1 - s0) * frac);
        }
    }

    DecodedWav {
        sample_rate: dst_sr,
        channels: decoded.channels,
        samples: out,
    }
}

/// Полная обработка PCM-буфера: опциональный WSOLA сдвиг высоты тона,
/// опциональная передискретизация, опциональная пиковая нормализация до −1.0 dBFS,
/// масштабирование громкости и кодирование в PCM 16-bit WAV.
pub fn encode_pcm16_processed(
    decoded: &DecodedWav,
    volume: f32,
    normalize_peak: bool,
    target_sample_rate: Option<u32>,
    pitch_shift_semitones: f32,
    waveform_buckets: usize,
) -> (Vec<u8>, AudioStats) {
    let owned_pitched;
    let after_pitch = if pitch_shift_semitones.abs() >= 0.05 {
        owned_pitched = pitch_shift_wsola(decoded, pitch_shift_semitones);
        &owned_pitched
    } else {
        decoded
    };

    let owned_resampled;
    let working = if let Some(sr) = target_sample_rate {
        owned_resampled = resample_linear(after_pitch, sr);
        &owned_resampled
    } else {
        after_pitch
    };

    // Целевой пик: −1.0 dBFS (~0.89125) для безопасного запаса перед монтажом.
    let target_peak = 10.0_f32.powf(-1.0 / 20.0);
    let norm_gain = if normalize_peak {
        let raw_peak = working
            .samples
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        if raw_peak > 1e-4 {
            target_peak / raw_peak
        } else {
            1.0
        }
    } else {
        1.0
    };

    // При нормализации громкость выше 1/target_peak (≈ +1 dB) вывела бы пик за 0 dBFS,
    // поэтому усиление ограничивается. Без нормализации громкость работает как раньше.
    let mut volume_gain = volume.clamp(0.0, 2.0);
    if normalize_peak {
        volume_gain = volume_gain.min(0.999 / target_peak);
    }
    let gain = norm_gain * volume_gain;
    let mut clipped: u64 = 0;
    let mut peak: f32 = 0.0;
    let mut pcm_bytes = Vec::with_capacity(working.samples.len() * 2);

    let mut scaled_abs = Vec::with_capacity(working.samples.len());
    for &s in &working.samples {
        let boosted = s * gain;
        if boosted.abs() > 1.0 {
            clipped = clipped.saturating_add(1);
        }
        let clamped = boosted.clamp(-1.0, 1.0);
        let a = clamped.abs();
        if a > peak {
            peak = a;
        }
        scaled_abs.push(a);
        let q = (clamped * 32767.0).round() as i16;
        pcm_bytes.extend_from_slice(&q.to_le_bytes());
    }

    let wav_bytes = build_pcm16_wav_header(working.sample_rate, working.channels, pcm_bytes);

    let frames = (working.samples.len() as u64) / (working.channels.max(1) as u64);
    let duration_secs = frames as f32 / working.sample_rate.max(1) as f32;
    let peak_dbfs = if peak > 1e-6 {
        20.0 * peak.log10()
    } else {
        -96.0
    };
    let waveform = compute_waveform_buckets(&scaled_abs, waveform_buckets.max(16));

    let stats = AudioStats {
        sample_rate: working.sample_rate,
        channels: working.channels,
        bits_per_sample: 16,
        frames,
        duration_secs,
        file_bytes: wav_bytes.len(),
        peak_abs: peak,
        peak_dbfs,
        clipped_samples: clipped,
        waveform,
    };
    (wav_bytes, stats)
}

fn build_pcm16_wav_header(sample_rate: u32, channels: u16, pcm_data: Vec<u8>) -> Vec<u8> {
    let data_len = pcm_data.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate
        .saturating_mul(channels as u32)
        .saturating_mul(2);
    let block_align = channels.saturating_mul(2);

    let mut out = Vec::with_capacity(44 + pcm_data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&pcm_data);
    out
}

pub fn compute_waveform_buckets(abs_samples: &[f32], bucket_count: usize) -> Vec<f32> {
    if abs_samples.is_empty() || bucket_count == 0 {
        return Vec::new();
    }
    let total = abs_samples.len();
    let mut out = Vec::with_capacity(bucket_count);
    for i in 0..bucket_count {
        let start = i * total / bucket_count;
        let end = ((i + 1) * total / bucket_count).max(start + 1).min(total);
        let mut max_v = 0.0_f32;
        for &v in &abs_samples[start..end] {
            if v > max_v {
                max_v = v;
            }
        }
        out.push(max_v.clamp(0.0, 1.0));
    }
    out
}

/// Удобный вспомогательный синтезатор для тестов: генерирует синусоидальный PCM 16-bit WAV.
pub fn generate_sine_wav(sample_rate: u32, freq_hz: f32, duration_secs: f32, amp: f32) -> Vec<u8> {
    let total = ((sample_rate as f32) * duration_secs).round().max(1.0) as usize;
    let mut pcm = Vec::with_capacity(total * 2);
    for n in 0..total {
        let t = n as f32 / sample_rate as f32;
        let v = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amp.clamp(0.0, 1.0);
        let q = (v * 32767.0).round() as i16;
        pcm.extend_from_slice(&q.to_le_bytes());
    }
    build_pcm16_wav_header(sample_rate, 1, pcm)
}

/// Атомарная запись WAV-файла с явной защитой от перезаписи существующих файлов.
pub fn save_wav_atomic(path: &Path, wav_bytes: &[u8], allow_overwrite: bool) -> VoiceResult<()> {
    if path.exists() && !allow_overwrite {
        return Err(VoiceError::FileAlreadyExists(path.to_path_buf()));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| VoiceError::Io {
        context: format!("Не удалось создать папку {}", parent.display()),
        message: e.to_string(),
    })?;

    let seq = TEMP_WAV_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".nexoravoice-tmp-{}-{}-{seq}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let tmp_path: PathBuf = parent.join(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(wav_bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(VoiceError::Io {
            context: format!("Не удалось записать временный файл {}", tmp_path.display()),
            message: e.to_string(),
        });
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(VoiceError::Io {
            context: format!("Не удалось сохранить файл {}", path.display()),
            message: e.to_string(),
        });
    }
    Ok(())
}
