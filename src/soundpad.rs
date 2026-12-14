use crate::state::{db_to_linear, SAMPLE_RATE};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::audioadapter::{Adapter, AdapterMut};
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

pub const PAD_COUNT: usize = 16;
pub const MAX_VOICES: usize = 8;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SECONDS: usize = 120;
const RT_CMD_CAP: usize = 128;
const RETIRE_CAP: usize = 64;
const DECODE_QUEUE_CAP: usize = 32;
const RESULT_CAP: usize = 32;
const HOTKEY_EVENT_CAP: usize = 64;
const PENDING_RT_CAP: usize = 256;
const STOP_TARGET: u8 = 16;
const PRESET_CODE_BASE: u8 = 100;
const PALETTE: [[u8; 3]; 16] = [
    [248, 113, 113], [251, 146, 60], [251, 191, 36], [74, 222, 128],
    [45, 212, 191], [56, 189, 248], [96, 165, 250], [167, 139, 250],
    [232, 121, 249], [244, 114, 182], [148, 163, 184], [52, 211, 153],
    [163, 230, 53], [250, 204, 21], [129, 140, 248], [45, 212, 191],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    Restart,
    Overlay,
}

impl Default for PlayMode {
    fn default() -> Self {
        Self::Restart
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PadConfig {
    pub name: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub color: [u8; 3],
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub mode: PlayMode,
    #[serde(default)]
    pub hotkey: Option<String>,
    #[serde(default)]
    pub choke_group: u8,
}

pub fn default_pad(index: usize) -> PadConfig {
    PadConfig {
        name: format!("Pad {}", index + 1),
        path: None,
        gain_db: 0.0,
        color: PALETTE[index % PALETTE.len()],
        icon: String::new(),
        mode: PlayMode::Restart,
        hotkey: None,
        choke_group: 0,
    }
}

fn clamp_gain_db(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-30.0, 18.0) } else { 0.0 }
}

fn cleanup_orphaned_sound_files(pads: &[PadConfig]) {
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

fn check_pad(pad: usize) -> Result<(), String> {
    if pad >= PAD_COUNT { Err(String::from("Неверный номер пэда")) } else { Ok(()) }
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

fn in_managed_dir(path: &Path) -> bool {
    path.parent() == Some(crate::state::sounds_dir_path().as_path())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub fn normalize_hotkey(text: &str) -> Option<String> {
    normalize_hotkey_text(text)
}

fn normalize_hotkey_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<HotKey>().ok().map(|h| h.to_string())
}

impl PadConfig {
    pub fn sanitized(mut self, index: usize) -> Self {
        let name = self.name.trim().to_string();
        self.name = if name.is_empty() {
            format!("Pad {}", index + 1)
        } else {
            truncate_chars(&name, 48)
        };
        self.gain_db = clamp_gain_db(self.gain_db);
        self.icon = truncate_chars(self.icon.trim(), 4);
        if self.choke_group > 4 {
            self.choke_group = 0;
        }
        self.hotkey = self.hotkey.and_then(|h| normalize_hotkey_text(&h));
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundpadConfig {
    #[serde(default)]
    pub pads: Vec<PadConfig>,
    #[serde(default)]
    pub master_gain_db: f32,
    #[serde(default)]
    pub pad_monitor: bool,
    #[serde(default)]
    pub stop_hotkey: Option<String>,
}

impl Default for SoundpadConfig {
    fn default() -> Self {
        Self {
            pads: (0..PAD_COUNT).map(default_pad).collect(),
            master_gain_db: 0.0,
            pad_monitor: false,
            stop_hotkey: None,
        }
    }
}

impl SoundpadConfig {
    pub fn sanitized(mut self) -> Self {
        self.pads = self.pads.into_iter().enumerate().map(|(i, p)| p.sanitized(i)).collect();
        while self.pads.len() < PAD_COUNT {
            let i = self.pads.len();
            self.pads.push(default_pad(i));
        }
        self.pads.truncate(PAD_COUNT);
        self.master_gain_db = clamp_gain_db(self.master_gain_db);
        self.stop_hotkey = self.stop_hotkey.and_then(|h| normalize_hotkey_text(&h));
        let mut seen: HashSet<String> = HashSet::new();
        for pad in self.pads.iter_mut() {
            if let Some(h) = pad.hotkey.take() {
                if seen.insert(h.clone()) {
                    pad.hotkey = Some(h);
                }
            }
        }
        if let Some(h) = self.stop_hotkey.take() {
            if seen.insert(h.clone()) {
                self.stop_hotkey = Some(h);
            }
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PadStatus {
    Empty,
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct PadSnapshot {
    pub index: usize,
    pub name: String,
    pub path: Option<PathBuf>,
    pub gain_db: f32,
    pub color: [u8; 3],
    pub icon: String,
    pub mode: PlayMode,
    pub hotkey: Option<String>,
    pub choke_group: u8,
    pub status: PadStatus,
    pub clip_seconds: Option<f32>,
    pub active_voices: u32,
    pub source_rate: Option<u32>,
    pub source_channels: Option<u16>,
    pub progress: f32,
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotkeyTarget {
    Pad(usize),
    StopAll,
}

impl HotkeyTarget {
    pub fn code(self) -> u8 {
        match self {
            Self::Pad(i) => i.min(PAD_COUNT - 1) as u8,
            Self::StopAll => STOP_TARGET,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        if code == STOP_TARGET {
            Some(Self::StopAll)
        } else if (code as usize) < PAD_COUNT {
            Some(Self::Pad(code as usize))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub enum RtCommand {
    LoadClip { pad: usize, clip: Arc<Vec<f32>> },
    UnloadClip { pad: usize },
    Play { pad: usize, mode: PlayMode, choke_group: u8, pad_gen: u64, stop_gen: u64 },
    StopPad { pad: usize, pad_gen: u64 },
    StopAll { stop_gen: u64 },
    PreviewClip { clip: Arc<Vec<f32>> },
}

#[derive(Debug)]
pub struct DecodedClip {
    pub samples: Arc<Vec<f32>>,
    pub seconds: f32,
    pub source_rate: u32,
    pub source_channels: u16,
    pub warning: Option<String>,
}

struct DecodeJob {
    pad: usize,
    generation: u64,
    path: PathBuf,
    assign_choke: bool,
}

struct DecodeResult {
    pad: usize,
    generation: u64,
    assign_choke: bool,
    result: Result<DecodedClip, String>,
}

fn resample_to_48k(input: &[f32], in_rate: u32) -> Result<Vec<f32>, String> {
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

fn is_builtin_sentinel(path: &Path) -> bool {
    path.to_string_lossy().starts_with("builtin:")
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (((self.0 >> 40) as f32) / 8388608.0) - 1.0
    }
    fn range(&mut self) -> f32 {
        (self.next() + 1.0) * 0.5
    }
}

fn finish_builtin(mut buf: Vec<f32>) -> Arc<Vec<f32>> {
    let peak = buf.iter().fold(0.0f32, |a, &s| a.max(s.abs())).max(1.0e-6);
    let g = 0.89 / peak;
    for s in buf.iter_mut() {
        *s *= g;
    }
    Arc::new(buf)
}

fn add_echo(buf: &mut [f32], delay: usize, gain: f32) {
    let src: Vec<f32> = buf.to_vec();
    for i in delay..buf.len() {
        buf[i] += gain * src[i - delay];
    }
}

fn synth_airhorn() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 1.1f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let freqs = [420.0f32, 530.0f32, 630.0f32];
    let gains = [0.5f32, 0.35, 0.3];
    let mut phases = [0.0f32; 3];
    for i in 0..n {
        let t = i as f32 / sr;
        let vib = 1.0 + 0.004 * (2.0 * std::f32::consts::PI * 5.3 * t).sin();
        let attack = (t / 0.008).clamp(0.0, 1.0);
        let rel_t = (dur - t) / 0.15;
        let release = if rel_t < 1.0 { 0.15 + 0.85 * rel_t.max(0.0) } else { 1.0 };
        let env = attack * release;
        let mut x = 0.0f32;
        for k in 0..3 {
            phases[k] += freqs[k] * vib / sr;
            let ph = phases[k] - phases[k].floor();
            x += gains[k] * (2.0 * ph - 1.0);
        }
        buf[i] = (1.6 * x).tanh() * env;
    }
    add_echo(&mut buf, (0.07 * sr) as usize, 0.22);
    add_echo(&mut buf, (0.14 * sr) as usize, 0.12);
    finish_builtin(buf)
}

fn synth_vine_boom() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 1.3f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    let mut rng = Lcg(12345);
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 38.0 + 102.0 * (-5.0 * t).exp();
        phase += f / sr;
        let ph = 2.0 * std::f32::consts::PI * phase;
        let mut x = ph.sin() + 0.35 * (2.0 * ph).sin() + 0.12 * (3.0 * ph).sin();
        let attack = (t / 0.004).clamp(0.0, 1.0);
        x = (2.0 * x).tanh() * (-t / 0.38).exp() * attack;
        if t < 0.02 {
            x += rng.next() * 0.25 * (-t / 0.006).exp();
        }
        buf[i] = x;
    }
    finish_builtin(buf)
}

fn synth_bonk() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 0.6f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    let ratios = [1.0f32, 2.71, 5.43];
    let gains = [1.0f32, 0.35, 0.12];
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 520.0 - 220.0 * (-14.0 * t).exp();
        phase += f / sr;
        let mut x = 0.0f32;
        for k in 0..3 {
            x += gains[k] * (2.0 * std::f32::consts::PI * ratios[k] * phase).sin();
        }
        let attack = (t / 0.002).clamp(0.0, 1.0);
        buf[i] = (1.8 * x).tanh() * (-t * 7.0).exp() * attack;
    }
    add_echo(&mut buf, (0.09 * sr) as usize, 0.28);
    add_echo(&mut buf, (0.19 * sr) as usize, 0.13);
    finish_builtin(buf)
}

fn synth_sad_trombone() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let notes = [(233.08f32, 0.45f32), (220.0, 0.45), (207.65, 0.45), (196.0, 1.25)];
    let total: f32 = notes.iter().map(|x| x.1).sum();
    let n = (sr * total) as usize;
    let mut buf = vec![0.0f32; n];
    let mut idx = 0usize;
    let mut start = 0.0f32;
    for (ni, &(freq0, dur)) in notes.iter().enumerate() {
        let count = (sr * dur) as usize;
        let mut phase = 0.0f32;
        let mut lp = 0.0f32;
        for j in 0..count {
            if idx >= n {
                break;
            }
            let t = j as f32 / sr;
            let frac = t / dur;
            let mut f = freq0;
            if ni == 3 {
                let depth = 0.018 * frac;
                f *= 1.0 + depth * (2.0 * std::f32::consts::PI * 5.0 * t).sin();
                f *= 1.0 - 0.035 * frac * frac;
            }
            phase += f / sr;
            let ph = phase - phase.floor();
            let saw = 2.0 * ph - 1.0;
            lp += 0.22 * (saw - lp);
            let p = 2.0 * std::f32::consts::PI * phase;
            let mut x = 0.65 * lp + 0.5 * p.sin() + 0.22 * (2.0 * p).sin();
            let attack = (t / 0.04).clamp(0.0, 1.0);
            let rel = ((dur - t) / 0.08).clamp(0.0, 1.0);
            let env = attack * (0.25 + 0.75 * rel);
            x *= env;
            buf[idx] = (1.3 * x).tanh();
            idx += 1;
        }
        start += dur;
        let _ = start;
    }
    finish_builtin(buf)
}

fn synth_crickets() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 3.2f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut rng = Lcg(777);
    for i in 0..n {
        let t = i as f32 / sr;
        let cyc = t.rem_euclid(0.85);
        let burst = if cyc < 0.5 {
            let u = cyc / 0.5;
            (std::f32::consts::PI * u).sin().powf(2.0)
        } else {
            0.0
        };
        let cyc2 = (t + 0.31).rem_euclid(1.15);
        let burst2 = if cyc2 < 0.55 {
            let u = cyc2 / 0.55;
            (std::f32::consts::PI * u).sin().powf(2.0)
        } else {
            0.0
        };
        let am1 = (0.5 + 0.5 * (2.0 * std::f32::consts::PI * 19.0 * t).sin()).powf(3.0);
        let am2 = (0.5 + 0.5 * (2.0 * std::f32::consts::PI * 23.0 * t + 1.7).sin()).powf(3.0);
        let x1 = (2.0 * std::f32::consts::PI * 4200.0 * t).sin() + 0.6 * (2.0 * std::f32::consts::PI * 4450.0 * t + 1.3).sin();
        let x2 = (2.0 * std::f32::consts::PI * 4600.0 * t + 0.7).sin();
        buf[i] = (burst * am1 * x1 * 0.55 + burst2 * am2 * x2 * 0.35) + rng.next() * 0.012;
    }
    finish_builtin(buf)
}

fn synth_laser() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 0.5f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 180.0 + 2220.0 * (-9.0 * t).exp();
        phase += f / sr;
        let ph = 2.0 * std::f32::consts::PI * phase;
        let mut x = (ph + 1.6 * ph.sin()).sin() + 0.35 * (2.0 * ph).sin();
        let attack = (t / 0.004).clamp(0.0, 1.0);
        x *= attack * (-t * 5.5).exp();
        buf[i] = (1.4 * x).tanh();
    }
    finish_builtin(buf)
}

fn synth_siren() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 2.4f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 800.0 + 300.0 * (2.0 * std::f32::consts::PI * 0.5 * t).sin();
        phase += f / sr;
        let ph = phase - phase.floor();
        let saw = 2.0 * ph - 1.0;
        let p = 2.0 * std::f32::consts::PI * phase;
        let x = 0.55 * saw + 0.65 * p.sin();
        let attack = (t / 0.12).clamp(0.0, 1.0);
        let rel = ((dur - t) / 0.25).clamp(0.0, 1.0);
        let env = attack * (0.2 + 0.8 * rel);
        buf[i] = (1.7 * x).tanh() * env;
    }
    finish_builtin(buf)
}

fn synth_applause() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 1.8f32;
    let n = (sr * dur) as usize;
    let mut rng = Lcg(424242);
    let mut noise = vec![0.0f32; n];
    let mut lp_fast = 0.0f32;
    let mut lp_slow = 0.0f32;
    for i in 0..n {
        let w = rng.next();
        lp_fast += 0.35 * (w - lp_fast);
        lp_slow += 0.015 * (w - lp_slow);
        noise[i] = (lp_fast - lp_slow) * 1.6;
    }
    let mut events: Vec<(usize, f32)> = Vec::new();
    let mut t = 0.04f32;
    while t < 1.65 {
        let density = (-t * 1.1).exp();
        let gain = (0.35 + 0.65 * rng.range()) * (0.3 + 0.7 * density);
        events.push(((t * sr) as usize, gain));
        let step = 0.004 + rng.range() * rng.range() * 0.08;
        t += step;
    }
    let mut buf = vec![0.0f32; n];
    for i in 0..n {
        let tt = i as f32 / sr;
        let attack = (tt / 0.08).clamp(0.0, 1.0);
        let tail = (-tt * 1.15).exp() * 0.75 + 0.25;
        buf[i] = noise[i] * 0.30 * attack * tail;
    }
    let clap_len = (0.09 * sr) as usize;
    for &(start_idx, gain) in &events {
        let end = (start_idx + clap_len).min(n);
        for j in start_idx..end {
            let k = (j - start_idx) as f32;
            let dec = (-k / (0.028 * sr)).exp();
            buf[j] += noise[j] * gain * dec * 2.4;
        }
    }
    for s in buf.iter_mut() {
        *s = (1.2 * *s).tanh();
    }
    finish_builtin(buf)
}

fn builtin_sound(pad: usize) -> (&'static str, Arc<Vec<f32>>) {
    match pad {
        0 => ("Airhorn", synth_airhorn()),
        1 => ("Vine Boom", synth_vine_boom()),
        2 => ("Bonk", synth_bonk()),
        3 => ("Сад Тромбон", synth_sad_trombone()),
        4 => ("Сверчки", synth_crickets()),
        5 => ("Лазер", synth_laser()),
        6 => ("Сирена", synth_siren()),
        _ => ("Аплодисменты", synth_applause()),
    }
}
pub fn pick_audio_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Выберите аудиофайл для пэда")
        .add_filter("Audio", &["mp3", "wav", "ogg", "flac"])
        .pick_file()
}

