use super::PadConfig;
use crate::state::SAMPLE_RATE;
use rubato::audioadapter::{Adapter, AdapterMut};
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

pub(super) const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SECONDS: usize = 120;

pub(super) fn cleanup_orphaned_sound_files(pads: &[PadConfig]) {
    let dir = crate::state::sounds_dir_path();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let referenced = pads.iter().any(|pad| pad.path.as_deref() == Some(path.as_path()));
        if !referenced {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn fnv1a(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn sanitize_stem(text: &str) -> String {
    let out: String = text.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(40).collect();
    let out = out.trim_matches('_');
    if out.is_empty() { String::from("sound") } else { out.to_string() }
}

pub fn managed_sound_path(source: &Path) -> PathBuf {
    let dir = crate::state::sounds_dir_path();
    let mut h = 0xcbf29ce484222325u64;
    h = fnv1a(h, source.to_string_lossy().as_bytes());
    if let Ok(meta) = std::fs::metadata(source) {
        h = fnv1a(h, &meta.len().to_le_bytes());
    }
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open(source) {
            let mut buf = [0u8; 8192];
            if let Ok(n) = f.read(&mut buf) {
                h = fnv1a(h, &buf[..n]);
            }
        }
    }
    let stem = sanitize_stem(source.file_stem().and_then(|s| s.to_str()).unwrap_or("sound"));
    let ext_raw = source.extension().and_then(|s| s.to_str()).unwrap_or("");
    let ext: String = ext_raw.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    if ext.is_empty() {
        dir.join(format!("{h:016x}_{stem}"))
    } else {
        dir.join(format!("{h:016x}_{stem}.{ext}"))
    }
}

pub fn managed_download_path(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = crate::state::sounds_dir_path();
    let mut h = 0xcbf29ce484222325u64;
    h = fnv1a(h, name.as_bytes());
    h = fnv1a(h, &(bytes.len() as u64).to_le_bytes());
    h = fnv1a(h, &bytes[..bytes.len().min(8192)]);
    dir.join(format!("{h:016x}_{}.mp3", sanitize_stem(name)))
}

pub(super) fn in_managed_dir(path: &Path) -> bool {
    path.parent() == Some(crate::state::sounds_dir_path().as_path())
}

#[derive(Debug)]
pub struct DecodedClip {
    pub samples: Arc<Vec<f32>>,
    pub seconds: f32,
    pub source_rate: u32,
    pub source_channels: u16,
    pub warning: Option<String>,
}

pub(super) struct DecodeJob {
    pub(super) pad: usize,
    pub(super) generation: u64,
    pub(super) path: PathBuf,
    pub(super) assign_choke: bool,
}

pub(super) struct DecodeResult {
    pub(super) pad: usize,
    pub(super) generation: u64,
    pub(super) assign_choke: bool,
    pub(super) result: Result<DecodedClip, String>,
}

pub(super) fn resample_to_48k(input: &[f32], in_rate: u32) -> Result<Vec<f32>, String> {
    if in_rate == SAMPLE_RATE {
        return Ok(input.to_vec());
    }
    if in_rate == 0 {
        return Err(String::from("Неизвестная частота дискретизации файла"));
    }
    if input.is_empty() {
        return Err(String::from("Пустой аудиофайл"));
    }
    let ratio = f64::from(SAMPLE_RATE) / f64::from(in_rate);
    let params = SincInterpolationParameters::new(64, WindowFunction::BlackmanHarris2);
    let mut resampler = Async::<f32>::new_sinc(ratio, 1.01, &params, 1024, 1, FixedAsync::Input).map_err(|e| format!("Ресемплер файла: {e}"))?;
    let needed_len = resampler.process_all_needed_output_len(input.len());
    let mut in_buf = InterleavedOwned::new(0.0, 1, input.len());
    in_buf.copy_from_slice_to_channel(0, 0, input);
    let mut out_buf = InterleavedOwned::new(0.0, 1, needed_len);
    let (_consumed, produced) = resampler.process_all_into_buffer(&in_buf, &mut out_buf, input.len(), None).map_err(|e| format!("Ресемплер файла: {e}"))?;
    if produced == 0 {
        return Err(String::from("Пустой аудиофайл"));
    }
    let mut out = vec![0.0f32; produced];
    out_buf.copy_from_channel_to_slice(0, 0, &mut out);
    for sample in out.iter_mut() {
        if !sample.is_finite() {
            *sample = 0.0;
        }
    }
    Ok(out)
}

pub fn decode_file(path: &Path) -> Result<DecodedClip, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Файл недоступен: {} ({e})", path.display()))?;
    if !meta.is_file() {
        return Err(format!("Это не файл: {}", path.display()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(String::from("Файл слишком большой (макс. 64 МБ)"));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("Файл недоступен: {} ({e})", path.display()))?;
    let mss = symphonia::core::io::MediaSourceStream::new(Box::new(file), Default::default());
    let ext = path.extension().and_then(|e| e.to_str()).map(|s| s.to_string());
    decode_source(mss, ext.as_deref())
}

pub fn decode_bytes(bytes: Vec<u8>, ext: &str) -> Result<DecodedClip, String> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(String::from("Файл слишком большой (макс. 64 МБ)"));
    }
    if bytes.is_empty() {
        return Err(String::from("Пустой файл"));
    }
    let mss = symphonia::core::io::MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    decode_source(mss, Some(ext))
}

fn decode_source(mss: symphonia::core::io::MediaSourceStream, ext: Option<&str>) -> Result<DecodedClip, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error as SymError;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream as MssAlias;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    let _ = std::mem::size_of::<MssAlias>();
    let mut hint = Hint::new();
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()).map_err(|e| format!("Не удалось распознать аудиофайл: {e}"))?;
    let mut format = probed.format;
    let (track_id, codec_params, source_rate, channels_count) = {
        let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or_else(|| String::from("В файле нет аудиодорожки"))?;
        let rate = track.codec_params.sample_rate.ok_or_else(|| String::from("Неизвестная частота дискретизации файла"))?;
        let count = track.codec_params.channels.map(|c| c.count()).filter(|n| *n > 0).ok_or_else(|| String::from("Неизвестное число каналов файла"))?;
        (track.id, track.codec_params.clone(), rate, count)
    };
    if source_rate == 0 {
        return Err(String::from("Неизвестная частота дискретизации файла"));
    }
    let mut decoder = symphonia::default::get_codecs().make(&codec_params, &DecoderOptions::default()).map_err(|e| format!("Кодек не поддерживается (доступны MP3, PCM WAV, Ogg Vorbis, FLAC): {e}"))?;
    let frame_limit = (source_rate as usize).saturating_mul(MAX_SECONDS);
    let mut mono: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut sample_spec: Option<symphonia::core::audio::SignalSpec> = None;
    let mut decode_errors = 0usize;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(ref e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(_) => {
                decode_errors += 1;
                continue;
            }
        };
        let spec = *decoded.spec();
        let pkt_channels = spec.channels.count().max(1);
        let needed_samples = decoded.capacity().saturating_mul(pkt_channels);
        let replace_buf = match (&sample_buf, sample_spec) {
            (Some(buf), Some(saved)) => saved != spec || buf.capacity() < needed_samples,
            _ => true,
        };
        if replace_buf {
            sample_buf = Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
            sample_spec = Some(spec);
        }
        let buf = sample_buf.as_mut().unwrap();
        buf.copy_interleaved_ref(decoded);
        let samples = buf.samples();
        let frames = samples.len() / pkt_channels;
        for f in 0..frames {
            let base = f * pkt_channels;
            let mut sum = 0.0f32;
            for c in 0..pkt_channels {
                let v = samples[base + c];
                if v.is_finite() {
                    sum += v;
                }
            }
            mono.push(sum / pkt_channels as f32);
        }
        if mono.len() > frame_limit {
            return Err(format!("Файл слишком длинный (макс. {MAX_SECONDS} сек.)"));
        }
    }
    if mono.is_empty() {
        return Err(String::from("Пустой или повреждённый аудиофайл"));
    }
    let mut peak = 0.0f32;
    for sample in mono.iter_mut() {
        if !sample.is_finite() {
            *sample = 0.0;
        }
        peak = peak.max(sample.abs());
    }
    if peak > 0.999 {
        let scale = 0.999 / peak;
        for sample in mono.iter_mut() {
            *sample *= scale;
        }
    }
    let converted = resample_to_48k(&mono, source_rate)?;
    if converted.len() > (SAMPLE_RATE as usize) * MAX_SECONDS {
        return Err(format!("Файл слишком длинный (макс. {MAX_SECONDS} сек.)"));
    }
    let seconds = converted.len() as f32 / SAMPLE_RATE as f32;
    let warning = if decode_errors > 0 {
        Some(format!("Часть пакетов не декодировалась ({decode_errors})"))
    } else {
        None
    };
    Ok(DecodedClip {
        samples: Arc::new(converted),
        seconds,
        source_rate,
        source_channels: channels_count.min(u16::MAX as usize) as u16,
        warning,
    })
}

pub(super) fn is_builtin_sentinel(path: &Path) -> bool {
    path.to_string_lossy().starts_with("builtin:")
}

pub fn pick_audio_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Выберите аудиофайл для пэда")
        .add_filter("Audio", &["mp3", "wav", "ogg", "flac"])
        .pick_file()
}

pub(super) fn run_decode_worker(job_rx: mpsc::Receiver<super::storage::DecodeJob>, res_tx: mpsc::SyncSender<super::storage::DecodeResult>, shutdown: Arc<AtomicBool>, ctx: Option<egui::Context>) {
    while let Ok(job) = job_rx.recv() {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }
        let result = decode_file(&job.path);
        if shutdown.load(Ordering::Relaxed) {
            break;
        }
        if res_tx.send(DecodeResult { pad: job.pad, generation: job.generation, assign_choke: job.assign_choke, result }).is_err() {
            break;
        }
        if let Some(ctx) = &ctx {
            ctx.request_repaint();
        }
    }
}

