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
use std::sync::Arc;
use std::time::Instant;

const BLOCK: usize = 480;
const IN_CAPACITY: usize = RING_CAPACITY * 2;

const MON_CAPACITY: usize = RING_CAPACITY;
const UI_CAPACITY: usize = 8192;
pub const RING_CAPACITY: usize = 16384;
pub const TARGET_FILL: usize = 3840;
const PROBE_CAPACITY: usize = 524_288;
const DAW_BLOCK: usize = 480;
const STAGE_CAPACITY: usize = 16384;
const CALLBACK_CHUNK: usize = 4096;
const DEVICE_CEILING_DB: f32 = -0.5;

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
    fn collect_names(devices: impl Iterator<Item = cpal::Device>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in devices {
            let name = d.to_string();
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }
    let host = cpal::default_host();
    (host.input_devices().map(collect_names).unwrap_or_default(), host.output_devices().map(collect_names).unwrap_or_default())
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
    let mut def = cfg;
    def.buffer_size = cpal::BufferSize::Default;
    add_candidate(list, def, fmt);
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

#[derive(Default)]
pub struct FillController {
    filtered_error: f64,
}

impl FillController {
    pub fn reset(&mut self) {
        self.filtered_error = 0.0;
    }

    pub fn update(&mut self, occupied: usize) -> f64 {
        let error = occupied as f64 - TARGET_FILL as f64;
        self.filtered_error += 0.009950166250831893 * (error - self.filtered_error);
        let z = self.filtered_error;
        let deadband_error = z.signum() * (z.abs() - 64.0).max(0.0);
        let correction = (-4.0e-6 * deadband_error).clamp(-0.001, 0.001);
        1.0 + correction
    }

    pub fn update_ratio(&mut self, occupied: usize, nominal_ratio: f64) -> f64 {
        nominal_ratio * self.update(occupied)
    }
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

    unsafe impl Send for ProAudioThreadGuard {}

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
    out_pull: Vec<f32>,
    fill: FillController,
    nominal_ratio: f64,
}

impl InputResampler {
    fn new(in_rate: u32) -> Option<Self> {
        let ratio = f64::from(SAMPLE_RATE) / f64::from(in_rate.max(1));
        let params = low_latency_sinc();
        let resampler = Async::<f32>::new_sinc(ratio, 1.002, &params, BLOCK, 1, FixedAsync::Output).ok()?;
        let in_len = resampler.input_frames_max().max(512);
        let out_len = resampler.output_frames_max().max(BLOCK);
        Some(Self {
            resampler,
            in_buf: InterleavedOwned::new(0.0, 1, in_len),
            out_buf: InterleavedOwned::new(0.0, 1, out_len),
            staging: MonoRing::new(STAGE_CAPACITY),
            pull: vec![0.0; in_len],
            out_pull: vec![0.0; out_len],
            fill: FillController::default(),
            nominal_ratio: ratio,
        })
    }

    fn process(&mut self, src: &[f32], prod: &mut HeapProd<f32>, err: &Arc<AtomicBool>) {
        self.staging.push(src);
        loop {
            let need_first = self.resampler.input_frames_next().min(self.pull.len());
            if need_first == 0 || self.staging.len() < need_first {
                break;
            }
            let occupied = prod.occupied_len();
            let ratio = self.fill.update_ratio(occupied, self.nominal_ratio);
            if self.resampler.set_resample_ratio(ratio, true).is_err() {
                self.resampler.reset();
                self.fill.reset();
                err.store(true, Ordering::Relaxed);
                break;
            }
            let need = self.resampler.input_frames_next().min(self.pull.len());
            if need == 0 || self.staging.len() < need {
                break;
            }
            let got = self.staging.pop(&mut self.pull[..need]);
            if got == 0 {
                break;
            }
            self.in_buf.copy_from_slice_to_channel(0, 0, &self.pull[..got]);
            match self.resampler.process_into_buffer(&self.in_buf, &mut self.out_buf, None) {
                Ok((_, produced)) => {
                    let take = produced.min(self.out_pull.len());
                    self.out_buf.copy_from_channel_to_slice(0, 0, &mut self.out_pull[..take]);
                    if prod.push_slice(&self.out_pull[..take]) < take {
                        err.store(true, Ordering::Relaxed);
                        break;
                    }
                }
                Err(_) => {
                    self.resampler.reset();
                    self.fill.reset();
                    err.store(true, Ordering::Relaxed);
                    break;
                }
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
    fill: FillController,
    nominal_ratio: f64,
}

impl OutputResampler {
    fn new(out_rate: u32) -> Option<Self> {
        let ratio = f64::from(out_rate.max(1)) / f64::from(SAMPLE_RATE);
        let params = low_latency_sinc();
        let resampler = Async::<f32>::new_sinc(ratio, 1.002, &params, BLOCK, 1, FixedAsync::Output).ok()?;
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
            fill: FillController::default(),
            nominal_ratio: ratio,
        })
    }

    fn push48(&mut self, src: &[f32]) {
        self.staging.push(src);
    }

    fn can_produce(&mut self) -> bool {
        if !self.leftover.is_empty() {
            return true;
        }
        let need = self.resampler.input_frames_next().min(self.pull.len());
        self.staging.len() >= need
    }

    fn produce_one(&mut self, drift_on: &Arc<AtomicBool>, occupied: usize, err: &Arc<AtomicBool>) -> bool {
        let need_first = self.resampler.input_frames_next().min(self.pull.len());
        if need_first == 0 || self.staging.len() < need_first {
            return false;
        }
        if drift_on.load(Ordering::Relaxed) {
            let ratio = self.fill.update_ratio(occupied, self.nominal_ratio);
            if self.resampler.set_resample_ratio(ratio, true).is_err() {
                self.resampler.reset();
                self.fill.reset();
                err.store(true, Ordering::Relaxed);
                return false;
            }
        } else {
            let _ = self.resampler.set_resample_ratio(self.nominal_ratio, true);
            self.fill.reset();
        }
        let need = self.resampler.input_frames_next().min(self.pull.len());
        if need == 0 || self.staging.len() < need {
            return false;
        }
        let got = self.staging.pop(&mut self.pull[..need]);
        if got == 0 {
            return false;
        }
        self.in_buf.copy_from_slice_to_channel(0, 0, &self.pull[..got]);
        match self.resampler.process_into_buffer(&self.in_buf, &mut self.out_buf, None) {
            Ok((_, produced)) => {
                let take = produced.min(self.out_pull.len());
                self.out_buf.copy_from_channel_to_slice(0, 0, &mut self.out_pull[..take]);
                self.leftover.push(&self.out_pull[..take]);
                true
            }
            Err(_) => {
                self.resampler.reset();
                self.fill.reset();
                err.store(true, Ordering::Relaxed);
                false
            }
        }
    }

    fn fill_staged(&mut self, dst: &mut [f32], drift_on: &Arc<AtomicBool>, err: &Arc<AtomicBool>) -> usize {
        let mut filled = 0usize;
        while filled < dst.len() {
            if !self.leftover.is_empty() {
                filled += self.leftover.pop(&mut dst[filled..]);
                continue;
            }
            if !self.produce_one(drift_on, self.staging.len(), err) {
                break;
            }
        }
        filled
    }

    fn fill(&mut self, cons: &mut HeapCons<f32>, dst: &mut [f32], drift_on: &Arc<AtomicBool>, err: &Arc<AtomicBool>) {
        let mut filled = 0usize;
        while filled < dst.len() {
            if !self.leftover.is_empty() {
                filled += self.leftover.pop(&mut dst[filled..]);
                continue;
            }
            let occupied = cons.occupied_len();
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
            if !self.produce_one(drift_on, occupied, err) {
                break;
            }
        }
        let mut last = if filled > 0 { dst[filled - 1] } else { 0.0 };
        for slot in &mut dst[filled..] {
            last *= 0.92;
            *slot = last;
        }
    }

}

macro_rules! build_input {
    ($name:ident, $sample:ty, $conv:expr) => {
fn $name(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, meters: Arc<Meters>, mut probe_prod: Option<HeapProd<f32>>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let conv = $conv;
    let mut resampler = if cfg.sample_rate == SAMPLE_RATE {
        None
    } else {
        match InputResampler::new(cfg.sample_rate) {
            Some(r) => Some(r),
            None => return Err(String::from("не удалось создать ресемплер входа")),
        }
    };
    let mut guard = ProAudioThreadGuard::new();
    let err_data = err_flag.clone();
    let meters_data = meters.clone();
    dev.build_input_stream::<$sample, _, _>(cfg, move |data, _info| {
        guard.ensure();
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
                    sum += conv(sample);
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
            if let Some(res) = resampler.as_mut() {
                res.process(&scratch[..chunk], &mut prod, &err_data);
            } else if prod.push_slice(&scratch[..chunk]) < chunk {
                err_data.store(true, Ordering::Relaxed);
            }
            let _ = prod_ui.push_slice(&scratch[..chunk]);
            done += chunk;
        }
        meters_data.raw_input_peak.store(raw_peak.to_bits(), Ordering::Relaxed);
        let raw_rms_db = 10.0 * (raw_power / raw_count.max(1.0)).max(1.0e-12).log10();
        meters_data.raw_input_rms_db.store((raw_rms_db as f32).to_bits(), Ordering::Relaxed);
        meters_data.in_fill_samples.store(prod.occupied_len() as u32, Ordering::Relaxed);
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}
    };
}
build_input!(build_input_f32, f32, |s: f32| s);
build_input!(build_input_i16, i16, |s: i16| f32::from(s) / 32768.0);



macro_rules! build_output {
    ($name:ident, $sample:ty, $conv:expr) => {
fn $name(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, drift_on: Arc<AtomicBool>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut state = match OutputResampler::new(cfg.sample_rate) {
        Some(s) => s,
        None => return Err(String::from("не удалось создать ресемплер выхода")),
    };
    let mut tmp: Vec<f32> = vec![0.0; CALLBACK_CHUNK];
    let ceiling = db_to_linear(DEVICE_CEILING_DB);
    let err_data = err_flag.clone();
    let conv = $conv;
    dev.build_output_stream::<$sample, _, _>(cfg, move |data, _info| {
        let frames = data.len() / channels;
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(tmp.len());
            state.fill(&mut cons, &mut tmp[..chunk], &drift_on, &err_data);
            for i in 0..chunk {
                let v = conv(ceiling_sample(tmp[i], ceiling));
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
    };
}
build_output!(build_output_f32, f32, |v: f32| v);
build_output!(build_output_i16, i16, |v: f32| (v * 32767.0) as i16);



fn build_output_by_fmt(dev: &cpal::Device, cfg: StreamConfig, fmt: SampleFormat, cons: HeapCons<f32>, drift_on: Arc<AtomicBool>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    match fmt {
        SampleFormat::F32 => build_output_f32(dev, cfg, cons, drift_on, err_flag),
        SampleFormat::I16 => build_output_i16(dev, cfg, cons, drift_on, err_flag),
        _ => Err(format!("Неподдерживаемый формат вывода: {fmt:?}")),
    }
}

struct DawCore {
    processor: Processor,
    main_limiter: BrickwallLimiter,
    monitor_limiter: BrickwallLimiter,
    pad_renderer: Option<PadRenderer>,
    pad_rt: Option<Arc<PadRtState>>,
    out_resampler: OutputResampler,
    drift_on: Arc<AtomicBool>,
    last_sample: f32,
    load_ema: f64,
    voice_in: [f32; DAW_BLOCK],
    voice_out: [f32; DAW_BLOCK],
    main_mix: [f32; DAW_BLOCK],
    monitor_mix: [f32; DAW_BLOCK],
    pad_bus: [f32; DAW_BLOCK],
}

impl DawCore {
    fn new(out_rate: u32, pad_rt: Option<Arc<PadRtState>>, pad_session: Option<(HeapCons<RtCommand>, HeapProd<Arc<Vec<f32>>>)>) -> Option<Self> {
        let out_resampler = OutputResampler::new(out_rate)?;
        let pad_renderer = match (pad_rt.clone(), pad_session) {
            (Some(rt), Some((cmd_cons, retire_prod))) => Some(PadRenderer::new(rt, cmd_cons, retire_prod)),
            _ => None,
        };
        Some(Self {
            processor: Processor::new(),
            main_limiter: BrickwallLimiter::new(),
            monitor_limiter: BrickwallLimiter::new(),
            pad_renderer,
            pad_rt,
            out_resampler,
            drift_on: Arc::new(AtomicBool::new(true)),
            last_sample: 0.0,
            load_ema: 0.0,
            voice_in: [0.0; DAW_BLOCK],
            voice_out: [0.0; DAW_BLOCK],
            main_mix: [0.0; DAW_BLOCK],
            monitor_mix: [0.0; DAW_BLOCK],
            pad_bus: [0.0; DAW_BLOCK],
        })
    }

    fn produce_block(&mut self, cons_in: &mut HeapCons<f32>, prod_mon: &mut HeapProd<f32>, prod_ui: &mut HeapProd<f32>, shared: &SharedParams, meters: &Meters, monitor_routed: bool, main_gated_by_monitor: bool) {
        let t0 = Instant::now();
        let got = cons_in.pop_slice(&mut self.voice_in);
        if got < DAW_BLOCK {
            meters.voice_zero_samples.fetch_add((DAW_BLOCK - got) as u32, Ordering::Relaxed);
            let mut last = if got > 0 { self.voice_in[got - 1] } else { self.last_sample };
            for i in got..DAW_BLOCK {
                last *= 0.92;
                self.voice_in[i] = last;
            }
            self.last_sample = last;
        } else {
            self.last_sample = self.voice_in[DAW_BLOCK - 1];
        }
        meters.in_fill_samples.store(cons_in.occupied_len() as u32, Ordering::Relaxed);
        self.processor.process_block(&self.voice_in, &mut self.voice_out, shared, meters);
        if let Some(renderer) = self.pad_renderer.as_mut() {
            renderer.render_block(&mut self.pad_bus);
        } else {
            self.pad_bus.fill(0.0);
        }
        let voice_monitor = shared.monitor_enabled.load(Ordering::Relaxed);
        let pad_monitor = self.pad_rt.as_ref().map(|c| c.pad_monitor()).unwrap_or(false);
        mix_output_buses(&self.voice_out, &self.pad_bus, voice_monitor, pad_monitor, &mut self.main_mix, &mut self.monitor_mix);
        if shared.voice_muted() {
            self.main_mix.fill(0.0);
        } else {
            let og = db_to_linear(shared.output_gain_db());
            if (og - 1.0).abs() > 0.001 {
                for s in self.main_mix.iter_mut() {
                    *s *= og;
                }
            }
        }
        let mg = db_to_linear(shared.monitor_gain_db());
        if (mg - 1.0).abs() > 0.001 {
            for s in self.monitor_mix.iter_mut() {
                *s *= mg;
            }
        }
        self.main_limiter.process_block(&mut self.main_mix);
        if main_gated_by_monitor && !voice_monitor {
            self.main_mix.fill(0.0);
        }
        let main_peak = self.main_mix.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        meters.output_peak.store(main_peak.to_bits(), Ordering::Relaxed);
        if monitor_routed && (voice_monitor || pad_monitor) {
            self.monitor_limiter.process_block(&mut self.monitor_mix);
            if !push_block(prod_mon, &self.monitor_mix) {
                meters.dropped_monitor_blocks.fetch_add(1, Ordering::Relaxed);
            }
        }
        let _ = push_block(prod_ui, &self.main_mix);
        self.out_resampler.push48(&self.main_mix);
        let elapsed_us = t0.elapsed().as_micros() as f64;
        let pct = (elapsed_us / 100.0).clamp(0.0, 100.0);
        self.load_ema = self.load_ema * 0.9 + pct * 0.1;
        meters.dsp_load_permille.store((self.load_ema * 10.0) as u32, Ordering::Relaxed);
    }
}

macro_rules! build_main_output {
    ($name:ident, $sample:ty, $conv:expr) => {
fn $name(dev: &cpal::Device, cfg: StreamConfig, mut cons_in: HeapCons<f32>, mut prod_mon: HeapProd<f32>, mut prod_ui: HeapProd<f32>, shared: Arc<SharedParams>, meters: Arc<Meters>, err_flag: Arc<AtomicBool>, monitor_routed: bool, main_gated_by_monitor: bool, mut core: DawCore) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut guard = ProAudioThreadGuard::new();
    let ceiling = db_to_linear(DEVICE_CEILING_DB);
    let err_data = err_flag.clone();
    let conv = $conv;
    let mut tmp = [0.0f32; DAW_BLOCK];
    let mut last_v = 0.0f32;
    dev.build_output_stream::<$sample, _, _>(cfg, move |data, _info| {
        guard.ensure();
        let frames = data.len() / channels;
        let mut filled = 0usize;
        while filled < frames {
            if !core.out_resampler.can_produce() {
                core.produce_block(&mut cons_in, &mut prod_mon, &mut prod_ui, &shared, &meters, monitor_routed, main_gated_by_monitor);
            }
            let want = (frames - filled).min(tmp.len());
            let n = core.out_resampler.fill_staged(&mut tmp[..want], &core.drift_on, &err_data);
            if n == 0 {
                break;
            }
            for i in 0..n {
                let v = ceiling_sample(tmp[i], ceiling);
                last_v = v;
                let v = conv(v);
                let idx = (filled + i) * channels;
                for c in 0..channels {
                    data[idx + c] = v;
                }
            }
            filled += n;
        }
        for i in filled..frames {
            let idx = i * channels;
            for c in 0..channels {
                last_v *= 0.92;
                data[idx + c] = conv(last_v);
            }
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}
    };
}
build_main_output!(build_main_output_f32, f32, |v: f32| v);
build_main_output!(build_main_output_i16, i16, |v: f32| (v * 32767.0) as i16);



fn build_main_output_by_fmt(dev: &cpal::Device, cfg: StreamConfig, fmt: SampleFormat, cons_in: HeapCons<f32>, prod_mon: HeapProd<f32>, prod_ui: HeapProd<f32>, shared: Arc<SharedParams>, meters: Arc<Meters>, err_flag: Arc<AtomicBool>, monitor_routed: bool, main_gated_by_monitor: bool, core: DawCore) -> Result<cpal::Stream, String> {
    match fmt {
        SampleFormat::F32 => build_main_output_f32(dev, cfg, cons_in, prod_mon, prod_ui, shared, meters, err_flag, monitor_routed, main_gated_by_monitor, core),
        SampleFormat::I16 => build_main_output_i16(dev, cfg, cons_in, prod_mon, prod_ui, shared, meters, err_flag, monitor_routed, main_gated_by_monitor, core),
        _ => Err(format!("Неподдерживаемый формат вывода: {fmt:?}")),
    }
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
    mon_sink_cons: Option<HeapCons<f32>>,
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
            mon_sink_cons: None,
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
        self.last_error = String::new();
        let mut errors: Vec<String> = Vec::new();
        let host = cpal::default_host();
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
                        SampleFormat::F32 => build_input_f32(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone(), self.meters.clone(), probe_take.take()),
                        SampleFormat::I16 => build_input_i16(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone(), self.meters.clone(), probe_take.take()),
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
                        Err(e) => {
                            last_err = e;
                        }
                    }
                }
                if in_stream.is_none() {
                    self.probe_cons = None;
                    self.ui_in_cons = None;
                    errors.push(format!("Вход «{in_desc}»: {last_err}"));
                }
            }
            None => errors.push(String::from("Вход: устройство не найдено")),
        }
        let monitor_wanted = self.shared.monitor_enabled.load(Ordering::Relaxed)
            || self.pad_control.as_ref().map(|c| c.pad_monitor()).unwrap_or(false);
        let mon_drift = Arc::new(AtomicBool::new(true));
        let mut mon_stream: Option<cpal::Stream> = None;
        let mut prod_mon: Option<HeapProd<f32>> = None;
        let mut mon_note = String::new();
        if same_ep {
            mon_note = format!(" · прослушка отдельно невозможна: тот же endpoint «{main_desc}»");
        } else if !monitor_wanted {
            mon_note = String::from(" · прослушка выключена");
        } else {
            match mon_dev {
                Some(mdev) => {
                    let mdesc = mdev.to_string();
                    let mut last_err = String::from("нет подходящих конфигураций устройства");
                    for (cfg, fmt) in output_candidates(&mdev) {
                        let mon_rb = HeapRb::<f32>::new(MON_CAPACITY);
                        let (prod_candidate, cons_candidate) = mon_rb.split();
                        match build_output_by_fmt(&mdev, cfg, fmt, cons_candidate, mon_drift.clone(), self.mon_error.clone()) {
                            Ok(s) => {
                                mon_stream = Some(s);
                                prod_mon = Some(prod_candidate);
                                mon_note = format!(" · прослушка: {mdesc}");
                                break;
                            }
                            Err(e) => {
                                last_err = e;
                            }
                        }
                    }
                    if mon_stream.is_none() {
                        errors.push(format!("Прослушка «{mdesc}»: {last_err}"));
                        mon_note = String::from(" · прослушка недоступна");
                    }
                }
                None => {
                    if monitor_name.is_some() {
                        errors.push(String::from("Прослушка: устройство не найдено"));
                    }
                    mon_note = String::from(" · прослушка недоступна");
                }
            }
        }
        let cons_in = match cons_in {
            Some(c) => c,
            None => {
                let in_rb = HeapRb::<f32>::new(IN_CAPACITY);
                in_rb.split().1
            }
        };
        let prod_mon = match prod_mon {
            Some(p) => p,
            None => {
                let mon_rb = HeapRb::<f32>::new(MON_CAPACITY);
                let (p, c) = mon_rb.split();
                self.mon_sink_cons = Some(c);
                p
            }
        };
        let mut streams: Vec<cpal::Stream> = Vec::new();
        let mut played_in = false;
        let mut played_out = false;
        let mut played_mon = false;
        if let Some(s) = mon_stream {
            match s.play() {
                Ok(()) => {
                    streams.push(s);
                    played_mon = true;
                }
                Err(e) => {
                    errors.push(format!("Прослушка: поток запущен не был: {e}"));
                }
            }
        }
        let ui_out_rb = HeapRb::<f32>::new(UI_CAPACITY);
        let (prod_ui_out, cons_ui_out) = ui_out_rb.split();
        self.ui_out_cons = Some(cons_ui_out);
        let mut cons_in_slot: Option<HeapCons<f32>> = Some(cons_in);
        let mut prod_mon_slot: Option<HeapProd<f32>> = Some(prod_mon);
        let mut prod_ui_slot: Option<HeapProd<f32>> = Some(prod_ui_out);
        let mut out_stream: Option<cpal::Stream> = None;
        let mut out_rate: u32 = SAMPLE_RATE;
        match main_dev {
            Some(dev) => {
                let mut last_err = String::from("нет подходящих конфигураций устройства");
                for (cfg, fmt) in output_candidates(&dev) {
                    if cons_in_slot.is_none() || prod_mon_slot.is_none() || prod_ui_slot.is_none() {
                        break;
                    }
                    let cand_rate = cfg.sample_rate;
                    let core = match DawCore::new(cand_rate, self.pad_control.as_ref().map(|c| c.rt_state()), self.pad_control.as_ref().map(|c| c.attach())) {
                        Some(c) => c,
                        None => {
                            last_err = String::from("не удалось создать DAW-ядро");
                            continue;
                        }
                    };
                    let cons_try = cons_in_slot.take().unwrap();
                    let mon_try = prod_mon_slot.take().unwrap();
                    let ui_try = prod_ui_slot.take().unwrap();
                    match build_main_output_by_fmt(&dev, cfg, fmt, cons_try, mon_try, ui_try, self.shared.clone(), self.meters.clone(), self.out_error.clone(), played_mon, same_ep, core) {
                        Ok(s) => {
                            out_stream = Some(s);
                            out_rate = cand_rate;
                            break;
                        }
                        Err(e) => {
                            last_err = e;
                            break;
                        }
                    }
                }
                if out_stream.is_none() {
                    errors.push(format!("Выход в Discord (VB-CABLE) «{main_desc}»: {last_err}"));
                }
            }
            None => {
                errors.push(format!("Выход в Discord (VB-CABLE) «{main_desc}»: устройство не найдено или выход не выбран"));
            }
        }
        if let Some(s) = out_stream {
            match s.play() {
                Ok(()) => {
                    streams.push(s);
                    played_out = true;
                }
                Err(e) => {
                    errors.push(format!("Выход в Discord (VB-CABLE) «{main_desc}»: поток запущен не был: {e}"));
                }
            }
        }
        if let Some(s) = in_stream {
            match s.play() {
                Ok(()) => {
                    streams.push(s);
                    played_in = true;
                }
                Err(e) => {
                    errors.push(format!("Вход «{in_desc}»: поток запущен не был: {e}"));
                }
            }
        }
        self.main_ok = played_in && played_out;
        self.in_ok = played_in;
        self.out_ok = played_out;
        self.mon_ok = played_mon || same_ep;
        self.ui_input_rate = in_rate;
        if !played_in {
            self.ui_in_cons = None;
        }
        if !played_out {
            self.ui_out_cons = None;
        }
        self.streams = streams;
        self.last_error = errors.join("\n");
        let status = if errors.is_empty() {
            format!("DAW · вход {in_rate} Гц · выход {out_rate} Гц · квант 480{mon_note}")
        } else {
            format!("Работает с ошибками · ошибок: {} · вход {in_rate} Гц · выход {out_rate} Гц{mon_note}", errors.len())
        };
        self.status = status.clone();
        Ok(status)
    }

    fn stop_inner(&mut self) {
        self.probe_prod = None;
        self.streams.clear();
        if let Some(control) = &self.pad_control {
            control.detach();
        }
        self.ui_in_cons = None;
        self.ui_out_cons = None;
        self.out_sink_cons = None;
        self.mon_sink_cons = None;
        self.main_ok = false;
        self.in_ok = false;
        self.out_ok = false;
        self.mon_ok = false;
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
        if let Some(c) = self.mon_sink_cons.as_mut() {
            let mut scratch = [0.0f32; 512];
            while c.pop_slice(&mut scratch) > 0 {}
        }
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
    fn fill_controller_rejects_two_hz_jitter() {
        let mut controller = FillController::default();
        let mut ratio = 1.0f64;
        for k in 0..2000 {
            let time = k as f64 * 0.010;
            let jitter = 480.0 * (std::f64::consts::TAU * 2.0 * time).sin();
            let occupied = (TARGET_FILL as f64 + jitter).round() as usize;
            ratio = controller.update(occupied);
            if k > 700 {
                assert_eq!(ratio, 1.0);
            }
        }
        assert_eq!(ratio, 1.0);
    }

    #[test]
    fn excessive_fill_reduces_ratio() {
        let mut controller = FillController::default();
        let mut ratio = 1.0;
        for _ in 0..1000 {
            ratio = controller.update(TARGET_FILL + 300);
        }
        assert!(ratio < 1.0);
        assert!(ratio >= 0.999);
    }

    #[test]
    fn insufficient_fill_increases_ratio() {
        let mut controller = FillController::default();
        let mut ratio = 1.0;
        for _ in 0..1000 {
            ratio = controller.update(TARGET_FILL - 300);
        }
        assert!(ratio > 1.0);
        assert!(ratio <= 1.001);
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