struct ControlInner {
    config: SoundpadConfig,
    clips: [Option<Arc<Vec<f32>>>; PAD_COUNT],
    clip_seconds: [Option<f32>; PAD_COUNT],
    clip_source: [Option<(u32, u16)>; PAD_COUNT],
    status: [PadStatus; PAD_COUNT],
    pending_rt: VecDeque<RtCommand>,
    last_error: String,
    load_error: String,
    registered: HashMap<u8, HotKey>,
    save_dirty: bool,
    last_save: Instant,
}

pub struct PadRtState {
    pad_gain_bits: [AtomicU32; PAD_COUNT],
    master_gain_bits: AtomicU32,
    pad_monitor: AtomicBool,
    stop_gen: AtomicU64,
    pad_gen: [AtomicU64; PAD_COUNT],
    tel_active: [AtomicU32; PAD_COUNT],
    tel_progress: [AtomicU32; PAD_COUNT],
    tel_voices: AtomicU32,
}

impl PadRtState {
    pub fn master_gain_linear(&self) -> f32 {
        f32::from_bits(self.master_gain_bits.load(Ordering::Relaxed))
    }

    pub fn pad_gain_linear(&self, pad: usize) -> f32 {
        if pad >= PAD_COUNT {
            return 0.0;
        }
        f32::from_bits(self.pad_gain_bits[pad].load(Ordering::Relaxed))
    }

    pub fn pad_monitor(&self) -> bool {
        self.pad_monitor.load(Ordering::Relaxed)
    }

    pub fn stop_generation(&self) -> u64 {
        self.stop_gen.load(Ordering::Relaxed)
    }

    pub fn pad_generation(&self, pad: usize) -> u64 {
        if pad >= PAD_COUNT {
            return 0;
        }
        self.pad_gen[pad].load(Ordering::Relaxed)
    }
}

pub struct PadControl {
    inner: Mutex<ControlInner>,
    cmd_prod: Mutex<Option<HeapProd<RtCommand>>>,
    retire_cons: Mutex<Option<HeapCons<Arc<Vec<f32>>>>>,
    rt: Arc<PadRtState>,
    import_gen: [AtomicU64; PAD_COUNT],
    decode_tx: Mutex<Option<mpsc::SyncSender<DecodeJob>>>,
    result_rx: Mutex<Option<mpsc::Receiver<DecodeResult>>>,
    worker_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
    decode_shutdown: Arc<AtomicBool>,
    egui_ctx: Option<egui::Context>,
    hotkey_rx: Mutex<Option<mpsc::Receiver<u8>>>,
    hotkey_manager: Mutex<Option<GlobalHotKeyManager>>,
    hotkey_ids: Arc<Mutex<HashMap<u32, u8>>>,
    hotkey_pressed: Arc<Mutex<HashMap<u32, bool>>>,
    hotkey_tx: mpsc::SyncSender<u8>,
    preset_hotkey_names: Mutex<HashMap<u8, String>>,
    preset_events: Mutex<Vec<String>>,
    config_dirty: Arc<AtomicBool>,
}

