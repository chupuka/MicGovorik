use crate::dsp::{BrickwallLimiter, Processor};
use crate::soundpad::{PadControl, PadRenderer, PadRtState, RtCommand};
use crate::state::{db_to_linear, Meters, SharedParams, SAMPLE_RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::audioadapter::{Adapter, AdapterMut};
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const BLOCK: usize = 480;
const IN_CAPACITY: usize = 4800;
const OUT_CAPACITY: usize = 4800;
const MON_CAPACITY: usize = 4800;
const UI_CAPACITY: usize = 8192;
const TARGET_FILL: f64 = 0.5;
const MAIN_GATE: usize = 1680;
const MON_GATE: usize = 1680;
const STAGE_CAPACITY: usize = 8192;
const CALLBACK_CHUNK: usize = 4096;
const DEVICE_CEILING_DB: f32 = -0.5;
const PROBE_CAPACITY: usize = 524_288;

fn ceiling_sample(v: f32, ceiling: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-ceiling, ceiling)
    }
}

pub fn is_vbcable_input_device(name: &str) -> bool {
    let n = name.trim();
    n == "CABLE Input" || n.starts_with("CABLE Input (")
}

pub fn pick_vbcable_input(outputs: &[String]) -> Option<String> {
    outputs.iter().find(|n| is_vbcable_input_device(n.as_str())).cloned()
}

pub fn enumerate_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let mut inputs: Vec<String> = Vec::new();
    let mut outputs: Vec<String> = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for d in devices {
            let name = d.to_string();
            if !name.is_empty() && !inputs.contains(&name) {
                inputs.push(name);
            }
        }
    }
    if let Ok(devices) = host.output_devices() {
        for d in devices {
            let name = d.to_string();
            if !name.is_empty() && !outputs.contains(&name) {
                outputs.push(name);
            }
        }
    }
    (inputs, outputs)
}

fn find_named(mut devices: impl Iterator<Item = cpal::Device>, want: &str) -> Option<cpal::Device> {
    devices.find(|d| d.to_string() == want)
}

fn find_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(want) = name {
        if let Ok(devices) = host.input_devices() {
            if let Some(d) = find_named(devices, want) {
                return Some(d);
            }
        }
    }
    host.default_input_device()
}

fn find_main_output_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    let want = name?;
    host.output_devices().ok().and_then(|devices| find_named(devices, want))
}

fn find_monitor_output_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    match name {
        Some(want) => host.output_devices().ok().and_then(|devices| find_named(devices, want)),
        None => None,
    }
}

fn device_key(dev: &cpal::Device) -> Option<String> {
    dev.id().ok().map(|i| format!("{i:?}"))
}

fn same_endpoint(a: &cpal::Device, b: &cpal::Device) -> bool {
    match (device_key(a), device_key(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.to_string() == b.to_string(),
    }
}

fn format_rank(fmt: SampleFormat) -> u32 {
    match fmt {
        SampleFormat::F32 => 0,
        SampleFormat::I16 => 1,
        _ => 2,
    }
}

fn add_candidate(list: &mut Vec<(StreamConfig, SampleFormat)>, cfg: StreamConfig, fmt: SampleFormat) {
    if format_rank(fmt) >= 2 {
        return;
    }
    let same_buffer = |a: &cpal::BufferSize, b: &cpal::BufferSize| match (a, b) {
        (cpal::BufferSize::Default, cpal::BufferSize::Default) => true,
        (cpal::BufferSize::Fixed(x), cpal::BufferSize::Fixed(y)) => x == y,
        _ => false,
    };
    if list.iter().any(|(c, f)| c.channels == cfg.channels && c.sample_rate == cfg.sample_rate && *f == fmt && same_buffer(&c.buffer_size, &cfg.buffer_size)) {
        return;
    }
    list.push((cfg, fmt));
}

fn add_candidate_both(list: &mut Vec<(StreamConfig, SampleFormat)>, cfg: StreamConfig, fmt: SampleFormat) {
    let mut fixed = cfg.clone();
    fixed.buffer_size = cpal::BufferSize::Fixed(480);
    add_candidate(list, fixed, fmt);
    let mut fallback = cfg;
    fallback.buffer_size = cpal::BufferSize::Default;
    add_candidate(list, fallback, fmt);
}

fn config_candidates(ranges: Vec<cpal::SupportedStreamConfigRange>, default_cfg: Option<cpal::SupportedStreamConfig>) -> Vec<(StreamConfig, SampleFormat)> {
    let mut out: Vec<(StreamConfig, SampleFormat)> = Vec::new();
    if let Some(d) = default_cfg {
        add_candidate_both(&mut out, d.config(), d.sample_format());
    }
    let mut decorated: Vec<(u32, u32, u32, cpal::SupportedStreamConfigRange)> = Vec::new();
    for range in ranges {
        let fr = format_rank(range.sample_format());
        if fr >= 2 {
            continue;
        }
        let rate_rank = if range.contains_rate(48000) {
            0
        } else if range.contains_rate(44100) {
            1
        } else {
            2
        };
        let ch = range.channels();
        let ch_rank = if ch == 2 { 0 } else if ch == 1 { 1 } else { 2 };
        decorated.push((fr, rate_rank, ch_rank, range));
    }
    decorated.sort_by_key(|(a, b, c, _)| (*a, *b, *c));
    for (_, _, _, range) in decorated {
        let mut added = false;
        for rate in [48000u32, 44100u32] {
            if range.contains_rate(rate) {
                if let Some(s) = range.try_with_sample_rate(rate) {
                    add_candidate_both(&mut out, s.config(), s.sample_format());
                    added = true;
                }
            }
        }
        if !added {
            let rate = if 48000 < range.min_sample_rate() { range.min_sample_rate() } else { range.max_sample_rate() };
            if let Some(s) = range.try_with_sample_rate(rate) {
                add_candidate_both(&mut out, s.config(), s.sample_format());
            }
        }
    }
    out
}

fn input_candidates(dev: &cpal::Device) -> Vec<(StreamConfig, SampleFormat)> {
    let ranges = dev.supported_input_configs().ok().map(|it| it.collect::<Vec<cpal::SupportedStreamConfigRange>>()).unwrap_or_default();
    let default_cfg = dev.default_input_config().ok();
    config_candidates(ranges, default_cfg)
}

fn output_candidates(dev: &cpal::Device) -> Vec<(StreamConfig, SampleFormat)> {
    let ranges = dev.supported_output_configs().ok().map(|it| it.collect::<Vec<cpal::SupportedStreamConfigRange>>()).unwrap_or_default();
    let default_cfg = dev.default_output_config().ok();
    config_candidates(ranges, default_cfg)
}

fn low_latency_sinc() -> SincInterpolationParameters {
    SincInterpolationParameters::new(64, WindowFunction::BlackmanHarris2)
}

fn drift_step(rel: &mut f64, integral: &mut f64, fill: f64, target: f64) {
    let err = (fill - target).clamp(-1.0, 1.0);
    *integral = (*integral + err * 0.0004).clamp(-0.004, 0.004);
    let desired = (1.0 - (err * 0.003 + *integral)).clamp(0.995, 1.005);
    let delta = (desired - *rel).clamp(-0.00005, 0.00005);
    *rel += delta;
}

#[cfg(windows)]
mod mmcss {
    #[link(name = "avrt")]
    unsafe extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut std::ffi::c_void;
        fn AvRevertMmThreadCharacteristics(task_handle: *mut std::ffi::c_void) -> i32;
    }

    pub struct ProAudioThreadGuard {
        handle: Option<*mut std::ffi::c_void>,
        tried: bool,
    }

    impl ProAudioThreadGuard {
        pub fn new() -> Self {
            Self { handle: None, tried: false }
        }

        pub fn ensure(&mut self) {
            if self.tried {
                return;
            }
            self.tried = true;
            let name: Vec<u16> = "Pro Audio".chars().map(|c| c as u16).chain(std::iter::once(0)).collect();
            let mut index = 0u32;
            let handle = unsafe { AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index) };
            if !handle.is_null() {
                let _ = index;
                self.handle = Some(handle);
            }
        }

        pub fn release(&mut self) {
            if let Some(handle) = self.handle.take() {
                let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
            }
        }
    }

    impl Drop for ProAudioThreadGuard {
        fn drop(&mut self) {
            self.release();
        }
    }
}

#[cfg(windows)]
use mmcss::ProAudioThreadGuard;

#[cfg(not(windows))]
struct ProAudioThreadGuard {
    tried: bool,
}

#[cfg(not(windows))]
impl ProAudioThreadGuard {
    fn new() -> Self {
        Self { tried: false }
    }

    fn ensure(&mut self) {
        if self.tried {
            return;
        }
        self.tried = true;
    }

    fn release(&mut self) {}
}

struct MonoRing {
    buf: Vec<f32>,
    head: usize,
    count: usize,
}

impl MonoRing {
    fn new(capacity: usize) -> Self {
        Self { buf: vec![0.0; capacity.max(1)], head: 0, count: 0 }
    }

    fn len(&self) -> usize {
        self.count
    }

    fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn push(&mut self, src: &[f32]) -> usize {
        let cap = self.buf.len();
        let mut done = 0usize;
        while done < src.len() && self.count < cap {
            let idx = (self.head + self.count) % cap;
            let take = (src.len() - done).min(cap - idx).min(cap - self.count);
            self.buf[idx..idx + take].copy_from_slice(&src[done..done + take]);
            self.count += take;
            done += take;
        }
        done
    }

    fn pop(&mut self, dst: &mut [f32]) -> usize {
        let cap = self.buf.len();
        let mut done = 0usize;
        while done < dst.len() && self.count > 0 {
            let take = (dst.len() - done).min(cap - self.head).min(self.count);
            dst[done..done + take].copy_from_slice(&self.buf[self.head..self.head + take]);
            self.head = (self.head + take) % cap;
            self.count -= take;
            done += take;
        }
        done
    }
}

struct InputResampler {
    resampler: Async<f32>,
    in_buf: InterleavedOwned<f32>,
    out_buf: InterleavedOwned<f32>,
    staging: MonoRing,
    pull: Vec<f32>,
    rel: f64,
    integral: f64,
}

impl InputResampler {
    fn new(in_rate: u32) -> Option<Self> {
        let ratio = f64::from(SAMPLE_RATE) / f64::from(in_rate.max(1));
        let params = low_latency_sinc();
        let resampler = Async::<f32>::new_sinc(ratio, 1.01, &params, BLOCK, 1, FixedAsync::Output).ok()?;
        let in_len = resampler.input_frames_max().max(512);
        let out_len = resampler.output_frames_max().max(BLOCK);
        Some(Self {
            resampler,
            in_buf: InterleavedOwned::new(0.0, 1, in_len),
            out_buf: InterleavedOwned::new(0.0, 1, out_len),
            staging: MonoRing::new(STAGE_CAPACITY),
            pull: vec![0.0; in_len],
            rel: 1.0,
            integral: 0.0,
        })
    }