static HOTKEY_HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

fn run_decode_worker(job_rx: mpsc::Receiver<DecodeJob>, res_tx: mpsc::SyncSender<DecodeResult>, shutdown: Arc<AtomicBool>, ctx: Option<egui::Context>) {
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

impl PadControl {
    pub fn with_config(ctx: Option<egui::Context>, mut config: SoundpadConfig, enable_hotkeys: bool) -> Arc<Self> {
        config = config.sanitized();
        let _ = crate::state::ensure_sounds_dir();
        let mut pads_changed = false;
        for (i, pad) in config.pads.iter_mut().enumerate() {
            let broken = pad.path.as_ref().map(|p| !is_builtin_sentinel(p) && !p.exists()).unwrap_or(false);
            if broken {
                *pad = default_pad(i);
                pads_changed = true;
            }
        }
        cleanup_orphaned_sound_files(&config.pads);
        let (hotkey_tx, hotkey_rx) = mpsc::sync_channel::<u8>(HOTKEY_EVENT_CAP);
        let hotkey_ids: Arc<Mutex<HashMap<u32, u8>>> = Arc::new(Mutex::new(HashMap::new()));
        let hotkey_pressed: Arc<Mutex<HashMap<u32, bool>>> = Arc::new(Mutex::new(HashMap::new()));
        let pad_gain_bits: [AtomicU32; PAD_COUNT] = std::array::from_fn(|i| AtomicU32::new(db_to_linear(config.pads[i].gain_db).to_bits()));
        let mut status: [PadStatus; PAD_COUNT] = std::array::from_fn(|_| PadStatus::Empty);
        for i in 0..PAD_COUNT {
            if config.pads[i].path.is_some() {
                status[i] = PadStatus::Loading;
            }
        }
        let rt = Arc::new(PadRtState {
            pad_gain_bits,
            master_gain_bits: AtomicU32::new(db_to_linear(0.0).to_bits()),
            pad_monitor: AtomicBool::new(false),
            stop_gen: AtomicU64::new(0),
            pad_gen: std::array::from_fn(|_| AtomicU64::new(0)),
            tel_active: std::array::from_fn(|_| AtomicU32::new(0)),
            tel_progress: std::array::from_fn(|_| AtomicU32::new(0)),
            tel_voices: AtomicU32::new(0),
        });
        let control = Arc::new(Self {
            inner: Mutex::new(ControlInner {
                config,
                clips: std::array::from_fn(|_| None),
                clip_seconds: std::array::from_fn(|_| None),
                clip_source: std::array::from_fn(|_| None),
                status,
                pending_rt: VecDeque::new(),
                last_error: String::new(),
                load_error: String::new(),
                registered: HashMap::new(),
                save_dirty: false,
                last_save: Instant::now(),
            }),
            cmd_prod: Mutex::new(None),
            retire_cons: Mutex::new(None),
            rt,
            import_gen: std::array::from_fn(|_| AtomicU64::new(0)),
            decode_tx: Mutex::new(None),
            result_rx: Mutex::new(None),
            worker_handle: Mutex::new(None),
            decode_shutdown: Arc::new(AtomicBool::new(false)),
            egui_ctx: ctx.clone(),
            hotkey_rx: Mutex::new(Some(hotkey_rx)),
            hotkey_manager: Mutex::new(None),
            hotkey_ids: hotkey_ids.clone(),
            hotkey_pressed: hotkey_pressed.clone(),
            hotkey_tx,
            preset_hotkey_names: Mutex::new(HashMap::new()),
            preset_events: Mutex::new(Vec::new()),
            config_dirty: Arc::new(AtomicBool::new(pads_changed)),
        });
        {
            let cfg = control.inner.lock().unwrap().config.clone();
            control.rt.master_gain_bits.store(db_to_linear(cfg.master_gain_db).to_bits(), Ordering::Relaxed);
            control.rt.pad_monitor.store(cfg.pad_monitor, Ordering::Relaxed);
        }
        if enable_hotkeys {
            control.install_hotkey_manager(ctx);
            control.register_all_hotkeys();
        }
        let startup_paths: Vec<(usize, PathBuf)> = {
            let inner = control.inner.lock().unwrap();
            inner.config.pads.iter().enumerate().filter_map(|(i, p)| p.path.clone().filter(|path| !is_builtin_sentinel(path)).map(|path| (i, path))).collect()
        };
        for (pad, path) in startup_paths {
            let generation = control.import_gen[pad].load(Ordering::Relaxed);
            if let Err(msg) = control.enqueue_decode(pad, generation, &path) {
                control.set_pad_error(pad, msg);
            }
        }
        for pad in 0..8 {
            let is_builtin = {
                let inner = control.inner.lock().unwrap();
                inner.config.pads[pad].path.as_ref().map(|p| is_builtin_sentinel(p)).unwrap_or(false)
            };
            if is_builtin {
                control.apply_builtin(pad, false);
            }
        }
        control
    }

    fn install_hotkey_manager(&self, ctx: Option<egui::Context>) {
        match GlobalHotKeyManager::new() {
            Ok(manager) => {
                *self.hotkey_manager.lock().unwrap() = Some(manager);
            }
            Err(e) => {
                self.set_last_error(format!("Глобальные горячие клавиши недоступны: {e}"));
                return;
            }
        }
        if let Some(ctx) = ctx {
            if !HOTKEY_HANDLER_INSTALLED.swap(true, Ordering::Relaxed) {
                let tx = self.hotkey_tx.clone();
                let ids = self.hotkey_ids.clone();
                let pressed = self.hotkey_pressed.clone();
                GlobalHotKeyEvent::set_event_handler(Some(Box::new(move |event: GlobalHotKeyEvent| {
                    if event.state != HotKeyState::Pressed {
                        if let Ok(mut map) = pressed.lock() {
                            map.insert(event.id, false);
                        }
                        return;
                    }
                    let already = {
                        let mut map = match pressed.lock() {
                            Ok(m) => m,
                            Err(_) => return,
                        };
                        let was = map.get(&event.id).copied().unwrap_or(false);
                        map.insert(event.id, true);
                        was
                    };
                    if already {
                        return;
                    }
                    let target = ids.lock().ok().and_then(|m| m.get(&event.id).copied());
                    if let Some(code) = target {
                        let _ = tx.try_send(code);
                    }
                    ctx.request_repaint();
                })));
            }
        }
    }

    fn register_all_hotkeys(&self) {
        let entries: Vec<(u8, String)> = {
            let inner = self.inner.lock().unwrap();
            let mut v: Vec<(u8, String)> = Vec::new();
            for (i, pad) in inner.config.pads.iter().enumerate() {
                if let Some(h) = &pad.hotkey {
                    v.push((i as u8, h.clone()));
                }
            }
            if let Some(h) = &inner.config.stop_hotkey {
                v.push((STOP_TARGET, h.clone()));
            }
            v
        };
        for (code, text) in entries {
            if let Err(e) = self.register_one(code, &text) {
                self.set_last_error(e);
            }
        }
    }

    fn register_one(&self, code: u8, text: &str) -> Result<(), String> {
        let parsed: HotKey = text.parse().map_err(|_| format!("Некорректная комбинация клавиш: {text}"))?;
        {
            let guard = self.hotkey_manager.lock().unwrap();
            let manager = guard.as_ref().ok_or_else(|| String::from("Глобальные горячие клавиши недоступны"))?;
            manager.register(parsed).map_err(|e| format!("Комбинация {text} занята системой или недоступна: {e}"))?;
        }
        self.hotkey_ids.lock().unwrap().insert(parsed.id, code);
        self.inner.lock().unwrap().registered.insert(code, parsed);
        Ok(())
    }

    pub fn register_preset_hotkeys(&self, binds: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
        for text in binds.values() {
            text.parse::<HotKey>().map_err(|_| format!("Некорректная комбинация клавиш: {text}"))?;
        }
        let old_codes: Vec<u8> = self.preset_hotkey_names.lock().unwrap().keys().copied().collect();
        for code in old_codes {
            self.unregister_code(code);
        }
        self.preset_hotkey_names.lock().unwrap().clear();
        let mut first_error: Option<String> = None;
        for (idx, (name, text)) in binds.iter().enumerate() {
            if idx > 150 {
                break;
            }
            let code = PRESET_CODE_BASE + idx as u8;
            match self.register_one(code, text) {
                Ok(()) => {
                    self.preset_hotkey_names.lock().unwrap().insert(code, name.clone());
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn drain_preset_hotkey_events(&self) -> Vec<String> {
        std::mem::take(&mut *self.preset_events.lock().unwrap())
    }

    fn unregister_code(&self, code: u8) {
        let old = self.inner.lock().unwrap().registered.remove(&code);
        if let Some(hotkey) = old {
            self.hotkey_ids.lock().unwrap().retain(|_, c| *c != code);
            if let Some(manager) = self.hotkey_manager.lock().unwrap().as_ref() {
                let _ = manager.unregister(hotkey);
            }
        }
    }

    fn set_last_error(&self, msg: String) {
        let mut inner = self.inner.lock().unwrap();
        if !msg.is_empty() {
            inner.last_error = msg;
        }
    }

    fn set_pad_error(&self, pad: usize, msg: String) {
        let mut inner = self.inner.lock().unwrap();
        if pad < PAD_COUNT {
            inner.status[pad] = PadStatus::Failed(msg.clone());
        }
        inner.last_error = msg;
    }

    pub fn last_error(&self) -> String {
        self.inner.lock().unwrap().last_error.clone()
    }

    pub fn load_error(&self) -> String {
        self.inner.lock().unwrap().load_error.clone()
    }

    pub fn clear_last_error(&self) {
        self.inner.lock().unwrap().last_error.clear();
    }

    fn request_save(&self, force: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.save_dirty = true;
            if force {
                inner.last_save = Instant::now();
            }
        }
        if force {
            self.config_dirty.store(true, Ordering::Relaxed);
        }
    }

    pub fn flush_save(&self) {
        self.config_dirty.store(true, Ordering::Relaxed);
        let mut inner = self.inner.lock().unwrap();
        inner.save_dirty = false;
        inner.last_save = Instant::now();
    }

    fn maybe_debounced_save(&self) {
        let due = {
            let inner = self.inner.lock().unwrap();
            inner.save_dirty && inner.last_save.elapsed().as_millis() >= 1000
        };
        if due {
            self.flush_save();
        }
    }

    pub fn config_snapshot(&self) -> SoundpadConfig {
        self.inner.lock().unwrap().config.clone()
    }

    pub fn take_config_dirty(&self) -> bool {
        self.config_dirty.swap(false, Ordering::Relaxed)
    }

    pub fn master_gain_db(&self) -> f32 {
        self.inner.lock().unwrap().config.master_gain_db
    }

    pub fn pad_monitor(&self) -> bool {
        self.rt.pad_monitor.load(Ordering::Relaxed)
    }

    pub fn rt_state(&self) -> Arc<PadRtState> {
        self.rt.clone()
    }

    pub fn set_master_gain_db(&self, db: f32) {
        let db = clamp_gain_db(db);
        self.rt.master_gain_bits.store(db_to_linear(db).to_bits(), Ordering::Relaxed);
        self.inner.lock().unwrap().config.master_gain_db = db;
        self.request_save(true);
    }

    pub fn set_pad_monitor(&self, enabled: bool) {
        self.rt.pad_monitor.store(enabled, Ordering::Relaxed);
        self.inner.lock().unwrap().config.pad_monitor = enabled;
        self.request_save(true);
    }

    pub fn pad_snapshot(&self, pad: usize) -> PadSnapshot {
        let inner = self.inner.lock().unwrap();
        if pad >= PAD_COUNT {
            return PadSnapshot {
                index: pad,
                name: String::new(),
                path: None,
                gain_db: 0.0,
                color: [0, 0, 0],
                icon: String::new(),
                mode: PlayMode::Restart,
                hotkey: None,
                choke_group: 0,
                status: PadStatus::Empty,
                clip_seconds: None,
                active_voices: 0,
                source_rate: None,
                source_channels: None,
                progress: 0.0,
                playing: false,
            };
        }
        let cfg = &inner.config.pads[pad];
        let active = self.rt.tel_active[pad].load(Ordering::Relaxed);
        PadSnapshot {
            index: pad,
            name: cfg.name.clone(),
            path: cfg.path.clone(),
            gain_db: cfg.gain_db,
            color: cfg.color,
            icon: cfg.icon.clone(),
            mode: cfg.mode,
            hotkey: cfg.hotkey.clone(),
            choke_group: cfg.choke_group,
            status: inner.status[pad].clone(),
            clip_seconds: inner.clip_seconds[pad],
            active_voices: active,
            source_rate: inner.clip_source[pad].map(|c| c.0),
            source_channels: inner.clip_source[pad].map(|c| c.1),
            progress: f32::from_bits(self.rt.tel_progress[pad].load(Ordering::Relaxed)),
            playing: active > 0,
        }
    }

    pub fn active_mask(&self) -> [bool; PAD_COUNT] {
        let mut mask = [false; PAD_COUNT];
        for i in 0..PAD_COUNT { mask[i] = self.rt.tel_active[i].load(Ordering::Relaxed) > 0; }
        mask
    }

    pub fn any_active(&self) -> bool {
        self.rt.tel_active.iter().any(|a| a.load(Ordering::Relaxed) > 0)
    }

    pub fn total_active_voices(&self) -> u32 {
        self.rt.tel_voices.load(Ordering::Relaxed)
    }

    pub fn set_pad_name(&self, pad: usize, name: &str) -> Result<(), String> {
        check_pad(pad)?;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.config.pads[pad].name = truncate_chars(name.trim(), 48);
            if inner.config.pads[pad].name.is_empty() {
                inner.config.pads[pad].name = format!("Pad {}", pad + 1);
            }
        }
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_gain_db(&self, pad: usize, db: f32) -> Result<(), String> {
        check_pad(pad)?;
        let db = clamp_gain_db(db);
        self.rt.pad_gain_bits[pad].store(db_to_linear(db).to_bits(), Ordering::Relaxed);
        self.inner.lock().unwrap().config.pads[pad].gain_db = db;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_mode(&self, pad: usize, mode: PlayMode) -> Result<(), String> {
        check_pad(pad)?;
        self.inner.lock().unwrap().config.pads[pad].mode = mode;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_choke_group(&self, pad: usize, group: u8) -> Result<(), String> {
        check_pad(pad)?;
        let group = if group > 4 { 0 } else { group };
        self.inner.lock().unwrap().config.pads[pad].choke_group = group;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_color(&self, pad: usize, color: [u8; 3]) -> Result<(), String> {
        check_pad(pad)?;
        self.inner.lock().unwrap().config.pads[pad].color = color;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_icon(&self, pad: usize, icon: &str) -> Result<(), String> {
        check_pad(pad)?;
        self.inner.lock().unwrap().config.pads[pad].icon = truncate_chars(icon.trim(), 4);
        self.request_save(true);
        Ok(())
    }

    pub fn pad_hotkey(&self, target: HotkeyTarget) -> Option<String> {
        let inner = self.inner.lock().unwrap();
        match target {
            HotkeyTarget::Pad(i) => inner.config.pads.get(i).and_then(|p| p.hotkey.clone()),
            HotkeyTarget::StopAll => inner.config.stop_hotkey.clone(),
        }
    }


    pub fn set_hotkey(&self, target: HotkeyTarget, value: Option<String>) -> Result<(), String> {
        let code = target.code();
        let text = value.and_then(|v| {
            let t = v.trim().to_string();
            if t.is_empty() { None } else { Some(t) }
        });
        let Some(text) = text else {
            self.unregister_code(code);
            {
                let mut inner = self.inner.lock().unwrap();
                match target {
                    HotkeyTarget::Pad(i) => inner.config.pads[i].hotkey = None,
                    HotkeyTarget::StopAll => inner.config.stop_hotkey = None,
                }
            }
            self.request_save(true);
            return Ok(());
        };
        let parsed: HotKey = text.parse().map_err(|_| format!("Некорректная комбинация клавиш: {text}"))?;
        let canonical = parsed.to_string();
        {
            let inner = self.inner.lock().unwrap();
            for (i, pad) in inner.config.pads.iter().enumerate() {
                if target == HotkeyTarget::Pad(i) {
                    continue;
                }
                if let Some(existing) = &pad.hotkey {
                    if existing.eq_ignore_ascii_case(&canonical) {
                        return Err(format!("Комбинация {canonical} уже назначена пэду {}", i + 1));
                    }
                }
            }
            if target != HotkeyTarget::StopAll {
                if let Some(existing) = &inner.config.stop_hotkey {
                    if existing.eq_ignore_ascii_case(&canonical) {
                        return Err(format!("Комбинация {canonical} уже назначена для Stop All"));
                    }
                }
            }
        }
        let old_hotkey = self.inner.lock().unwrap().registered.get(&code).cloned();
        if let Some(old) = &old_hotkey {
            if old.to_string().eq_ignore_ascii_case(&canonical) {
                return Ok(());
            }
        }
        self.register_one(code, &canonical)?;
        if let Some(old) = old_hotkey {
            let old_id = old.id;
            self.hotkey_ids.lock().unwrap().remove(&old_id);
            if let Some(manager) = self.hotkey_manager.lock().unwrap().as_ref() {
                let _ = manager.unregister(old);
            }
        }
        {
            let mut inner = self.inner.lock().unwrap();
            match target {
                HotkeyTarget::Pad(i) => inner.config.pads[i].hotkey = Some(canonical),
                HotkeyTarget::StopAll => inner.config.stop_hotkey = Some(canonical),
            }
        }
        self.request_save(true);
        Ok(())
    }

    fn ensure_worker(&self) {
        if self.decode_tx.lock().unwrap().is_some() {
            return;
        }
        if self.decode_shutdown.load(Ordering::Relaxed) {
            return;
        }
        let (job_tx, job_rx) = mpsc::sync_channel::<DecodeJob>(DECODE_QUEUE_CAP);
        let (res_tx, res_rx) = mpsc::sync_channel::<DecodeResult>(RESULT_CAP);
        *self.decode_tx.lock().unwrap() = Some(job_tx);
        *self.result_rx.lock().unwrap() = Some(res_rx);
        let shutdown = self.decode_shutdown.clone();
        let ctx = self.egui_ctx.clone();
        let handle = std::thread::spawn(move || {
            run_decode_worker(job_rx, res_tx, shutdown, ctx);
        });
        *self.worker_handle.lock().unwrap() = Some(handle);
    }

    fn enqueue_decode(&self, pad: usize, generation: u64, path: &Path) -> Result<(), String> {
        self.enqueue_decode_flag(pad, generation, path, false)
    }

    fn enqueue_decode_flag(&self, pad: usize, generation: u64, path: &Path, assign_choke: bool) -> Result<(), String> {
        self.ensure_worker();
        let tx = self.decode_tx.lock().unwrap().clone().ok_or_else(|| String::from("Очередь декодирования недоступна"))?;
        tx.try_send(DecodeJob { pad, generation, path: path.to_path_buf(), assign_choke }).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => String::from("Очередь декодирования полна"),
            mpsc::TrySendError::Disconnected(_) => String::from("Фоновый декодер недоступен"),
        })
    }

    fn copy_to_managed(&self, source: &Path) -> Result<PathBuf, String> {
        crate::state::ensure_sounds_dir().map_err(|e| format!("Не удалось создать папку sounds: {e}"))?;
        if in_managed_dir(source) {
            return Ok(source.to_path_buf());
        }
        let managed = managed_sound_path(source);
        std::fs::copy(source, &managed).map_err(|e| format!("Не удалось скопировать звук в папку VoiceDSP\\sounds: {e}"))?;
        Ok(managed)
    }

    fn delete_managed_if_unused(&self, old: &Path) {
        if !in_managed_dir(old) {
            return;
        }
        let used = self.inner.lock().unwrap().config.pads.iter().any(|p| p.path.as_deref() == Some(old));
        if !used {
            let _ = std::fs::remove_file(old);
        }
    }

    pub fn import_file(&self, pad: usize, path: PathBuf) -> Result<(), String> {
        check_pad(pad)?;
        let meta = std::fs::metadata(&path).map_err(|e| format!("Файл недоступен: {} ({e})", path.display()))?;
        if !meta.is_file() {
            return Err(format!("Это не файл: {}", path.display()));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(String::from("Файл слишком большой (макс. 64 МБ)"));
        }
        let managed = self.copy_to_managed(&path)?;
        let old_path: Option<PathBuf>;
        let generation = self.import_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut inner = self.inner.lock().unwrap();
            old_path = inner.config.pads[pad].path.clone();
            let cfg = &mut inner.config.pads[pad];
            if cfg.name.is_empty() || cfg.name == format!("Pad {}", pad + 1) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let bare = stem.trim();
                        let stripped: String = {
                            let mut it = bare.chars();
                            let pre: String = it.by_ref().take(16).collect();
                            if pre.chars().count() == 16 && pre.chars().all(|c| c.is_ascii_hexdigit()) && it.clone().next() == Some('_') {
                                it.next();
                                it.collect()
                            } else {
                                bare.to_string()
                            }
                        };
                        cfg.name = truncate_chars(&stripped, 48);
                }
            }
            cfg.path = Some(managed.clone());
            inner.status[pad] = PadStatus::Loading;
        }
        self.request_save(true);
        if let Some(old) = &old_path {
            if old != &managed {
                self.delete_managed_if_unused(old);
            }
        }
        match self.enqueue_decode_flag(pad, generation, &managed, true) {
            Ok(()) => Ok(()),
            Err(msg) => {
                self.set_pad_error(pad, msg.clone());
                Err(msg)
            }
        }
    }

    pub fn pick_and_import(&self, pad: usize) -> Result<bool, String> {
        match pick_audio_file() {
            Some(path) => {
                self.import_file(pad, path)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn apply_builtin(&self, pad: usize, stop_current: bool) {
        let (name, samples) = builtin_sound(pad);
        self.import_gen[pad].fetch_add(1, Ordering::Relaxed);
        let old_path: Option<PathBuf>;
        let generation = self.rt.pad_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        let seconds = samples.len() as f32 / SAMPLE_RATE as f32;
        {
            let mut inner = self.inner.lock().unwrap();
            old_path = inner.config.pads[pad].path.clone();
            let cfg = &mut inner.config.pads[pad];
            cfg.name = name.to_string();
            cfg.path = Some(PathBuf::from(format!("builtin:{pad}")));
            cfg.gain_db = 0.0;
            cfg.icon.clear();
            cfg.mode = PlayMode::Restart;
            cfg.choke_group = if seconds >= 2.0 { 1 } else { 0 };
            cfg.color = PALETTE[pad % PALETTE.len()];
            inner.clips[pad] = Some(samples.clone());
            inner.clip_seconds[pad] = Some(seconds);
            inner.clip_source[pad] = Some((SAMPLE_RATE, 1));
            inner.status[pad] = PadStatus::Ready;
        }
        self.rt.tel_active[pad].store(0, Ordering::Relaxed);
        self.rt.tel_progress[pad].store(0.0f32.to_bits(), Ordering::Relaxed);
        if stop_current {
            self.enqueue_rt(RtCommand::StopPad { pad, pad_gen: generation });
        }
        self.enqueue_rt(RtCommand::LoadClip { pad, clip: samples });
        self.request_save(true);
        if let Some(old) = &old_path {
            self.delete_managed_if_unused(old);
        }
    }

    pub fn reset_builtins(&self) {
        for pad in 0..8 {
            self.apply_builtin(pad, true);
        }
    }

    pub fn clear_pad(&self, pad: usize) -> Result<(), String> {
        check_pad(pad)?;
        self.import_gen[pad].fetch_add(1, Ordering::Relaxed);
        let old_path: Option<PathBuf>;
        let generation = self.rt.pad_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        self.unregister_code(pad as u8);
        {
            let mut inner = self.inner.lock().unwrap();
            old_path = inner.config.pads[pad].path.clone();
            inner.config.pads[pad] = default_pad(pad);
            inner.clips[pad] = None;
            inner.clip_seconds[pad] = None;
            inner.clip_source[pad] = None;
            inner.status[pad] = PadStatus::Empty;
        }
        self.rt.tel_active[pad].store(0, Ordering::Relaxed);
        self.rt.tel_progress[pad].store(0.0f32.to_bits(), Ordering::Relaxed);
        self.enqueue_rt(RtCommand::StopPad { pad, pad_gen: generation });
        self.enqueue_rt(RtCommand::UnloadClip { pad });
        self.request_save(true);
        if let Some(old) = &old_path {
            self.delete_managed_if_unused(old);
        }
        Ok(())
    }

    fn enqueue_rt(&self, cmd: RtCommand) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.pending_rt.len() >= PENDING_RT_CAP {
                if let Some(pos) = inner.pending_rt.iter().position(|c| matches!(c, RtCommand::Play { .. } | RtCommand::StopPad { .. })) {
                    inner.pending_rt.remove(pos);
                } else {
                    inner.last_error = String::from("Очередь команд звука переполнена");
                    return;
                }
            }
            inner.pending_rt.push_back(cmd);
        }
        self.flush_rt();
    }

    fn flush_rt(&self) {
        let mut prod_guard = self.cmd_prod.lock().unwrap();
        let Some(prod) = prod_guard.as_mut() else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        while let Some(cmd) = inner.pending_rt.front() {
            match prod.try_push(cmd.clone()) {
                Ok(()) => {
                    inner.pending_rt.pop_front();
                }
                Err(_) => break,
            }
        }
    }

    pub fn preview(&self, clip: Arc<Vec<f32>>) {
        self.enqueue_rt(RtCommand::PreviewClip { clip });
    }

    pub fn play(&self, pad: usize) -> Result<(), String> {
        check_pad(pad)?;
        let (mode, choke_group, ready) = {
            let inner = self.inner.lock().unwrap();
            (inner.config.pads[pad].mode, inner.config.pads[pad].choke_group, inner.clips[pad].is_some())
        };
        if !ready {
            let msg = format!("Пэд {} не загружен", pad + 1);
            self.set_last_error(msg.clone());
            return Err(msg);
        }
        let pad_gen = self.rt.pad_gen[pad].load(Ordering::Relaxed);
        let stop_gen = self.rt.stop_gen.load(Ordering::Relaxed);
        self.enqueue_rt(RtCommand::Play { pad, mode, choke_group, pad_gen, stop_gen });
        Ok(())
    }

    pub fn stop_pad(&self, pad: usize) {
        if pad >= PAD_COUNT {
            return;
        }
        let generation = self.rt.pad_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        self.enqueue_rt(RtCommand::StopPad { pad, pad_gen: generation });
    }

    pub fn stop_all(&self) {
        for g in self.rt.pad_gen.iter() {
            g.fetch_add(1, Ordering::Relaxed);
        }
        let generation = self.rt.stop_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.enqueue_rt(RtCommand::StopAll { stop_gen: generation });
    }

    pub fn attach(&self) -> (HeapCons<RtCommand>, HeapProd<Arc<Vec<f32>>>) {
        let cmd_rb = HeapRb::<RtCommand>::new(RT_CMD_CAP);
        let (cmd_prod, cmd_cons) = cmd_rb.split();
        let retire_rb = HeapRb::<Arc<Vec<f32>>>::new(RETIRE_CAP);
        let (retire_prod, retire_cons) = retire_rb.split();
        *self.cmd_prod.lock().unwrap() = Some(cmd_prod);
        *self.retire_cons.lock().unwrap() = Some(retire_cons);
        self.rt.stop_gen.fetch_add(1, Ordering::Relaxed);
        for g in self.rt.pad_gen.iter() {
            g.fetch_add(1, Ordering::Relaxed);
        }
        for i in 0..PAD_COUNT {
            self.rt.tel_active[i].store(0, Ordering::Relaxed);
            self.rt.tel_progress[i].store(0.0f32.to_bits(), Ordering::Relaxed);
        }
        self.rt.tel_voices.store(0, Ordering::Relaxed);
        let clips: Vec<(usize, Arc<Vec<f32>>)> = {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_rt.clear();
            inner.clips.iter().enumerate().filter_map(|(i, c)| c.clone().map(|clip| (i, clip))).collect()
        };
        for (pad, clip) in clips {
            self.enqueue_rt(RtCommand::LoadClip { pad, clip });
        }
        self.flush_rt();
        (cmd_cons, retire_prod)
    }

    pub fn detach(&self) {
        *self.cmd_prod.lock().unwrap() = None;
        let _ = self.drain_retired();
        if let Some(mut cons) = self.retire_cons.lock().unwrap().take() {
            while cons.try_pop().is_some() {}
        }
        self.inner.lock().unwrap().pending_rt.clear();
        for i in 0..PAD_COUNT {
            self.rt.tel_active[i].store(0, Ordering::Relaxed);
            self.rt.tel_progress[i].store(0.0f32.to_bits(), Ordering::Relaxed);
        }
        self.rt.tel_voices.store(0, Ordering::Relaxed);
    }

    pub fn drain_retired(&self) -> usize {
        let mut cons_guard = self.retire_cons.lock().unwrap();
        let Some(cons) = cons_guard.as_mut() else {
            return 0;
        };
        let mut count = 0usize;
        while let Some(arc) = cons.try_pop() {
            drop(arc);
            count += 1;
        }
        count
    }

    pub fn poll(&self) {
        self.maybe_debounced_save();
        if let Some(rx) = self.hotkey_rx.lock().unwrap().as_ref() {
            let mut events: Vec<u8> = Vec::new();
            while let Ok(code) = rx.try_recv() {
                events.push(code);
            }
            for code in events {
                match HotkeyTarget::from_code(code) {
                    Some(HotkeyTarget::Pad(pad)) => {
                        let _ = self.play(pad);
                    }
                    Some(HotkeyTarget::StopAll) => self.stop_all(),
                    None => {
                        let preset_name = self.preset_hotkey_names.lock().unwrap().get(&code).cloned();
                        if let Some(preset_name) = preset_name {
                            self.preset_events.lock().unwrap().push(preset_name);
                        }
                    }
                }
            }
        }
        let results: Vec<DecodeResult> = match self.result_rx.lock().unwrap().as_ref() {
            Some(rx) => {
                let mut v = Vec::new();
                while let Ok(r) = rx.try_recv() {
                    v.push(r);
                }
                v
            }
            None => Vec::new(),
        };
        for res in results {
            if res.generation != self.import_gen[res.pad].load(Ordering::Relaxed) {
                continue;
            }
            match res.result {
                Ok(clip) => {
                    let seconds = clip.seconds;
                    let source = (clip.source_rate, clip.source_channels);
                    let warning = clip.warning.clone();
                    let samples = clip.samples.clone();
                    {
                        let mut inner = self.inner.lock().unwrap();
                        inner.clips[res.pad] = Some(samples.clone());
                        inner.clip_seconds[res.pad] = Some(seconds);
                        inner.clip_source[res.pad] = Some(source);
                        inner.status[res.pad] = PadStatus::Ready;
                        if res.assign_choke {
                            inner.config.pads[res.pad].choke_group = if seconds >= 2.0 { 1 } else { 0 };
                        }
                    }
                    if res.assign_choke {
                        self.request_save(true);
                    }
                    self.enqueue_rt(RtCommand::LoadClip { pad: res.pad, clip: samples });
                    if let Some(w) = warning {
                        self.set_last_error(w);
                    }
                }
                Err(msg) => {
                    self.set_pad_error(res.pad, msg);
                }
            }
        }
        self.flush_rt();
        self.drain_retired();
    }
}

impl Drop for PadControl {
    fn drop(&mut self) {
        self.decode_shutdown.store(true, Ordering::Relaxed);
        if let Ok(slot) = self.decode_tx.get_mut() {
            drop(slot.take());
        }
        if let Ok(slot) = self.result_rx.get_mut() {
            drop(slot.take());
        }
        if let Ok(slot) = self.worker_handle.get_mut() {
            if let Some(handle) = slot.take() {
                let _ = handle.join();
            }
        }
    }
}

#[derive(Clone)]
enum PendingClip {
    Clip(Arc<Vec<f32>>),
    Unload,
}

struct Voice {
    clip: Option<Arc<Vec<f32>>>,
    pos: usize,
    pad: usize,
    tick: u64,
    pad_gen: u64,
    stop_gen: u64,
    choke_group: u8,
    fade_out: u32,
    finished: bool,
}

impl Voice {
    fn empty() -> Self {
        Self { clip: None, pos: 0, pad: 0, tick: 0, pad_gen: 0, stop_gen: 0, choke_group: 0, fade_out: 0, finished: false }
    }
}

pub struct PadRenderer {
    rt: Arc<PadRtState>,
    cmd_cons: HeapCons<RtCommand>,
    retire_prod: HeapProd<Arc<Vec<f32>>>,
    voices: [Voice; MAX_VOICES],
    bank: [Option<Arc<Vec<f32>>>; PAD_COUNT],
    pending: [Option<PendingClip>; PAD_COUNT],
    retained: [Option<Arc<Vec<f32>>>; PAD_COUNT],
    suspended: Option<RtCommand>,
    tick: u64,
}

impl PadRenderer {
    pub fn new(rt: Arc<PadRtState>, cmd_cons: HeapCons<RtCommand>, retire_prod: HeapProd<Arc<Vec<f32>>>) -> Self {
        Self {
            rt,
            cmd_cons,
            retire_prod,
            voices: std::array::from_fn(|_| Voice::empty()),
            bank: std::array::from_fn(|_| None),
            pending: std::array::from_fn(|_| None),
            retained: std::array::from_fn(|_| None),
            suspended: None,
            tick: 0,
        }
    }

    fn stash(&mut self, arc: Arc<Vec<f32>>) -> Option<Arc<Vec<f32>>> {
        match self.retire_prod.try_push(arc) {
            Ok(()) => None,
            Err(back) => {
                for slot in self.retained.iter_mut() {
                    if slot.is_none() {
                        *slot = Some(back);
                        return None;
                    }
                }
                Some(back)
            }
        }
    }

    fn flush_retained(&mut self) {
        let mut moved = 0usize;
        for slot in self.retained.iter_mut() {
            if moved >= 4 {
                break;
            }
            if let Some(arc) = slot.take() {
                match self.retire_prod.try_push(arc) {
                    Ok(()) => moved += 1,
                    Err(back) => {
                        *slot = Some(back);
                        break;
                    }
                }
            }
        }
    }

    fn release_voice(&mut self, index: usize) -> bool {
        if let Some(arc) = self.voices[index].clip.take() {
            match self.stash(arc) {
                None => true,
                Some(back) => {
                    self.voices[index].clip = Some(back);
                    self.voices[index].finished = true;
                    false
                }
            }
        } else {
            true
        }
    }

    fn kill_pad_voices(&mut self, pad: usize) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && self.voices[i].pad == pad {
                let _ = self.release_voice(i);
            }
        }
    }

    fn kill_all_voices(&mut self) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() {
                let _ = self.release_voice(i);
            }
        }
    }

    fn try_store_pending(&mut self, pad: usize, clip: Arc<Vec<f32>>) -> Result<(), Arc<Vec<f32>>> {
        if let Some(old) = self.pending[pad].take() {
            match old {
                PendingClip::Clip(old_arc) => {
                    if let Some(back) = self.stash(old_arc) {
                        self.pending[pad] = Some(PendingClip::Clip(back));
                        return Err(clip);
                    }
                }
                PendingClip::Unload => {}
            }
        }
        self.pending[pad] = Some(PendingClip::Clip(clip));
        Ok(())
    }

    fn try_handle_load(&mut self, pad: usize, clip: Arc<Vec<f32>>) -> Result<(), RtCommand> {
        if pad >= PAD_COUNT {
            return match self.stash(clip) {
                None => Ok(()),
                Some(back) => Err(RtCommand::LoadClip { pad, clip: back }),
            };
        }
        match self.try_store_pending(pad, clip) {
            Ok(()) => {
                self.retry_pending_pad(pad);
                Ok(())
            }
            Err(back) => Err(RtCommand::LoadClip { pad, clip: back }),
        }
    }

    fn try_handle_unload(&mut self, pad: usize) -> Result<(), RtCommand> {
        if pad >= PAD_COUNT {
            return Ok(());
        }
        let mut blocked = false;
        if let Some(old) = self.pending[pad].take() {
            match old {
                PendingClip::Clip(arc) => match self.stash(arc) {
                    None => {}
                    Some(back) => {
                        self.pending[pad] = Some(PendingClip::Clip(back));
                        blocked = true;
                    }
                },
                PendingClip::Unload => {}
            }
        }
        if blocked {
            return Err(RtCommand::UnloadClip { pad });
        }
        self.pending[pad] = Some(PendingClip::Unload);
        self.retry_pending_pad(pad);
        Ok(())
    }

    fn try_execute(&mut self, cmd: RtCommand) -> Result<(), RtCommand> {
        match cmd {
            RtCommand::LoadClip { pad, clip } => self.try_handle_load(pad, clip),
            RtCommand::UnloadClip { pad } => self.try_handle_unload(pad),
            RtCommand::Play { pad, mode, choke_group, pad_gen, stop_gen } => {
                if stop_gen != self.rt.stop_generation() {
                    return Ok(());
                }
                if pad >= PAD_COUNT {
                    return Ok(());
                }
                if pad_gen != self.rt.pad_generation(pad) {
                    return Ok(());
                }
                if self.pending[pad].is_some() {
                    return Err(RtCommand::Play { pad, mode, choke_group, pad_gen, stop_gen });
                }
                self.spawn_voice(pad, mode, choke_group, pad_gen, stop_gen);
                Ok(())
            }
            RtCommand::StopPad { pad, pad_gen } => {
                if pad < PAD_COUNT && pad_gen == self.rt.pad_generation(pad) {
                    self.kill_pad_voices(pad);
                }
                Ok(())
            }
            RtCommand::PreviewClip { clip } => {
                if clip.is_empty() {
                    return Ok(());
                }
                let pad = PAD_COUNT - 1;
                self.kill_pad_voices(pad);
                let mut selected: Option<usize> = None;
                for (i, voice) in self.voices.iter().enumerate() {
                    if voice.clip.is_none() {
                        selected = Some(i);
                        break;
                    }
                }
                let Some(index) = selected else {
                    return Ok(());
                };
                self.tick += 1;
                self.voices[index] = Voice {
                    clip: Some(clip),
                    pos: 0,
                    pad,
                    tick: self.tick,
                    pad_gen: self.rt.pad_generation(pad),
                    stop_gen: self.rt.stop_generation(),
                    choke_group: 0,
                    fade_out: 0,
                    finished: false,
                };
                Ok(())
            }
            RtCommand::StopAll { stop_gen } => {
                if stop_gen == self.rt.stop_generation() {
                    self.kill_all_voices();
                }
                Ok(())
            }
        }
    }

    fn retry_all_pending(&mut self) {
        for pad in 0..PAD_COUNT {
            self.retry_pending_pad(pad);
        }
    }

    fn retry_pending_pad(&mut self, pad: usize) {
        let Some(pending) = self.pending[pad].take() else {
            return;
        };
        match pending {
            PendingClip::Clip(new_clip) => {
                if let Some(old) = self.bank[pad].take() {
                    match self.stash(old) {
                        None => {
                            self.bank[pad] = Some(new_clip);
                        }
                        Some(back) => {
                            self.bank[pad] = Some(back);
                            self.pending[pad] = Some(PendingClip::Clip(new_clip));
                        }
                    }
                } else {
                    self.bank[pad] = Some(new_clip);
                }
            }
            PendingClip::Unload => {
                if let Some(old) = self.bank[pad].take() {
                    match self.stash(old) {
                        None => {}
                        Some(back) => {
                            self.bank[pad] = Some(back);
                            self.pending[pad] = Some(PendingClip::Unload);
                        }
                    }
                }
            }
        }
    }

    fn spawn_voice(&mut self, pad: usize, mode: PlayMode, choke_group: u8, pad_gen: u64, stop_gen: u64) {
        if pad >= PAD_COUNT {
            return;
        }
        let Some(clip) = self.bank[pad].clone() else {
            return;
        };
        if clip.is_empty() {
            return;
        }
        if mode == PlayMode::Restart {
            self.kill_pad_voices(pad);
        }
        if choke_group > 0 {
            for voice in self.voices.iter_mut() {
                if voice.clip.is_some() && voice.pad != pad && voice.choke_group == choke_group && !voice.finished {
                    voice.fade_out = 480;
                }
            }
        }
        let mut selected: Option<usize> = None;
        for (i, voice) in self.voices.iter().enumerate() {
            if voice.clip.is_none() {
                selected = Some(i);
                break;
            }
        }
        if selected.is_none() {
            let mut best_key: Option<(bool, u64)> = None;
            for (i, voice) in self.voices.iter().enumerate() {
                if voice.clip.is_some() {
                    let key = (voice.finished, voice.tick);
                    let better = match best_key {
                        None => true,
                        Some(b) => (key.0 && !b.0) || (key.0 == b.0 && key.1 < b.1),
                    };
                    if better {
                        best_key = Some(key);
                        selected = Some(i);
                    }
                }
            }
        }
        let Some(index) = selected else {
            return;
        };
        if self.voices[index].clip.is_some() && !self.release_voice(index) {
            return;
        }
        self.tick += 1;
        self.voices[index] = Voice {
            clip: Some(clip),
            pos: 0,
            pad,
            tick: self.tick,
            pad_gen,
            stop_gen,
            choke_group,
            fade_out: 0,
            finished: false,
        };
    }

    fn drain_commands(&mut self) {
        let mut budget = 64usize;
        loop {
            if let Some(cmd) = self.suspended.take() {
                match self.try_execute(cmd) {
                    Ok(()) => continue,
                    Err(cmd) => {
                        self.suspended = Some(cmd);
                        break;
                    }
                }
            }
            if budget == 0 {
                break;
            }
            let Some(cmd) = self.cmd_cons.try_pop() else {
                break;
            };
            budget -= 1;
            if let Err(cmd) = self.try_execute(cmd) {
                self.suspended = Some(cmd);
                break;
            }
        }
    }

    fn sweep_finished(&mut self) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && self.voices[i].finished {
                let _ = self.release_voice(i);
            }
        }
    }

    fn sweep_stale_generations(&mut self) {
        let stop_now = self.rt.stop_generation();
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && !self.voices[i].finished {
                let stale = self.voices[i].stop_gen != stop_now || self.voices[i].pad_gen != self.rt.pad_generation(self.voices[i].pad);
                if stale {
                    let _ = self.release_voice(i);
                }
            }
        }
    }

    fn update_telemetry(&self) {
        let mut total = 0u32;
        for pad in 0..PAD_COUNT {
            let mut count = 0u32;
            let mut best_tick = 0u64;
            let mut progress = 0.0f32;
            for voice in self.voices.iter() {
                if voice.clip.is_some() && !voice.finished && voice.pad == pad {
                    count += 1;
                    if voice.tick >= best_tick {
                        best_tick = voice.tick;
                        if let Some(clip) = &voice.clip {
                            if !clip.is_empty() {
                                progress = (voice.pos as f32 / clip.len() as f32).clamp(0.0, 1.0);
                            }
                        }
                    }
                }
            }
            self.rt.tel_active[pad].store(count, Ordering::Relaxed);
            self.rt.tel_progress[pad].store(progress.to_bits(), Ordering::Relaxed);
            total += count;
        }
        self.rt.tel_voices.store(total, Ordering::Relaxed);
    }

    pub fn render_block(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        self.flush_retained();
        self.retry_all_pending();
        self.drain_commands();
        self.sweep_stale_generations();
        self.retry_all_pending();
        self.sweep_finished();
        let master = self.rt.master_gain_linear();
        let mut gains = [0.0f32; PAD_COUNT];
        for i in 0..PAD_COUNT {
            gains[i] = self.rt.pad_gain_linear(i) * master;
        }
        for voice in self.voices.iter_mut() {
            let Some(clip) = voice.clip.as_ref() else {
                continue;
            };
            if voice.finished || clip.is_empty() {
                continue;
            }
            let gain = gains[voice.pad];
            let start = voice.pos.min(clip.len());
            let n = out.len().min(clip.len() - start);
            let fading = voice.fade_out > 0;
            if n > 0 && gain != 0.0 {
                for i in 0..n {
                    let mut factor = 1.0f32;
                    if voice.fade_out > 0 {
                        factor = voice.fade_out as f32 / 480.0;
                        voice.fade_out -= 1;
                    }
                    out[i] += clip[start + i] * gain * factor;
                }
            } else if fading {
                voice.fade_out = voice.fade_out.saturating_sub(n as u32);
            }
            voice.pos = start + n;
            if voice.pos >= clip.len() || (fading && voice.fade_out == 0) {
                voice.finished = true;
            }
        }
        self.sweep_finished();
        self.update_telemetry();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering as AtomicOrdering;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("micgovorik-soundpad-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_control(name: &str) -> (Arc<PadControl>, PadRenderer, PathBuf) {
        let path = temp_dir().join(format!("{name}.json"));
        let control = PadControl::with_config(None, SoundpadConfig::default(), false);
        let (cmd_cons, retire_prod) = control.attach();
        let renderer = PadRenderer::new(control.rt_state(), cmd_cons, retire_prod);
        (control, renderer, path)
    }

    fn push_load(control: &PadControl, pad: usize, samples: Vec<f32>) {
        let clip = Arc::new(samples);
        {
            let mut inner = control.inner.lock().unwrap();
            inner.clips[pad] = Some(clip.clone());
        }
        control.enqueue_rt(RtCommand::LoadClip { pad, clip });
    }

    fn saturate_retire(renderer: &mut PadRenderer) {
        for _ in 0..1000 {
            let arc = Arc::new(vec![9.0f32]);
            if renderer.stash(arc).is_some() {
                break;
            }
        }
    }

    fn drain_and_render(control: &PadControl, renderer: &mut PadRenderer, out: &mut [f32], rounds: usize) {
        for _ in 0..rounds {
            control.drain_retired();
            renderer.render_block(out);
        }
    }

    fn write_wav_44k(path: &Path, seconds: f32) {
        let rate = 44100u32;
        let frames = (rate as f32 * seconds) as usize;
        let data_len = (frames * 2) as u32;
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let v = ((i as f32 / rate as f32) * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            let s = (v * 32767.0) as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn config_roundtrip_and_sanitize() {
        let mut cfg = SoundpadConfig::default();
        cfg.pads.truncate(2);
        cfg.pads[0].name = String::from("Boot");
        cfg.pads[0].gain_db = 999.0;
        cfg.pads[0].hotkey = Some(String::from("ctrl+shift+f9"));
        cfg.pads[1].hotkey = Some(String::from("ctrl+shift+f9"));
        cfg.master_gain_db = -6.0;
        cfg.pad_monitor = true;
        let clean = cfg.sanitized();
        assert_eq!(clean.pads.len(), PAD_COUNT);
        assert_eq!(clean.pads[0].gain_db, 18.0);
        assert!(clean.pads[0].hotkey.is_some());
        assert!(clean.pads[1].hotkey.is_none());
        let text = serde_json::to_string(&clean).unwrap();
        let loaded: SoundpadConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(loaded.pads[0].name, "Boot");
        assert_eq!(loaded.master_gain_db, -6.0);
        assert!(loaded.pad_monitor);
        assert_eq!(loaded.pads[0].hotkey, clean.pads[0].hotkey);
    }

    #[test]
    fn overlay_polyphony_and_restart() {
        let (control, mut renderer, _path) = test_control("overlay");
        let samples: Vec<f32> = (0..960).map(|i| i as f32 * 0.001).collect();
        push_load(&control, 0, samples.clone());
        let _ = control.set_pad_mode(0, PlayMode::Overlay);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        let _ = control.play(0);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[10] - 2.0 * samples[10]).abs() < 1.0e-6);
        assert_eq!(control.pad_snapshot(0).active_voices, 2);
        let _ = control.set_pad_mode(0, PlayMode::Restart);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[10] - samples[10]).abs() < 1.0e-6);
        assert_eq!(control.total_active_voices(), 1);
    }

    #[test]
    fn choke_group_fades_other_pad_over_one_block() {
        let (control, mut renderer, _path) = test_control("choke");
        push_load(&control, 0, vec![0.5f32; 4800]);
        push_load(&control, 1, vec![0.25f32; 4800]);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        control.set_pad_choke_group(0, 1).unwrap();
        control.set_pad_choke_group(1, 1).unwrap();
        control.set_pad_choke_group(2, 9).unwrap();
        assert_eq!(control.pad_snapshot(2).choke_group, 0);
        assert_eq!(control.pad_snapshot(0).choke_group, 1);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.5).abs() < 1.0e-6);
        let _ = control.play(1);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.75).abs() < 1.0e-6);
        assert!((out[240] - 0.5).abs() < 1.0e-6);
        assert!((out[479] - 0.2510417).abs() < 1.0e-5);
        renderer.render_block(&mut out);
        assert_eq!(control.pad_snapshot(0).active_voices, 0);
        assert!((out[0] - 0.25).abs() < 1.0e-6);
    }

    #[test]
    fn stop_pad_and_stop_all_clear_voices() {
        let (control, mut renderer, _path) = test_control("stopall");
        push_load(&control, 1, vec![0.5f32; 4800]);
        push_load(&control, 2, vec![0.25f32; 4800]);
        let _ = control.play(1);
        let _ = control.play(2);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 2);
        control.stop_pad(1);
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 1);
        assert!(out.iter().all(|v| (*v - 0.25).abs() < 1.0e-6));
        control.stop_all();
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 0);
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn gains_apply_during_playback_and_telemetry() {
        let (control, mut renderer, _path) = test_control("gains");
        push_load(&control, 3, vec![0.8f32; 4800]);
        let _ = control.play(3);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        assert!((out[0] - 0.8).abs() < 1.0e-6);
        let _ = control.set_pad_gain_db(3, -20.0);
        renderer.render_block(&mut out);
        let expected = 0.8 * db_to_linear(-20.0);
        assert!((out[0] - expected).abs() < 1.0e-5);
        let snap = control.pad_snapshot(3);
        assert!(snap.playing);
        assert!(snap.progress > 0.0 && snap.progress < 1.0);
        control.set_master_gain_db(-100.0);
        renderer.render_block(&mut out);
        let expected2 = 0.8 * db_to_linear(-20.0) * db_to_linear(-30.0);
        assert!((out[0] - expected2).abs() < 1.0e-6);
    }

    #[test]
    fn off_rt_reclamation_after_finish() {
        let (control, mut renderer, _path) = test_control("retire");
        push_load(&control, 4, vec![0.4f32; 480]);
        let _ = control.play(4);
        let mut out = [0.0f32; 480];
        for _ in 0..6 {
            renderer.render_block(&mut out);
        }
        assert_eq!(control.total_active_voices(), 0);
        let mut retired = 0usize;
        for _ in 0..4 {
            retired += control.drain_retired();
            renderer.render_block(&mut out);
        }
        retired += control.drain_retired();
        assert!(retired > 0);
        let _ = AtomicOrdering::Relaxed;
    }

    #[test]
    fn wav_import_44100_resamples_to_48k() {
        let path = temp_dir().join("tone441.wav");
        write_wav_44k(&path, 0.1);
        let clip = decode_file(&path).unwrap();
        assert_eq!(clip.source_rate, 44100);
        assert_eq!(clip.source_channels, 1);
        assert!(clip.samples.len() >= 4790 && clip.samples.len() <= 4810);
        assert!(clip.samples.iter().all(|s| s.is_finite()));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn saturation_preserves_latest_load_unload_and_invalid_load() {
        let (control, mut renderer, _path) = test_control("saturation");
        let mut out = [0.0f32; 480];
        push_load(&control, 0, vec![0.11f32; 4800]);
        renderer.render_block(&mut out);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.11).abs() < 1.0e-6);
        control.stop_all();
        renderer.render_block(&mut out);
        saturate_retire(&mut renderer);
        push_load(&control, 0, vec![0.22f32; 4800]);
        renderer.render_block(&mut out);
        push_load(&control, 0, vec![0.33f32; 4800]);
        renderer.render_block(&mut out);
        push_load(&control, 0, vec![0.44f32; 4800]);
        control.enqueue_rt(RtCommand::LoadClip { pad: PAD_COUNT, clip: Arc::new(vec![0.77f32; 480]) });
        let _ = control.play(0);
        renderer.render_block(&mut out);
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 0);
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(matches!(&renderer.suspended, Some(RtCommand::LoadClip { pad: 0, .. })));
        drain_and_render(&control, &mut renderer, &mut out, 80);
        control.stop_all();
        renderer.render_block(&mut out);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.44).abs() < 1.0e-6);
        assert!(renderer.suspended.is_none());
        control.stop_all();
        renderer.render_block(&mut out);
        saturate_retire(&mut renderer);
        push_load(&control, 0, vec![0.55f32; 4800]);
        renderer.render_block(&mut out);
        control.enqueue_rt(RtCommand::UnloadClip { pad: 0 });
        renderer.render_block(&mut out);
        renderer.render_block(&mut out);
        assert!(matches!(&renderer.suspended, Some(RtCommand::UnloadClip { pad: 0 })));
        drain_and_render(&control, &mut renderer, &mut out, 80);
        assert!(renderer.bank[0].is_none());
        assert!(renderer.pending[0].is_none());
        assert!(renderer.suspended.is_none());
        push_load(&control, 0, vec![0.66f32; 4800]);
        renderer.render_block(&mut out);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.66).abs() < 1.0e-6);
    }

    #[test]
    fn decode_worker_exits_on_shutdown_when_result_receiver_dropped() {
        let (job_tx, job_rx) = mpsc::sync_channel::<DecodeJob>(4);
        let (res_tx, res_rx) = mpsc::sync_channel::<DecodeResult>(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = shutdown.clone();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            run_decode_worker(job_rx, res_tx, worker_shutdown, None);
            let _ = done_tx.send(());
        });
        let missing = temp_dir().join("missing-worker.wav");
        for _ in 0..4 {
            job_tx.send(DecodeJob { pad: 0, generation: 0, path: missing.clone(), assign_choke: false }).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        shutdown.store(true, Ordering::Relaxed);
        drop(job_tx);
        drop(res_rx);
        done_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("decode worker deadlocked");
    }

    #[test]
    fn drop_with_full_decode_results_does_not_deadlock() {
        let control = PadControl::with_config(None, SoundpadConfig::default(), false);
        control.ensure_worker();
        let missing = temp_dir().join("missing-clip.wav");
        let mut accepted = 0usize;
        let mut attempts = 0usize;
        while accepted < 40 && attempts < 20000 {
            attempts += 1;
            if control.enqueue_decode(0, 0, &missing).is_ok() {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 40);
        drop(control);
    }

    #[test]
    fn resample_impulse_near_end_keeps_tail() {
        let mut input = vec![0.0f32; 4410];
        let last = input.len() - 1;
        input[last] = 1.0;
        let out = resample_to_48k(&input, 44100).unwrap();
        assert_eq!(out.len(), 4800);
        let mut peak_index = 0usize;
        let mut peak = 0.0f32;
        for (i, v) in out.iter().enumerate() {
            if v.abs() > peak {
                peak = v.abs();
                peak_index = i;
            }
        }
        assert!(peak > 0.2, "peak {peak} at {peak_index}");
        assert!(peak_index >= 4700, "peak {peak} at {peak_index}");
    }

    #[test]
    fn corrupt_file_is_visible_error() {
        let path = temp_dir().join("corrupt.mp3");
        std::fs::write(&path, b"this is not audio at all").unwrap();
        let err = decode_file(&path).unwrap_err();
        assert!(!err.is_empty());
        let _ = std::fs::remove_file(&path);
    }
}