    fn process(&mut self, cons: &mut HeapCons<f32>, out: &mut [f32], meters: &Meters, err: &Arc<AtomicBool>) {
        let occupied = cons.occupied_len() + self.staging.len();
        drift_step(&mut self.rel, &mut self.integral, occupied as f64 / IN_CAPACITY as f64, TARGET_FILL);
        let _ = self.resampler.set_resample_ratio_relative(self.rel, false);
        let need = self.resampler.input_frames_next().min(self.pull.len());
        let mut attempts = 0usize;
        while self.staging.len() < need && attempts < 16 {
            attempts += 1;
            let want = (need - self.staging.len()).min(self.pull.len());
            if want == 0 {
                break;
            }
            let n = cons.pop_slice(&mut self.pull[..want]);
            if n == 0 {
                break;
            }
            self.staging.push(&self.pull[..n]);
        }
        let got = self.staging.pop(&mut self.pull[..need]);
        for i in got..need {
            self.pull[i] = 0.0;
        }
        if need > got {
            meters.voice_zero_samples.fetch_add((need - got) as u32, Ordering::Relaxed);
        }
        self.in_buf.copy_from_slice_to_channel(0, 0, &self.pull[..need]);
        match self.resampler.process_into_buffer(&self.in_buf, &mut self.out_buf, None) {
            Ok((_, produced)) => {
                let take = produced.min(out.len());
                self.out_buf.copy_from_channel_to_slice(0, 0, &mut out[..take]);
                for i in take..out.len() {
                    out[i] = 0.0;
                }
            }
            Err(_) => {
                out.fill(0.0);
                err.store(true, Ordering::Relaxed);
            }
        }
    }
}

struct OutputResampler {
    resampler: Async<f32>,
    in_buf: InterleavedOwned<f32>,
    out_buf: InterleavedOwned<f32>,
    staging: MonoRing,
    leftover: MonoRing,
    pull: Vec<f32>,
    out_pull: Vec<f32>,
    rel: f64,
    integral: f64,
}

impl OutputResampler {
    fn new(out_rate: u32) -> Option<Self> {
        let ratio = f64::from(out_rate.max(1)) / f64::from(SAMPLE_RATE);
        let params = low_latency_sinc();
        let resampler = Async::<f32>::new_sinc(ratio, 1.01, &params, BLOCK, 1, FixedAsync::Output).ok()?;
        let in_len = resampler.input_frames_max().max(512);
        let out_len = resampler.output_frames_max().max(BLOCK);
        Some(Self {
            resampler,
            in_buf: InterleavedOwned::new(0.0, 1, in_len),
            out_buf: InterleavedOwned::new(0.0, 1, out_len),
            staging: MonoRing::new(STAGE_CAPACITY),
            leftover: MonoRing::new(STAGE_CAPACITY),
            pull: vec![0.0; in_len],
            out_pull: vec![0.0; out_len],
            rel: 1.0,
            integral: 0.0,
        })
    }

    fn fill(&mut self, cons: &mut HeapCons<f32>, dst: &mut [f32], drift_on: &Arc<AtomicBool>, err: &Arc<AtomicBool>) {
        let mut filled = 0usize;
        while filled < dst.len() {
            if !self.leftover.is_empty() {
                let n = self.leftover.pop(&mut dst[filled..]);
                filled += n;
                continue;
            }
            let occupied = cons.occupied_len() + self.staging.len();
            if drift_on.load(Ordering::Relaxed) {
                drift_step(&mut self.rel, &mut self.integral, occupied as f64 / OUT_CAPACITY as f64, TARGET_FILL);
                let _ = self.resampler.set_resample_ratio_relative(self.rel, false);
            } else if self.rel != 1.0 {
                let _ = self.resampler.set_resample_ratio_relative(1.0, false);
                self.rel = 1.0;
                self.integral = 0.0;
            }
            let need = self.resampler.input_frames_next().min(self.pull.len());
            let mut attempts = 0usize;
            while self.staging.len() < need && attempts < 16 {
                attempts += 1;
                let want = (need - self.staging.len()).min(self.pull.len());
                if want == 0 {
                    break;
                }
                let n = cons.pop_slice(&mut self.pull[..want]);
                if n == 0 {
                    break;
                }
                self.staging.push(&self.pull[..n]);
            }
            if self.staging.len() < need {
                break;
            }
            let got = self.staging.pop(&mut self.pull[..need]);
            self.in_buf.copy_from_slice_to_channel(0, 0, &self.pull[..got]);
            match self.resampler.process_into_buffer(&self.in_buf, &mut self.out_buf, None) {
                Ok((_, produced)) => {
                    let take = produced.min(self.out_pull.len());
                    self.out_buf.copy_from_channel_to_slice(0, 0, &mut self.out_pull[..take]);
                    self.leftover.push(&self.out_pull[..take]);
                }
                Err(_) => {
                    err.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
        dst[filled..].fill(0.0);
    }
}

fn build_input_f32(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, wake: Arc<std::sync::OnceLock<std::thread::Thread>>, meters: Arc<Meters>, mut probe_prod: Option<HeapProd<f32>>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let err_data = err_flag.clone();
    let meters_data = meters.clone();
    dev.build_input_stream::<f32, _, _>(cfg, move |data, _info| {
        if data.len() % channels != 0 {
            err_data.store(true, Ordering::Relaxed);
            return;
        }
        let frames = data.len() / channels;
        let mut scratch = [0.0f32; 256];
        let mut done = 0usize;
        let mut raw_peak = 0.0f32;
        let mut raw_power = 0.0f64;
        let mut raw_count = 0.0f64;
        while done < frames {
            let chunk = (frames - done).min(256);
            for (i, frame) in data[(done * channels)..].chunks_exact(channels).take(chunk).enumerate() {
                let mut sum = 0.0f32;
                for &sample in frame {
                    sum += sample;
                }
                scratch[i] = sum / (channels as f32);
                let raw = scratch[i];
                raw_peak = raw_peak.max(raw.abs());
                raw_power += f64::from(raw) * f64::from(raw);
                raw_count += 1.0;
            }
            if let Some(pp) = probe_prod.as_mut() {
                let _ = pp.push_slice(&scratch[..chunk]);
            }
            if prod.push_slice(&scratch[..chunk]) < chunk {
                err_data.store(true, Ordering::Relaxed);
            }
            let _ = prod_ui.push_slice(&scratch[..chunk]);
            done += chunk;
        }
        meters_data.raw_input_peak.store(raw_peak.to_bits(), Ordering::Relaxed);
        let raw_rms_db = 10.0 * (raw_power / raw_count.max(1.0)).max(1.0e-12).log10();
        meters_data.raw_input_rms_db.store((raw_rms_db as f32).to_bits(), Ordering::Relaxed);
        meters_data.in_fill_samples.store(prod.occupied_len() as u32, Ordering::Relaxed);
        if let Some(thread) = wake.get() {
            thread.unpark();
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_input_i16(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, wake: Arc<std::sync::OnceLock<std::thread::Thread>>, meters: Arc<Meters>, mut probe_prod: Option<HeapProd<f32>>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let err_data = err_flag.clone();
    let meters_data = meters.clone();
    dev.build_input_stream::<i16, _, _>(cfg, move |data, _info| {
        if data.len() % channels != 0 {
            err_data.store(true, Ordering::Relaxed);
            return;
        }
        let frames = data.len() / channels;
        let mut scratch = [0.0f32; 256];
        let mut done = 0usize;
        let mut raw_peak = 0.0f32;
        let mut raw_power = 0.0f64;
        let mut raw_count = 0.0f64;
        while done < frames {
            let chunk = (frames - done).min(256);
            for (i, frame) in data[(done * channels)..].chunks_exact(channels).take(chunk).enumerate() {
                let mut sum = 0.0f32;
                for &sample in frame {
                    sum += f32::from(sample) / 32768.0;
                }
                scratch[i] = sum / (channels as f32);
                let raw = scratch[i];
                raw_peak = raw_peak.max(raw.abs());
                raw_power += f64::from(raw) * f64::from(raw);
                raw_count += 1.0;
            }
            if let Some(pp) = probe_prod.as_mut() {
                let _ = pp.push_slice(&scratch[..chunk]);
            }
            if prod.push_slice(&scratch[..chunk]) < chunk {
                err_data.store(true, Ordering::Relaxed);
            }
            let _ = prod_ui.push_slice(&scratch[..chunk]);
            done += chunk;
        }
        meters_data.raw_input_peak.store(raw_peak.to_bits(), Ordering::Relaxed);
        let raw_rms_db = 10.0 * (raw_power / raw_count.max(1.0)).max(1.0e-12).log10();
        meters_data.raw_input_rms_db.store((raw_rms_db as f32).to_bits(), Ordering::Relaxed);
        meters_data.in_fill_samples.store(prod.occupied_len() as u32, Ordering::Relaxed);
        if let Some(thread) = wake.get() {
            thread.unpark();
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_f32(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, drift_on: Arc<AtomicBool>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut state = match OutputResampler::new(cfg.sample_rate) {
        Some(s) => s,
        None => return Err(String::from("не удалось создать ресемплер выхода")),
    };
    let mut tmp: Vec<f32> = vec![0.0; CALLBACK_CHUNK];
    let ceiling = db_to_linear(DEVICE_CEILING_DB);
    let err_data = err_flag.clone();
    dev.build_output_stream::<f32, _, _>(cfg, move |data, _info| {
        let frames = data.len() / channels;
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(tmp.len());
            state.fill(&mut cons, &mut tmp[..chunk], &drift_on, &err_data);
            for i in 0..chunk {
                let v = ceiling_sample(tmp[i], ceiling);
                let idx = (done + i) * channels;
                for c in 0..channels {
                    data[idx + c] = v;
                }
            }
            done += chunk;
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_i16(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, drift_on: Arc<AtomicBool>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut state = match OutputResampler::new(cfg.sample_rate) {
        Some(s) => s,
        None => return Err(String::from("не удалось создать ресемплер выхода")),
    };
    let mut tmp: Vec<f32> = vec![0.0; CALLBACK_CHUNK];
    let ceiling = db_to_linear(DEVICE_CEILING_DB);
    let err_data = err_flag.clone();
    dev.build_output_stream::<i16, _, _>(cfg, move |data, _info| {
        let frames = data.len() / channels;
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(tmp.len());
            state.fill(&mut cons, &mut tmp[..chunk], &drift_on, &err_data);
            for i in 0..chunk {
                let v = (ceiling_sample(tmp[i], ceiling) * 32767.0) as i16;
                let idx = (done + i) * channels;
                for c in 0..channels {
                    data[idx + c] = v;
                }
            }
            done += chunk;
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_by_fmt(dev: &cpal::Device, cfg: StreamConfig, fmt: SampleFormat, cons: HeapCons<f32>, drift_on: Arc<AtomicBool>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    match fmt {
        SampleFormat::F32 => build_output_f32(dev, cfg, cons, drift_on, err_flag),
        SampleFormat::I16 => build_output_i16(dev, cfg, cons, drift_on, err_flag),
        _ => Err(format!("Неподдерживаемый формат вывода: {fmt:?}")),
    }
}

mod ks {
    use super::{ceiling_sample, OutputResampler, DEVICE_CEILING_DB};
    use crate::state::db_to_linear;
    use ringbuf::HeapCons;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, SetupDiGetDeviceRegistryPropertyW,
        DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVINFO_DATA, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SPDRP_FRIENDLYNAME,
    };
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::KernelStreaming::{IOCTL_KS_PROPERTY, IOCTL_KS_WRITE_STREAM, KSCATEGORY_RENDER, KSPIN_CONNECT, KSSTREAM_HEADER, KsCreatePin2};
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE};
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Threading::{AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const PIN_SET_GUID: (u32, u16, u16, [u8; 8]) = (0x8C134960, 0x51AD, 0x11CF, [0x87, 0x8A, 0x94, 0xF8, 0x01, 0xC1, 0x00, 0x00]);
    const CONN_SET_GUID: (u32, u16, u16, [u8; 8]) = (0x1D58C920, 0xAC9B, 0x11CF, [0xA5, 0xD6, 0x28, 0xDB, 0x04, 0xC1, 0x00, 0x00]);

    fn put_u16(v: &mut [u8], off: usize, x: u16) {
        v[off..off + 2].copy_from_slice(&x.to_le_bytes());
    }

    fn put_u32(v: &mut [u8], off: usize, x: u32) {
        v[off..off + 4].copy_from_slice(&x.to_le_bytes());
    }

    fn put_guid(v: &mut [u8], off: usize, g: (u32, u16, u16, [u8; 8])) {
        v[off..off + 4].copy_from_slice(&g.0.to_le_bytes());
        v[off + 4..off + 6].copy_from_slice(&g.1.to_le_bytes());
        v[off + 6..off + 8].copy_from_slice(&g.2.to_le_bytes());
        v[off + 8..off + 16].copy_from_slice(&g.3);
    }

    fn ks_get_u32(handle: HANDLE, set: (u32, u16, u16, [u8; 8]), id: u32, pin: Option<u32>) -> Option<u32> {
        let mut input = vec![0u8; 32];
        put_guid(&mut input, 0, set);
        put_u32(&mut input, 16, id);
        put_u32(&mut input, 20, 1);
        if let Some(p) = pin {
            put_u32(&mut input, 24, p);
        }
        let mut out = [0u8; 4];
        let mut ret: u32 = 0;
        let res = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_KS_PROPERTY,
                Some(input.as_ptr() as *const c_void),
                input.len() as u32,
                Some(out.as_mut_ptr() as *mut c_void),
                out.len() as u32,
                Some(&mut ret),
                None,
            )
        };
        match res {
            Ok(()) if ret >= 4 => Some(u32::from_le_bytes(out)),
            _ => None,
        }
    }

    fn ks_set_state(handle: HANDLE, state: u32) -> bool {
        let mut input = vec![0u8; 28];
        put_guid(&mut input, 0, CONN_SET_GUID);
        put_u32(&mut input, 16, 0);
        put_u32(&mut input, 20, 2);
        put_u32(&mut input, 24, state);
        let mut out = [0u8; 4];
        let mut ret: u32 = 0;
        unsafe {
            DeviceIoControl(
                handle,
                IOCTL_KS_PROPERTY,
                Some(input.as_ptr() as *const c_void),
                input.len() as u32,
                Some(out.as_mut_ptr() as *mut c_void),
                out.len() as u32,
                Some(&mut ret),
                None,
            )
        }
        .is_ok()
    }

    fn find_pin(filter: HANDLE) -> Option<u32> {
        let mut count = ks_get_u32(filter, PIN_SET_GUID, 2, Some(u32::MAX)).unwrap_or(0);
        if count == 0 || count > 64 {
            count = 16;
        }
        for pin_id in 0..count {
            let flow = match ks_get_u32(filter, PIN_SET_GUID, 2, Some(pin_id)) {
                Some(v) => v,
                None => continue,
            };
            if flow != 1 {
                continue;
            }
            let comm = match ks_get_u32(filter, PIN_SET_GUID, 7, Some(pin_id)) {
                Some(v) => v,
                None => continue,
            };
            if comm == 1 {
                return Some(pin_id);
            }
        }
        None
    }

    fn friendly_matches(text: &str) -> bool {
        let low = text.to_ascii_lowercase();
        low.contains("cable") || low.contains("virtual cable") || low.contains("vb-audio") || low.contains("vb audio") || low.contains("vbcable")
    }

    fn thread_main(mut cons: HeapCons<f32>, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>, tx: Sender<Result<(u32, String), String>>) {
        let mut task_index: u32 = 0;
        let mm_ok = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_index) }.is_ok();
        if !mm_ok {
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        }
        macro_rules! fail {
            ($msg:expr) => {{
                let _ = tx.send(Err($msg));
                return;
            }};
        }
        let devs = match unsafe { SetupDiGetClassDevsW(Some(&KSCATEGORY_RENDER), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) } {
            Ok(d) => d,
            Err(e) => fail!(format!("SetupDiGetClassDevsW KSCATEGORY_RENDER: {e}")),
        };
        let mut chosen_filter: Option<HANDLE> = None;
        let mut chosen_pin: Option<u32> = None;
        for i in 0..32u32 {
            if stop.load(Ordering::Relaxed) {
                let _ = unsafe { SetupDiDestroyDeviceInfoList(devs) };
                fail!(String::from("запуск WDM-KS остановлен"));
            }
            let mut iface: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
            iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if unsafe { SetupDiEnumDeviceInterfaces(devs, None, &KSCATEGORY_RENDER, i, &mut iface) }.is_err() {
                break;
            }
            let mut devinfo: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
            devinfo.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            let mut required: u32 = 0;
            let _ = unsafe { SetupDiGetDeviceInterfaceDetailW(devs, &iface, None, 0, Some(&mut required), Some(&mut devinfo)) };
            if required == 0 {
                continue;
            }
            let mut buf = vec![0u8; required as usize];
            let detail_ptr = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            unsafe { (*detail_ptr).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32; }
            if unsafe { SetupDiGetDeviceInterfaceDetailW(devs, &iface, Some(detail_ptr), required, Some(&mut required), Some(&mut devinfo)) }.is_err() {
                continue;
            }
            let path = {
                let units = unsafe { std::slice::from_raw_parts(buf.as_ptr().add(4) as *const u16, ((required as usize).saturating_sub(4)) / 2) };
                let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                String::from_utf16_lossy(&units[..end])
            };
            let mut name_buf = vec![0u8; 1024];
            let friendly = match unsafe { SetupDiGetDeviceRegistryPropertyW(devs, &devinfo, SPDRP_FRIENDLYNAME, None, Some(&mut name_buf), None) } {
                Ok(()) => {
                    let units: Vec<u16> = name_buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                    String::from_utf16_lossy(&units[..end])
                }
                Err(_) => String::new(),
            };
            if path.is_empty() || (!friendly_matches(&path) && !friendly_matches(&friendly)) {
                continue;
            }
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let opened = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_MODE(1 | 2),
                    None,
                    FILE_CREATION_DISPOSITION(3),
                    FILE_FLAGS_AND_ATTRIBUTES(0x80),
                    None,
                )
            };
            let handle = match opened {
                Ok(h) => h,
                Err(_) => continue,
            };
            match find_pin(handle) {
                Some(pin) => {
                    chosen_filter = Some(handle);
                    chosen_pin = Some(pin);
                    break;
                }
                None => {
                    let _ = unsafe { CloseHandle(handle) };
                }
            }
        }
        let _ = unsafe { SetupDiDestroyDeviceInfoList(devs) };
        let filter = match chosen_filter {
            Some(h) => h,
            None => fail!(String::from("KS render-пин VB-CABLE не найден (SetupDi/KSPROPERTY_PIN)")),
        };
        let pin_id = chosen_pin.unwrap_or(0);
        let mut connect = vec![0u8; 256];
        put_guid(&mut connect, 0, (0x1A8766A0, 0x62CE, 0x11CF, [0xA5, 0xD6, 0x28, 0xDB, 0x04, 0xC1, 0x00, 0x00]));
        put_u32(&mut connect, 48, pin_id);
        put_u32(&mut connect, 64, 0x8000_0000);
        put_guid(&mut connect, 72, (0x73647561, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]));
        put_guid(&mut connect, 88, (0x00000001, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]));
        put_guid(&mut connect, 104, (0x05589F81, 0xC356, 0x11CE, [0xBF, 0x01, 0x00, 0xAA, 0x00, 0x55, 0x59, 0x5A]));
        put_u32(&mut connect, 124, 4);
        put_u16(&mut connect, 132, 1);
        put_u16(&mut connect, 134, 2);
        put_u32(&mut connect, 136, 48000);
        put_u32(&mut connect, 140, 192000);
        put_u16(&mut connect, 144, 4);
        put_u16(&mut connect, 146, 16);
        put_u16(&mut connect, 148, 0);
        let pin_handle = match unsafe { KsCreatePin2(filter, connect.as_ptr() as *const KSPIN_CONNECT, GENERIC_READ | GENERIC_WRITE) } {
            Ok(h) => h,
            Err(e) => {
                let _ = unsafe { CloseHandle(filter) };
                fail!(format!("KsCreatePin2 VB-CABLE pin {pin_id}: {e}"));
            }
        };
        let _ = unsafe { CloseHandle(filter) };
        if !ks_set_state(pin_handle, 3) {
            let _ = unsafe { CloseHandle(pin_handle) };
            fail!(String::from("KSPROPERTY_CONNECTION_STATE RUN не принят"));
        }
        let state_opt = OutputResampler::new(48000);
        let mut state = match state_opt {
            Some(s) => s,
            None => {
                let _ = ks_set_state(pin_handle, 0);
                let _ = unsafe { CloseHandle(pin_handle) };
                fail!(String::from("не удалось создать ресемплер WDM-KS выхода"));
            }
        };
        let _ = tx.send(Ok((48000, String::from("48000 Гц · pcm16 · 2 кан."))));
        let ceiling = db_to_linear(DEVICE_CEILING_DB);
        let drift_off = Arc::new(AtomicBool::new(false));
        let mut tmp: Vec<f32> = vec![0.0; 480];
        let mut pcm: Vec<u8> = vec![0u8; 480 * 2 * 2];
        let mut header: KSSTREAM_HEADER = unsafe { std::mem::zeroed() };
        let mut next_tick = Instant::now() + Duration::from_millis(10);
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            state.fill(&mut cons, &mut tmp, &drift_off, &err_flag);
            for f in 0..480 {
                let v = ceiling_sample(tmp[f], ceiling);
                let s = (v * 32767.0) as i16;
                for c in 0..2 {
                    let base = (f * 2 + c) * 2;
                    pcm[base..base + 2].copy_from_slice(&s.to_le_bytes());
                }
            }
            header.Size = std::mem::size_of::<KSSTREAM_HEADER>() as u32;
            header.TypeSpecificFlags = 0;
            header.Duration = 0;
            header.FrameExtent = pcm.len() as u32;
            header.DataUsed = pcm.len() as u32;
            header.Data = pcm.as_mut_ptr() as *mut c_void;
            header.OptionsFlags = 0;
            let mut ret: u32 = 0;
            let res = unsafe {
                DeviceIoControl(
                    pin_handle,
                    IOCTL_KS_WRITE_STREAM,
                    Some(&header as *const KSSTREAM_HEADER as *const c_void),
                    std::mem::size_of::<KSSTREAM_HEADER>() as u32,
                    None,
                    0,
                    Some(&mut ret),
                    None,
                )
            };
            if res.is_err() {
                err_flag.store(true, Ordering::Relaxed);
                break;
            }
            let now = Instant::now();
            if now < next_tick {
                std::thread::sleep(next_tick - now);
                next_tick += Duration::from_millis(10);
            } else {
                next_tick = now + Duration::from_millis(10);
            }
        }
        let _ = ks_set_state(pin_handle, 0);
        let _ = unsafe { CloseHandle(pin_handle) };
    }

    pub fn try_start(cons: HeapCons<f32>, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>) -> Result<(JoinHandle<()>, u32, String), String> {
        let (tx, rx) = channel::<Result<(u32, String), String>>();
        let err_thread = err_flag.clone();
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            thread_main(cons, err_thread, stop_thread, tx);
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((rate, label))) => Ok((handle, rate, label)),
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(msg)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                let _ = handle.join();
                Err(String::from("таймаут запуска WDM-KS"))
            }
        }
    }
}

mod exclusive {
    use super::{ceiling_sample, OutputResampler, DEVICE_CEILING_DB};
    use crate::state::db_to_linear;
    use ringbuf::HeapCons;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, DEVICE_STATE_ACTIVE, eRender, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator,
        MMDeviceEnumerator, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Threading::{
        AvSetMmThreadCharacteristicsW, CreateEventW, GetCurrentThread, SetThreadPriority, WaitForSingleObject, THREAD_PRIORITY_TIME_CRITICAL,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum ExKind {
        F32,
        I16,
        I24,
        I32,
    }

    #[derive(Debug)]
    struct ExInfo {
        rate: u32,
        channels: u16,
        kind: ExKind,
        label: String,
    }

    fn kind_label(kind: ExKind) -> &'static str {
        match kind {
            ExKind::F32 => "float32",
            ExKind::I16 => "pcm16",
            ExKind::I24 => "pcm24",
            ExKind::I32 => "pcm32",
        }
    }

    fn get_u16(v: &[u8], off: usize) -> u16 {
        u16::from_le_bytes([v[off], v[off + 1]])
    }

    fn get_u32(v: &[u8], off: usize) -> u32 {
        u32::from_le_bytes([v[off], v[off + 1], v[off + 2], v[off + 3]])
    }

    fn put_u16(v: &mut [u8], off: usize, x: u16) {
        v[off..off + 2].copy_from_slice(&x.to_le_bytes());
    }

    fn put_u32(v: &mut [u8], off: usize, x: u32) {
        v[off..off + 4].copy_from_slice(&x.to_le_bytes());
    }

    fn plain_format(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let bytes_per_sample = (bits / 8).max(1);
        let block_align = channels.saturating_mul(bytes_per_sample);
        let mut v = vec![0u8; 18];
        put_u16(&mut v, 0, tag);
        put_u16(&mut v, 2, channels);
        put_u32(&mut v, 4, rate);
        put_u32(&mut v, 8, rate.saturating_mul(u32::from(block_align)));
        put_u16(&mut v, 12, block_align);
        put_u16(&mut v, 14, bits);
        put_u16(&mut v, 16, 0);
        v
    }

    fn extensible_format(channels: u16, rate: u32, container_bits: u16, valid_bits: u16, is_float: bool) -> Vec<u8> {
        let bytes_per_sample = (container_bits / 8).max(1);
        let block_align = channels.saturating_mul(bytes_per_sample);
        let mut v = vec![0u8; 40];
        put_u16(&mut v, 0, 0xFFFE);
        put_u16(&mut v, 2, channels);
        put_u32(&mut v, 4, rate);
        put_u32(&mut v, 8, rate.saturating_mul(u32::from(block_align)));
        put_u16(&mut v, 12, block_align);
        put_u16(&mut v, 14, container_bits);
        put_u16(&mut v, 16, 22);
        put_u16(&mut v, 18, valid_bits);
        let mask: u32 = if channels == 1 {
            0x4
        } else if channels == 2 {
            0x3
        } else {
            0
        };
        put_u32(&mut v, 20, mask);
        let first: u32 = if is_float { 3 } else { 1 };
        v[24..28].copy_from_slice(&first.to_le_bytes());
        v[28] = 0x00;
        v[29] = 0x00;
        v[30] = 0x10;
        v[31] = 0x00;
        v[32] = 0x80;
        v[33] = 0x00;
        v[34] = 0x00;
        v[35] = 0xAA;
        v[36] = 0x00;
        v[37] = 0x38;
        v[38] = 0x9B;
        v[39] = 0x71;
        v
    }

    fn parse_format(bytes: &[u8]) -> Option<ExInfo> {
        if bytes.len() < 18 {
            return None;
        }
        let tag = get_u16(bytes, 0);
        let channels = get_u16(bytes, 2);
        let rate = get_u32(bytes, 4);
        let bits = get_u16(bytes, 14);
        if channels == 0 || rate == 0 {
            return None;
        }
        let kind = if tag == 0xFFFE {
            if bytes.len() < 40 {
                return None;
            }
            let first = get_u32(bytes, 24);
            if first == 3 {
                ExKind::F32
            } else if bits == 16 {
                ExKind::I16
            } else if bits == 24 {
                ExKind::I24
            } else if bits == 32 {
                ExKind::I32
            } else {
                return None;
            }
        } else if tag == 3 {
            ExKind::F32
        } else if bits == 16 {
            ExKind::I16
        } else if bits == 24 {
            ExKind::I24
        } else if bits == 32 {
            ExKind::I32
        } else {
            return None;
        };
        let label = format!("{} Гц · {} · {} кан.", rate, kind_label(kind), channels);
        Some(ExInfo {
            rate,
            channels,
            kind,
            label,
        })
    }

    fn friendly_name(device: &IMMDevice) -> Option<String> {
        unsafe {
            let store: IPropertyStore = device.OpenPropertyStore(STGM_READ).ok()?;
            let mut variant = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            let vt = variant.Anonymous.Anonymous.vt;
            let result = if vt == VT_LPWSTR {
                let pwsz = variant.Anonymous.Anonymous.Anonymous.pwszVal;
                if pwsz.0.is_null() {
                    None
                } else {
                    pwsz.to_string().ok()
                }
            } else {
                None
            };
            let _ = PropVariantClear(&mut variant);
            result
        }
    }

    fn thread_main(mut cons: HeapCons<f32>, endpoint_id: String, device_name: String, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>, tx: Sender<Result<(u32, String), String>>) {
        let mut task_index: u32 = 0;
        let mm_ok = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_index) }.is_ok();
        if !mm_ok {
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        }
        let hr_init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_ready = hr_init.0 == 0 || hr_init.0 == 1;
        macro_rules! fail {
            ($msg:expr) => {{
                if com_ready {
                    unsafe { CoUninitialize() };
                }
                let _ = tx.send(Err($msg));
                return;
            }};
        }
        let enumerator: IMMDeviceEnumerator = match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(v) => v,
            Err(e) => fail!(format!("CoCreateInstance MMDeviceEnumerator: {e}")),
        };
        let collection = match unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) } {
            Ok(v) => v,
            Err(e) => fail!(format!("EnumAudioEndpoints: {e}")),
        };
        let count = match unsafe { collection.GetCount() } {
            Ok(v) => v,
            Err(e) => fail!(format!("GetCount endpoints: {e}")),
        };
        let mut selected: Option<IMMDevice> = None;
        for i in 0..count {
            if stop.load(Ordering::Relaxed) {
                fail!(String::from("запуск Exclusive остановлен"));
            }
            let device = match unsafe { collection.Item(i) } {
                Ok(d) => d,
                Err(_) => continue,
            };
            let mut matched = false;
            if !endpoint_id.is_empty() {
                if let Ok(pwsz) = unsafe { device.GetId() } {
                    let id_str = unsafe { pwsz.to_string() }.unwrap_or_default();
                    unsafe { CoTaskMemFree(Some(pwsz.0 as *const c_void)); }
                    if id_str == endpoint_id {
                        matched = true;
                    }
                }
            }
            if !matched {
                if let Some(friendly) = friendly_name(&device) {
                    if friendly == device_name {
                        matched = true;
                    }
                }
            }
            if matched {
                selected = Some(device);
                break;
            }
        }
        let device = match selected {
            Some(d) => d,
            None => fail!(format!("endpoint «{device_name}» не найден в MMDeviceEnumerator")),
        };
        let client: IAudioClient = match unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) } {
            Ok(c) => c,
            Err(e) => fail!(format!("Activate IAudioClient: {e}")),
        };
        drop(device);
        drop(collection);
        drop(enumerator);
        let mut channels_hint: u16 = 2;
        let mut candidates: Vec<Vec<u8>> = Vec::new();
        if let Ok(mix_ptr) = unsafe { client.GetMixFormat() } {
            if !mix_ptr.is_null() {
                let total = 18usize + (unsafe { (*mix_ptr).cbSize } as usize);
                let bytes = unsafe { std::slice::from_raw_parts(mix_ptr as *const u8, total) }.to_vec();
                if let Some(info) = parse_format(&bytes) {
                    channels_hint = info.channels.max(1);
                }
                candidates.push(bytes);
                unsafe { CoTaskMemFree(Some(mix_ptr as *const c_void)); }
            }
        }
        for rate in [48000u32, 44100u32] {
            candidates.push(extensible_format(channels_hint, rate, 32, 32, true));
            candidates.push(plain_format(1, channels_hint, rate, 16));
            candidates.push(extensible_format(channels_hint, rate, 32, 32, false));
            candidates.push(extensible_format(channels_hint, rate, 32, 24, false));
            candidates.push(plain_format(1, channels_hint, rate, 24));
            candidates.push(plain_format(1, channels_hint, rate, 32));
        }
        let mut chosen: Option<Vec<u8>> = None;
        let mut chosen_info: Option<ExInfo> = None;
        let mut last_err = String::from("нет поддерживаемых Exclusive форматов");
        for mut candidate in candidates {
            if stop.load(Ordering::Relaxed) {
                fail!(String::from("запуск Exclusive остановлен"));
            }
            let mut closest: *mut WAVEFORMATEX = std::ptr::null_mut();
            let hr = unsafe { client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, candidate.as_ptr() as *const WAVEFORMATEX, Some(&mut closest)) };
            if hr.0 == 1 {
                if !closest.is_null() {
                    let total = 18usize + (unsafe { (*closest).cbSize } as usize);
                    candidate = unsafe { std::slice::from_raw_parts(closest as *const u8, total) }.to_vec();
                    unsafe { CoTaskMemFree(Some(closest as *const c_void)); }
                } else {
                    continue;
                }
            } else if hr.0 != 0 {
                if !closest.is_null() {
                    unsafe { CoTaskMemFree(Some(closest as *const c_void)); }
                }
                last_err = format!("IsFormatSupported Exclusive: 0x{:08X}", hr.0 as u32);
                continue;
            }
            let info = match parse_format(&candidate) {
                Some(i) => i,
                None => continue,
            };
            match unsafe { client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, 0, candidate.as_ptr() as *const WAVEFORMATEX, None) } {
                Ok(()) => {
                    chosen = Some(candidate);
                    chosen_info = Some(info);
                    break;
                }
                Err(e) => {
                    last_err = format!("Initialize Exclusive: {e}");
                }
            }
        }
        let info = match (chosen, chosen_info) {
            (Some(_), Some(info)) => info,
            _ => fail!(last_err),
        };
        let event_handle: HANDLE = match unsafe { CreateEventW(None, false, false, windows::core::PCWSTR::null()) } {
            Ok(h) => h,
            Err(e) => fail!(format!("CreateEventW: {e}")),
        };
        if let Err(e) = unsafe { client.SetEventHandle(event_handle) } {
            let _ = unsafe { CloseHandle(event_handle) };
            fail!(format!("SetEventHandle: {e}"));
        }
        let render: IAudioRenderClient = match unsafe { client.GetService::<IAudioRenderClient>() } {
            Ok(r) => r,
            Err(e) => {
                let _ = unsafe { CloseHandle(event_handle) };
                fail!(format!("GetService IAudioRenderClient: {e}"));
            }
        };
        let mut buffer_frames = match unsafe { client.GetBufferSize() } {
            Ok(v) => v,
            Err(e) => {
                drop(render);
                let _ = unsafe { CloseHandle(event_handle) };
                fail!(format!("GetBufferSize: {e}"));
            }
        };
        if buffer_frames == 0 {
            buffer_frames = 480;
        }
        if let Err(e) = unsafe { client.Start() } {
            drop(render);
            let _ = unsafe { CloseHandle(event_handle) };
            fail!(format!("IAudioClient Start: {e}"));
        }
        let state_opt = OutputResampler::new(info.rate);
        let mut state = match state_opt {
            Some(s) => s,
            None => {
                let _ = unsafe { client.Stop() };
                drop(render);
                let _ = unsafe { CloseHandle(event_handle) };
                fail!(String::from("не удалось создать ресемплер Exclusive выхода"));
            }
        };
        let _ = tx.send(Ok((info.rate, info.label.clone())));
        let ceiling = db_to_linear(DEVICE_CEILING_DB);
        let drift_off = Arc::new(AtomicBool::new(false));
        let channels_usize = info.channels.max(1) as usize;
        let stride: usize = match info.kind {
            ExKind::F32 | ExKind::I32 => 4,
            ExKind::I16 => 2,
            ExKind::I24 => 3,
        };
        let mut tmp: Vec<f32> = vec![0.0; buffer_frames as usize];
        'render: loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let wait = unsafe { WaitForSingleObject(event_handle, 100) };
            if wait.0 == 0xFFFF_FFFFu32 {
                err_flag.store(true, Ordering::Relaxed);
                break;
            }
            if wait.0 != 0 {
                continue;
            }
            loop {
                let padding = match unsafe { client.GetCurrentPadding() } {
                    Ok(p) => p,
                    Err(_) => {
                        err_flag.store(true, Ordering::Relaxed);
                        break 'render;
                    }
                };
                let frames_avail = buffer_frames.saturating_sub(padding);
                if frames_avail == 0 {
                    break;
                }
                let buffer_ptr = match unsafe { render.GetBuffer(frames_avail) } {
                    Ok(p) => p,
                    Err(_) => {
                        err_flag.store(true, Ordering::Relaxed);
                        break 'render;
                    }
                };
                if buffer_ptr.is_null() {
                    err_flag.store(true, Ordering::Relaxed);
                    break 'render;
                }
                let frames_usize = (frames_avail as usize).min(tmp.len());
                state.fill(&mut cons, &mut tmp[..frames_usize], &drift_off, &err_flag);
                let dst = unsafe { std::slice::from_raw_parts_mut(buffer_ptr, frames_usize * channels_usize * stride) };
                for f in 0..frames_usize {
                    let v = ceiling_sample(tmp[f], ceiling);
                    for c in 0..channels_usize {
                        let base = (f * channels_usize + c) * stride;
                        match info.kind {
                            ExKind::F32 => {
                                dst[base..base + 4].copy_from_slice(&v.to_le_bytes());
                            }
                            ExKind::I16 => {
                                dst[base..base + 2].copy_from_slice(&((v * 32767.0) as i16).to_le_bytes());
                            }
                            ExKind::I24 => {
                                let s = (v * 8388607.0) as i32;
                                dst[base..base + 3].copy_from_slice(&s.to_le_bytes()[..3]);
                            }
                            ExKind::I32 => {
                                dst[base..base + 4].copy_from_slice(&((v * 2147483647.0) as i32).to_le_bytes());
                            }
                        }
                    }
                }
                if unsafe { render.ReleaseBuffer(frames_avail, 0) }.is_err() {
                    err_flag.store(true, Ordering::Relaxed);
                    break 'render;
                }
                if frames_usize < frames_avail as usize {
                    break;
                }
            }
        }
        let _ = unsafe { client.Stop() };
        drop(render);
        let _ = unsafe { CloseHandle(event_handle) };
        drop(client);
        if com_ready {
            unsafe { CoUninitialize() };
        }
    }

    pub fn try_start(endpoint_id: &str, device_name: &str, cons: HeapCons<f32>, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>) -> Result<(JoinHandle<()>, u32, String), String> {
        let (tx, rx) = channel::<Result<(u32, String), String>>();
        let endpoint_owned = endpoint_id.to_string();
        let name_owned = device_name.to_string();
        let err_thread = err_flag.clone();
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            thread_main(cons, endpoint_owned, name_owned, err_thread, stop_thread, tx);
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((rate, label))) => Ok((handle, rate, label)),
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(msg)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                let _ = handle.join();
                Err(String::from("таймаут запуска Exclusive"))
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn plain_pcm16_layout_and_parse() {
            let b = plain_format(1, 2, 48000, 16);
            assert_eq!(b.len(), 18);
            assert_eq!(get_u32(&b, 4), 48000);
            assert_eq!(get_u16(&b, 12), 4);
            assert_eq!(get_u16(&b, 14), 16);
            let info = parse_format(&b).unwrap();
            assert_eq!(info.rate, 48000);
            assert_eq!(info.channels, 2);
            assert_eq!(info.kind, ExKind::I16);
        }

        #[test]
        fn extensible_float_layout_and_parse() {
            let b = extensible_format(2, 48000, 32, 32, true);
            assert_eq!(b.len(), 40);
            assert_eq!(get_u16(&b, 0), 0xFFFE);
            assert_eq!(get_u16(&b, 16), 22);
            assert_eq!(get_u32(&b, 20), 3);
            assert_eq!(get_u32(&b, 24), 3);
            let info = parse_format(&b).unwrap();
            assert_eq!(info.kind, ExKind::F32);
            let pcm = extensible_format(2, 44100, 32, 32, false);
            assert_eq!(get_u32(&pcm, 24), 1);
            assert_eq!(parse_format(&pcm).unwrap().kind, ExKind::I32);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pacing {
    Main,
    Monitor,
    Timer,
}

fn mix_output_buses(voice: &[f32], pad: &[f32], voice_monitor: bool, pad_monitor: bool, main: &mut [f32], monitor: &mut [f32]) {
    for (((m, mon), v), p) in main.iter_mut().zip(monitor.iter_mut()).zip(voice.iter()).zip(pad.iter()) {
        *m = *v + *p;
        *mon = (if voice_monitor { *v } else { 0.0 }) + (if pad_monitor { *p } else { 0.0 });
    }
}

fn push_block(prod: &mut HeapProd<f32>, block: &[f32]) -> bool {
    prod.vacant_len() >= block.len() && prod.push_slice(block) == block.len()
}

fn dsp_loop(mut cons_in: HeapCons<f32>, mut prod_out: HeapProd<f32>, prod_mon_slot: Arc<Mutex<Option<HeapProd<f32>>>>, mut prod_ui_out: HeapProd<f32>, in_rate: u32, running: Arc<AtomicBool>, shared: Arc<SharedParams>, meters: Arc<Meters>, err_in: Arc<AtomicBool>, wake_slot: Arc<std::sync::OnceLock<std::thread::Thread>>, mut pacing: Pacing, pad_rt: Option<Arc<PadRtState>>, pad_session: Option<(HeapCons<RtCommand>, HeapProd<Arc<Vec<f32>>>)>, err_out: Arc<AtomicBool>, err_mon: Arc<AtomicBool>, mon_drift: Arc<AtomicBool>) {
    let _ = wake_slot.set(std::thread::current());
    let mut guard = ProAudioThreadGuard::new();
    guard.ensure();
    let mut processor = Processor::new();
    let mut in_resampler = InputResampler::new(in_rate);
    let mut main_limiter = BrickwallLimiter::new();
    let mut monitor_limiter = BrickwallLimiter::new();
    let mut voice_in = [0.0f32; BLOCK];
    let mut voice_out = [0.0f32; BLOCK];
    let mut main_mix = [0.0f32; BLOCK];
    let mut monitor_mix = [0.0f32; BLOCK];
    let mut pad_bus = [0.0f32; BLOCK];
    let mut pad_renderer = match (pad_rt.clone(), pad_session) {
        (Some(rt), Some((cmd_cons, retire_prod))) => Some(PadRenderer::new(rt, cmd_cons, retire_prod)),
        _ => None,
    };
    let mut primed = false;
    let mut wait_blocks = 0usize;
    let mut next_tick = Instant::now() + Duration::from_millis(10);
    while running.load(Ordering::Relaxed) {
        if pacing == Pacing::Main && err_out.load(Ordering::Relaxed) {
            if prod_mon_slot.lock().map(|s| s.is_some()).unwrap_or(false) {
                pacing = Pacing::Monitor;
                mon_drift.store(false, Ordering::Relaxed);
            } else {
                pacing = Pacing::Timer;
                next_tick = Instant::now() + Duration::from_millis(10);
            }
        }
        if pacing == Pacing::Monitor && err_mon.load(Ordering::Relaxed) {
            pacing = Pacing::Timer;
            next_tick = Instant::now() + Duration::from_millis(10);
        }
        match pacing {
            Pacing::Main => {
                if prod_out.occupied_len() > MAIN_GATE {
                    std::thread::park_timeout(Duration::from_millis(1));
                    continue;
                }
            }
            Pacing::Monitor => {
                let mon_occupied = prod_mon_slot.lock().map(|s| s.as_ref().map(|p| p.occupied_len())).unwrap_or(None);
                match mon_occupied {
                    Some(occupied) if occupied > MON_GATE => {
                        std::thread::park_timeout(Duration::from_millis(1));
                        continue;
                    }
                    Some(_) => {}
                    None => {
                        let now = Instant::now();
                        if now < next_tick {
                            std::thread::park_timeout(next_tick - now);
                            continue;
                        }
                        next_tick = now + Duration::from_millis(10);
                    }
                }
            }
            Pacing::Timer => {
                let now = Instant::now();
                if now < next_tick {
                    std::thread::park_timeout(next_tick - now);
                    continue;
                }
                next_tick = now + Duration::from_millis(10);
            }
        }
        if !primed {
            if cons_in.occupied_len() >= 960 {
                primed = true;
            } else {
                wait_blocks += 1;
                if wait_blocks >= 5 {
                    primed = true;
                }
            }
        }
        if primed {
            if let Some(res) = &mut in_resampler {
                res.process(&mut cons_in, &mut voice_in, &meters, &err_in);
            } else {
                voice_in.fill(0.0);
                err_in.store(true, Ordering::Relaxed);
            }
        } else {
            voice_in.fill(0.0);
        }
        processor.process_block(&voice_in, &mut voice_out, &shared, &meters);
        if let Some(renderer) = pad_renderer.as_mut() {
            renderer.render_block(&mut pad_bus);
        } else {
            pad_bus.fill(0.0);
        }
        if shared.voice_muted() {
            voice_out.fill(0.0);
        }
        if shared.pad_muted() {
            pad_bus.fill(0.0);
        }
        let voice_monitor = shared.monitor_enabled.load(Ordering::Relaxed);
        let pad_monitor = pad_rt.as_ref().map(|c| c.pad_monitor()).unwrap_or(false);
        mix_output_buses(&voice_out, &pad_bus, voice_monitor, pad_monitor, &mut main_mix, &mut monitor_mix);
        let out_gain = db_to_linear(shared.output_gain_db());
        let mon_gain = db_to_linear(shared.monitor_gain_db());
        for s in main_mix.iter_mut() {
            *s *= out_gain;
        }
        for s in monitor_mix.iter_mut() {
            *s *= mon_gain;
        }
        main_limiter.process_block(&mut main_mix);
        let main_peak = main_mix.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        meters.output_peak.store(main_peak.to_bits(), Ordering::Relaxed);
        if !push_block(&mut prod_out, &main_mix) {
            meters.dropped_main_blocks.fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut mon_slot = prod_mon_slot.lock().unwrap();
            if let Some(prod_mon) = mon_slot.as_mut() {
                monitor_limiter.process_block(&mut monitor_mix);
                if !push_block(prod_mon, &monitor_mix) {
                    meters.dropped_monitor_blocks.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        let _ = push_block(&mut prod_ui_out, &main_mix);
    }
    guard.release();
}

fn drain_cons(cons: &mut Option<HeapCons<f32>>, buf: &mut Vec<f32>) {
    if let Some(c) = cons.as_mut() {
        let mut scratch = [0.0f32; 1024];
        loop {
            let n = c.pop_slice(&mut scratch);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&scratch[..n]);
        }
        if buf.len() > 8192 {
            let drop_n = buf.len() - 8192;
            buf.drain(..drop_n);
        }
    }
}

pub struct AudioEngine {
    shared: Arc<SharedParams>,
    meters: Arc<Meters>,
    streams: Vec<cpal::Stream>,
    dsp_handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    pub in_error: Arc<AtomicBool>,
    pub out_error: Arc<AtomicBool>,
    pub mon_error: Arc<AtomicBool>,
    pad_control: Option<Arc<PadControl>>,
    pub main_ok: bool,
    pub in_ok: bool,
    pub out_ok: bool,
    pub mon_ok: bool,
    pub ui_input_rate: u32,
    ui_in_cons: Option<HeapCons<f32>>,
    ui_out_cons: Option<HeapCons<f32>>,
    out_sink_cons: Option<HeapCons<f32>>,
    mon_stream: Option<cpal::Stream>,
    mon_prod_slot: Option<Arc<Mutex<Option<HeapProd<f32>>>>>,
    mon_drift: Arc<AtomicBool>,
    monitor_device_name: Option<String>,
    mon_blocked_same_ep: bool,
    excl_handle: Option<JoinHandle<()>>,
    excl_stop: Arc<AtomicBool>,
    ks_handle: Option<JoinHandle<()>>,
    ks_stop: Arc<AtomicBool>,
    pub main_output_mode: String,
    probe_prod: Option<HeapProd<f32>>,
    probe_cons: Option<HeapCons<f32>>,
    probe_cons_rx: Option<std::sync::mpsc::Receiver<(HeapCons<f32>, f32, u32, u32, bool)>>,
    pub probe_active_flag: Arc<AtomicBool>,
    pub probe_done_flag: Arc<AtomicBool>,
    pub probe_error_flag: Arc<AtomicBool>,
    pub probe_modulation_db: AtomicU32,
    pub probe_empty_frames: AtomicU32,
    pub probe_total_frames: AtomicU32,
    pub status: String,
    pub last_error: String,
}

impl AudioEngine {
    pub fn new(shared: Arc<SharedParams>, meters: Arc<Meters>) -> Self {
        Self {
            shared,
            meters,
            streams: Vec::new(),
            dsp_handle: None,
            running: Arc::new(AtomicBool::new(false)),
            in_error: Arc::new(AtomicBool::new(false)),
            out_error: Arc::new(AtomicBool::new(false)),
            mon_error: Arc::new(AtomicBool::new(false)),
            pad_control: None,
            main_ok: false,
            in_ok: false,
            out_ok: false,
            mon_ok: false,
            ui_input_rate: SAMPLE_RATE,
            ui_in_cons: None,
            ui_out_cons: None,
            out_sink_cons: None,
            mon_stream: None,
            mon_prod_slot: None,
            mon_drift: Arc::new(AtomicBool::new(true)),
            monitor_device_name: None,
            mon_blocked_same_ep: false,
            excl_handle: None,
            excl_stop: Arc::new(AtomicBool::new(false)),
            ks_handle: None,
            ks_stop: Arc::new(AtomicBool::new(false)),
            main_output_mode: String::from("—"),
            probe_prod: None,
            probe_cons: None,
            probe_cons_rx: None,
            probe_active_flag: Arc::new(AtomicBool::new(false)),
            probe_done_flag: Arc::new(AtomicBool::new(false)),
            probe_error_flag: Arc::new(AtomicBool::new(false)),
            probe_modulation_db: AtomicU32::new(0),
            probe_empty_frames: AtomicU32::new(0),
            probe_total_frames: AtomicU32::new(0),
            status: String::from("Движок остановлен"),
            last_error: String::new(),
        }
    }

    pub fn start(&mut self, input_name: Option<&str>, output_name: Option<&str>, monitor_name: Option<&str>) -> Result<String, String> {
        self.stop_inner();
        self.in_error.store(false, Ordering::Relaxed);
        self.out_error.store(false, Ordering::Relaxed);
        self.mon_error.store(false, Ordering::Relaxed);
        self.main_ok = false;
        self.in_ok = false;
        self.out_ok = false;
        self.mon_ok = false;
        self.main_output_mode = String::from("—");
        self.last_error = String::new();
        let mut errors: Vec<String> = Vec::new();
        let host = cpal::default_host();
        let wake_slot = Arc::new(std::sync::OnceLock::new());
        let main_dev = find_main_output_device(&host, output_name);
        let mon_dev = find_monitor_output_device(&host, monitor_name);
        let main_desc = match (&main_dev, output_name) {
            (Some(d), _) => d.to_string(),
            (None, Some(n)) => n.to_string(),
            (None, None) => String::from("не выбран"),
        };
        let same_ep = match (&main_dev, &mon_dev) {
            (Some(a), Some(b)) => same_endpoint(a, b),
            _ => false,
        };
        if !self.probe_active_flag.load(Ordering::Relaxed) && self.probe_cons.is_none() && self.probe_cons_rx.is_none() {
            let probe_rb = HeapRb::<f32>::new(PROBE_CAPACITY);
            let (probe_prod_new, probe_cons_new) = probe_rb.split();
            self.probe_prod = Some(probe_prod_new);
            self.probe_cons = Some(probe_cons_new);
        }
        let mut probe_take = self.probe_prod.take();
        let mut in_stream: Option<cpal::Stream> = None;
        let mut cons_in: Option<HeapCons<f32>> = None;
        let mut in_rate: u32 = SAMPLE_RATE;
        let mut in_desc = String::from("—");
        match find_input_device(&host, input_name) {
            Some(dev) => {
                in_desc = dev.to_string();
                let mut last_err = String::from("нет подходящих конфигураций устройства");
                for (cfg, fmt) in input_candidates(&dev) {
                    let in_rb = HeapRb::<f32>::new(IN_CAPACITY);
                    let (prod_in, cons_candidate) = in_rb.split();
                    let ui_rb = HeapRb::<f32>::new(UI_CAPACITY);
                    let (prod_ui_in, cons_ui_candidate) = ui_rb.split();
                    let built = match fmt {
                        SampleFormat::F32 => build_input_f32(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone(), wake_slot.clone(), self.meters.clone(), probe_take.take()),
                        SampleFormat::I16 => build_input_i16(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone(), wake_slot.clone(), self.meters.clone(), probe_take.take()),
                        _ => Err(String::from("неподдерживаемый формат")),
                    };
                    match built {
                        Ok(s) => {
                            in_stream = Some(s);
                            cons_in = Some(cons_candidate);
                            self.ui_in_cons = Some(cons_ui_candidate);
                            in_rate = cfg.sample_rate;
                            break;
                        }
                        Err(e) => { last_err = e; }
                    }
                }
                if in_stream.is_none() {
                    self.ui_in_cons = None;
                    self.probe_cons = None;
                    errors.push(format!("Вход «{in_desc}»: {last_err}"));
                }
            }
            None => errors.push(String::from("Вход: устройство не найдено")),
        }
        let mut out_stream: Option<cpal::Stream> = None;
        let mut prod_out: Option<HeapProd<f32>> = None;
        let mut out_rate: u32 = SAMPLE_RATE;
        let mut exclusive_played = false;
        let mut out_note = String::new();
        match main_dev {
            Some(dev) => {
                let dev_name = dev.to_string();
                let mut exclusive_done = false;
                if is_vbcable_input_device(&dev_name) {
                    let ks_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                    let (ks_prod, ks_cons) = ks_rb.split();
                    match ks::try_start(ks_cons, self.out_error.clone(), self.ks_stop.clone()) {
                        Ok((handle, rate, label)) => {
                            prod_out = Some(ks_prod);
                            out_rate = rate;
                            exclusive_played = true;
                            exclusive_done = true;
                            self.ks_handle = Some(handle);
                            self.main_output_mode = String::from("WDM-KS (без захвата Discord)");
                            out_note = format!(" · выход WDM-KS (без захвата Discord) ({label})");
                        }
                        Err(ks_reason) => {
                            let endpoint_id = dev.id().map(|d| d.id().to_string()).unwrap_or_default();
                            let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                            let (prod_candidate, cons_candidate) = out_rb.split();
                            match exclusive::try_start(&endpoint_id, &dev_name, cons_candidate, self.out_error.clone(), self.excl_stop.clone()) {
                                Ok((handle, rate, label)) => {
                                    prod_out = Some(prod_candidate);
                                    out_rate = rate;
                                    exclusive_played = true;
                                    exclusive_done = true;
                                    self.excl_handle = Some(handle);
                                    self.main_output_mode = String::from("Exclusive");
                                    out_note = format!(" · выход Exclusive ({label}); WDM-KS недоступен: {ks_reason}");
                                }
                                Err(reason) => {
                                    self.main_output_mode = String::from("Shared");
                                    out_note = format!(" · выход Shared; WDM-KS: {ks_reason}; Exclusive: {reason}");
                                }
                            }
                        }
                    }
                }
                if !exclusive_done {
                    let mut last_err = String::from("нет подходящих конфигураций устройства");
                    for (cfg, fmt) in output_candidates(&dev) {
                        let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                        let (prod_candidate, cons_candidate) = out_rb.split();
                        match build_output_by_fmt(&dev, cfg, fmt, cons_candidate, Arc::new(AtomicBool::new(false)), self.out_error.clone()) {
                            Ok(s) => {
                                out_stream = Some(s);
                                prod_out = Some(prod_candidate);
                                out_rate = cfg.sample_rate;
                                break;
                            }
                            Err(e) => { last_err = e; }
                        }
                    }
                    if out_stream.is_some() {
                        if self.main_output_mode == "—" {
                            self.main_output_mode = String::from("Shared");
                        }
                        if out_note.is_empty() {
                            out_note = String::from(" · выход Shared");
                        }
                    }
                    if out_stream.is_none() {
                        errors.push(format!("Выход в Discord (VB-CABLE) «{main_desc}»: {last_err}"));
                        let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                        let (p, c) = out_rb.split();
                        prod_out = Some(p);
                        self.out_sink_cons = Some(c);
                    }
                }
            }
            None => {
                errors.push(format!("Выход в Discord (VB-CABLE) «{main_desc}»: устройство не найдено или выход не выбран"));
                let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                let (p, c) = out_rb.split();
                prod_out = Some(p);
                self.out_sink_cons = Some(c);
            }
        }
        let monitor_wanted = self.shared.monitor_enabled.load(Ordering::Relaxed) || self.pad_control.as_ref().map(|c| c.pad_monitor()).unwrap_or(false);
        self.mon_blocked_same_ep = same_ep;
        self.monitor_device_name = monitor_name.map(|s| s.to_string());
        self.mon_drift.store(true, Ordering::Relaxed);
        let mon_prod_slot = Arc::new(Mutex::new(None::<HeapProd<f32>>));
        self.mon_prod_slot = Some(mon_prod_slot.clone());
        let mon_note = if same_ep {
            format!(" · прослушка отдельно невозможна: тот же endpoint «{main_desc}»")
        } else if !monitor_wanted {
            String::from(" · прослушка выключена")
        } else {
            match &mon_dev {
                Some(mdev) => format!(" · прослушка: {}", mdev),
                None => {
                    if monitor_name.is_some() {
                        errors.push(String::from("Прослушка: устройство не найдено"));
                    }
                    String::from(" · прослушка недоступна")
                }
            }
        };
        let monitor_initial = monitor_wanted && mon_dev.is_some() && !same_ep;
        let mut streams: Vec<cpal::Stream> = Vec::new();
        let mut failed_in = false;
        let mut failed_out = false;
        let mut played_in = false;
        let mut played_out = false;
        let played_mon = monitor_initial;
        if let Some(s) = out_stream {
            match s.play() {
                Ok(()) => { streams.push(s); played_out = true; }
                Err(e) => {
                    errors.push(format!("Выход в Discord (VB-CABLE) «{main_desc}»: поток запущен не был: {e}"));
                    failed_out = true;
                }
            }
        }
        if let Some(s) = in_stream {
            match s.play() {
                Ok(()) => { streams.push(s); played_in = true; }
                Err(e) => {
                    errors.push(format!("Вход «{in_desc}»: поток запущен не был: {e}"));
                    failed_in = true;
                }
            }
        }
        if exclusive_played {
            played_out = true;
        }
        self.main_ok = played_in && played_out;
        self.in_ok = played_in;
        self.out_ok = played_out;
        self.mon_ok = played_mon || same_ep;
        self.ui_input_rate = in_rate;
        if failed_in {
            let in_rb = HeapRb::<f32>::new(IN_CAPACITY);
            let (_p, c) = in_rb.split();
            cons_in = Some(c);
            self.ui_in_cons = None;
        }
        if failed_out {
            let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
            let (p, c) = out_rb.split();
            prod_out = Some(p);
            self.out_sink_cons = Some(c);
        }
        let cons_in = match cons_in {
            Some(c) => c,
            None => {
                let in_rb = HeapRb::<f32>::new(IN_CAPACITY);
                in_rb.split().1
            }
        };
        let prod_out = match prod_out {
            Some(p) => p,
            None => {
                let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                let (p, c) = out_rb.split();
                self.out_sink_cons = Some(c);
                p
            }
        };
        let ui_out_rb = HeapRb::<f32>::new(UI_CAPACITY);
        let (prod_ui_out, cons_ui_out) = ui_out_rb.split();
        self.ui_out_cons = Some(cons_ui_out);
        self.streams = streams;
        self.running.store(true, Ordering::Relaxed);
        let pacing = if played_out {
            Pacing::Main
        } else if played_mon {
            Pacing::Monitor
        } else {
            Pacing::Timer
        };
        if pacing == Pacing::Monitor {
            self.mon_drift.store(false, Ordering::Relaxed);
        }
        let pad_session = self.pad_control.as_ref().map(|control| control.attach());
        let pad_rt = self.pad_control.as_ref().map(|control| control.rt_state());
        let running = self.running.clone();
        let shared = self.shared.clone();
        let meters = self.meters.clone();
        let err_in = self.in_error.clone();
        let out_error = self.out_error.clone();
        let mon_error = self.mon_error.clone();
        let mon_drift = self.mon_drift.clone();
        let handle = std::thread::spawn(move || {
            dsp_loop(cons_in, prod_out, mon_prod_slot, prod_ui_out, in_rate, running, shared, meters, err_in, wake_slot.clone(), pacing, pad_rt, pad_session, out_error, mon_error, mon_drift);
        });
        self.dsp_handle = Some(handle);
        if monitor_wanted {
            self.open_monitor_stream();
        }
        self.last_error = errors.join("\n");
        let pace_note = if pacing == Pacing::Timer { " · выходной поток недоступен, таймерный fallback" } else { "" };
        let status = if errors.is_empty() {
            format!("Работает · вход {in_rate} Гц · выход {out_rate} Гц{out_note}{mon_note}{pace_note}")
        } else {
            format!("Работает с ошибками · ошибок: {} · вход {in_rate} Гц · выход {out_rate} Гц{out_note}{mon_note}{pace_note}", errors.len())
        };
        self.status = status.clone();
        Ok(status)
    }

    fn stop_inner(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        self.excl_stop.store(true, Ordering::Relaxed);
        self.ks_stop.store(true, Ordering::Relaxed);
        self.streams.clear();
        if let Some(h) = self.dsp_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.excl_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.ks_handle.take() {
            let _ = h.join();
        }
        self.excl_stop = Arc::new(AtomicBool::new(false));
        self.ks_stop = Arc::new(AtomicBool::new(false));
        if let Some(control) = &self.pad_control {
            control.detach();
        }
        self.ui_in_cons = None;
        self.ui_out_cons = None;
        self.out_sink_cons = None;
        self.mon_stream = None;
        if let Some(slot) = &self.mon_prod_slot {
            *slot.lock().unwrap() = None;
        }
        self.probe_prod = None;
        self.main_ok = false;
        self.in_ok = false;
        self.out_ok = false;
        self.mon_ok = false;
    }

    pub fn set_monitor_enabled(&mut self, enabled: bool) {
        if enabled {
            if self.mon_stream.is_none() {
                self.open_monitor_stream();
            }
        } else if let Some(stream) = self.mon_stream.take() {
            drop(stream);
            if let Some(slot) = &self.mon_prod_slot {
                *slot.lock().unwrap() = None;
            }
            self.mon_ok = false;
        }
    }

    fn open_monitor_stream(&mut self) {
        if self.mon_stream.is_some() || self.mon_blocked_same_ep {
            return;
        }
        let host = cpal::default_host();
        let Some(mdev) = find_monitor_output_device(&host, self.monitor_device_name.as_deref()) else {
            self.last_error = String::from("Прослушка: устройство не найдено");
            self.mon_ok = false;
            return;
        };
        let mut last_err = String::from("нет подходящих конфигураций устройства");
        for (cfg, fmt) in output_candidates(&mdev) {
            let mon_rb = HeapRb::<f32>::new(MON_CAPACITY);
            let (prod_candidate, cons_candidate) = mon_rb.split();
            match build_output_by_fmt(&mdev, cfg, fmt, cons_candidate, self.mon_drift.clone(), self.mon_error.clone()) {
                Ok(stream) => match stream.play() {
                    Ok(()) => {
                        if let Some(slot) = &self.mon_prod_slot {
                            *slot.lock().unwrap() = Some(prod_candidate);
                        }
                        self.mon_stream = Some(stream);
                        self.mon_ok = true;
                        return;
                    }
                    Err(e) => {
                        last_err = format!("поток запущен не был: {e}");
                    }
                },
                Err(e) => {
                    last_err = e;
                }
            }
        }
        self.last_error = format!("Прослушка: {last_err}");
        self.mon_ok = false;
    }

    pub fn set_pad_control(&mut self, control: Arc<PadControl>) {
        self.pad_control = Some(control);
    }

    pub fn drain_waveforms(&mut self, input: &mut Vec<f32>, output: &mut Vec<f32>) {
        drain_cons(&mut self.ui_in_cons, input);
        drain_cons(&mut self.ui_out_cons, output);
    }

    pub fn drain_sink(&mut self) {
        if let Some(c) = self.out_sink_cons.as_mut() {
            let mut scratch = [0.0f32; 512];
            while c.pop_slice(&mut scratch) > 0 {}
        }
    }
    pub fn probe_active(&self) -> bool {
        self.probe_active_flag.load(Ordering::Relaxed)
    }

    pub fn probe_done(&self) -> bool {
        self.probe_done_flag.load(Ordering::Relaxed)
    }

    pub fn probe_error(&self) -> bool {
        self.probe_error_flag.load(Ordering::Relaxed)
    }

    pub fn probe_modulation_db(&self) -> f32 {
        f32::from_bits(self.probe_modulation_db.load(Ordering::Relaxed))
    }

    pub fn probe_empty_frames(&self) -> u32 {
        self.probe_empty_frames.load(Ordering::Relaxed)
    }

    pub fn probe_total_frames(&self) -> u32 {
        self.probe_total_frames.load(Ordering::Relaxed)
    }

    pub fn poll_probe(&mut self) {
        if let Some(rx) = &self.probe_cons_rx {
            match rx.try_recv() {
                Ok((cons, modulation_db, empty_frames, total_frames, ok)) => {
                    self.probe_cons = Some(cons);
                    self.probe_cons_rx = None;
                    self.probe_modulation_db.store(modulation_db.to_bits(), Ordering::Relaxed);
                    self.probe_empty_frames.store(empty_frames, Ordering::Relaxed);
                    self.probe_total_frames.store(total_frames, Ordering::Relaxed);
                    self.probe_error_flag.store(!ok, Ordering::Relaxed);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.probe_cons_rx = None;
                }
                Err(_) => {}
            }
        }
    }

    pub fn start_probe(&mut self) {
        self.poll_probe();
        if self.probe_active_flag.swap(true, Ordering::Relaxed) {
            return;
        }
        self.probe_done_flag.store(false, Ordering::Relaxed);
        self.probe_error_flag.store(false, Ordering::Relaxed);
        self.probe_modulation_db.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.probe_empty_frames.store(0, Ordering::Relaxed);
        self.probe_total_frames.store(0, Ordering::Relaxed);
        let Some(mut cons) = self.probe_cons.take() else {
            self.probe_active_flag.store(false, Ordering::Relaxed);
            self.probe_error_flag.store(true, Ordering::Relaxed);
            self.probe_done_flag.store(true, Ordering::Relaxed);
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.probe_cons_rx = Some(rx);
        let active = self.probe_active_flag.clone();
        let done = self.probe_done_flag.clone();
        let error = self.probe_error_flag.clone();
        let rate = self.ui_input_rate.max(8000);
        std::thread::spawn(move || {
            use std::io::Write;
            let mut scratch = [0.0f32; 1024];
            while cons.pop_slice(&mut scratch) > 0 {}
            let target = (rate as usize) * 5;
            let mut buf: Vec<f32> = Vec::with_capacity(target);
            let started = Instant::now();
            while buf.len() < target {
                let n = cons.pop_slice(&mut scratch);
                if n > 0 {
                    let take = n.min(target - buf.len());
                    buf.extend_from_slice(&scratch[..take]);
                } else if started.elapsed() >= std::time::Duration::from_secs(5) {
                    break;
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
            buf.truncate(target);
            let frame_len = ((rate / 100).max(1)) as usize;
            let mut levels: Vec<f64> = Vec::new();
            let mut empty_frames = 0u32;
            for frame in buf.chunks(frame_len) {
                let mut power = 0.0f64;
                for &s in frame {
                    power += f64::from(s) * f64::from(s);
                }
                let rms_db = 10.0 * (power / frame.len().max(1) as f64).max(1.0e-12).log10();
                if rms_db < -90.0 {
                    empty_frames += 1;
                }
                levels.push(rms_db);
            }
            let total_frames = levels.len() as u32;
            let mut modulation_db = 0.0f64;
            if levels.len() >= 10 {
                let mean: f64 = levels.iter().sum::<f64>() / levels.len() as f64;
                let mut re = 0.0f64;
                let mut im = 0.0f64;
                for (k, &level) in levels.iter().enumerate() {
                    let angle = std::f64::consts::TAU * 2.0 * k as f64 / 100.0;
                    re += (level - mean) * angle.cos();
                    im -= (level - mean) * angle.sin();
                }
                modulation_db = 2.0 * re.hypot(im) / levels.len() as f64;
            }
            let mut ok = true;
            if let Some(dir) = crate::state::sounds_dir_path().parent().map(|p| p.to_path_buf()) {
                if std::fs::create_dir_all(&dir).is_ok() {
                    let path = dir.join("capture_probe.wav");
                    match std::fs::File::create(&path) {
                        Ok(file) => {
                            let mut writer = std::io::BufWriter::new(file);
                            let data_bytes = (buf.len() * 4) as u32;
                            let mut header = [0u8; 44];
                            header[0..4].copy_from_slice(b"RIFF");
                            header[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
                            header[8..12].copy_from_slice(b"WAVE");
                            header[12..16].copy_from_slice(b"fmt ");
                            header[16..20].copy_from_slice(&16u32.to_le_bytes());
                            header[20..22].copy_from_slice(&3u16.to_le_bytes());
                            header[22..24].copy_from_slice(&1u16.to_le_bytes());
                            header[24..28].copy_from_slice(&rate.to_le_bytes());
                            header[28..32].copy_from_slice(&(rate * 4).to_le_bytes());
                            header[32..34].copy_from_slice(&4u16.to_le_bytes());
                            header[34..36].copy_from_slice(&32u16.to_le_bytes());
                            header[36..40].copy_from_slice(b"data");
                            header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
                            if writer.write_all(&header).is_err() {
                                ok = false;
                            }
                            for &s in &buf {
                                if writer.write_all(&s.to_le_bytes()).is_err() {
                                    ok = false;
                                    break;
                                }
                            }
                            if writer.flush().is_err() {
                                ok = false;
                            }
                        }
                        Err(_) => {
                            ok = false;
                        }
                    }
                } else {
                    ok = false;
                }
            } else {
                ok = false;
            }
            let _ = tx.send((cons, modulation_db as f32, empty_frames, total_frames, ok));
            error.store(!ok, Ordering::Relaxed);
            active.store(false, Ordering::Relaxed);
            done.store(true, Ordering::Relaxed);
        });
    }

}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_ceiling_clamps_overshoot_and_handles_nan() {
        let ceiling = db_to_linear(DEVICE_CEILING_DB);
        assert!((ceiling - 0.9440609).abs() < 1.0e-6);
        assert!((ceiling_sample(2.0, ceiling) - ceiling).abs() < 1.0e-7);
        assert!((ceiling_sample(-2.0, ceiling) + ceiling).abs() < 1.0e-7);
        assert_eq!(ceiling_sample(f32::NAN, ceiling), 0.0);
        assert!((ceiling_sample(f32::INFINITY, ceiling) - ceiling).abs() < 1.0e-7);
        assert!((ceiling_sample(f32::NEG_INFINITY, ceiling) + ceiling).abs() < 1.0e-7);
        assert!((ceiling_sample(0.25, ceiling) - 0.25).abs() < 1.0e-7);
    }

    #[test]
    fn picks_cable_input_not_cable_output() {
        let outputs = vec![
            String::from("CABLE Output (VB-Audio Virtual Cable)"),
            String::from("CABLE Input (VB-Audio Virtual Cable)"),
        ];
        assert_eq!(pick_vbcable_input(&outputs), Some(String::from("CABLE Input (VB-Audio Virtual Cable)")));
        assert!(is_vbcable_input_device("CABLE Input"));
        assert!(!is_vbcable_input_device("CABLE Output (VB-Audio Virtual Cable)"));
    }

    #[test]
    fn drift_step_sign_and_bounds() {
        let mut rel = 1.0f64;
        let mut integral = 0.0f64;
        drift_step(&mut rel, &mut integral, 0.9, 0.5);
        assert!(rel < 1.0);
        let mut rel2 = 1.0f64;
        let mut integral2 = 0.0f64;
        drift_step(&mut rel2, &mut integral2, 0.1, 0.5);
        assert!(rel2 > 1.0);
        let mut rel3 = 1.0f64;
        let mut integral3 = 0.0f64;
        for _ in 0..100000 {
            drift_step(&mut rel3, &mut integral3, 1.0, 0.5);
        }
        assert!(rel3 >= 0.995 && rel3 <= 1.005);
    }
}
#[cfg(test)]
mod mix_bus_tests {
    use super::mix_output_buses;

    #[test]
    fn main_always_sums_and_monitor_gates_independently() {
        let voice = [0.2f32, 0.2, 0.2, 0.2];
        let pad = [0.3f32, 0.3, 0.3, 0.3];
        let cases: [(bool, bool, f32); 4] = [(true, true, 0.5), (true, false, 0.2), (false, true, 0.3), (false, false, 0.0)];
        for (voice_monitor, pad_monitor, expected_monitor) in cases {
            let mut main = [0.0f32; 4];
            let mut monitor = [0.0f32; 4];
            mix_output_buses(&voice, &pad, voice_monitor, pad_monitor, &mut main, &mut monitor);
            assert!(main.iter().all(|v| (*v - 0.5).abs() < 1.0e-6));
            assert!(monitor.iter().all(|v| (*v - expected_monitor).abs() < 1.0e-6));
        }
    }
}
