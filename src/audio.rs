use crate::dsp::Processor;
use crate::state::{Meters, SharedParams, SAMPLE_RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::audioadapter::{Adapter, AdapterMut};
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

const IN_CAPACITY: usize = 4800;
const OUT_CAPACITY: usize = 9600;
const UI_CAPACITY: usize = 8192;
const TARGET_FILL: f32 = 0.5;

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

fn find_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(want) = name {
        if let Ok(devices) = host.input_devices() {
            for d in devices {
                if d.to_string() == want {
                    return Some(d);
                }
            }
        }
    }
    host.default_input_device()
}

fn find_output_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(want) = name {
        if let Ok(devices) = host.output_devices() {
            for d in devices {
                if d.to_string() == want {
                    return Some(d);
                }
            }
        }
    }
    host.default_output_device()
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

struct PriorityHandle(Option<audio_thread_priority::RtPriorityHandle>);

unsafe impl Send for PriorityHandle {}

impl PriorityHandle {
    fn ensure(&mut self) {
        if self.0.is_none() {
            self.0 = audio_thread_priority::promote_current_thread_to_real_time(480, 48000).ok();
        }
    }
}

struct OutRubato {
    resampler: Async<f32>,
    in_buf: InterleavedOwned<f32>,
    out_buf: InterleavedOwned<f32>,
    leftover: Vec<f32>,
    pos: usize,
    pending_in: Vec<f32>,
}

fn make_out_rubato(out_rate: u32) -> Option<OutRubato> {
    if out_rate == SAMPLE_RATE {
        return None;
    }
    let ratio = f64::from(out_rate) / f64::from(SAMPLE_RATE);
    let params = low_latency_sinc();
    let resampler = Async::<f32>::new_sinc(ratio, 1.01, &params, 480, 1, FixedAsync::Output).ok()?;
    let in_frames = resampler.input_frames_next();
    let out_frames = resampler.output_frames_max();
    Some(OutRubato {
        resampler,
        in_buf: InterleavedOwned::new(0.0, 1, in_frames),
        out_buf: InterleavedOwned::new(0.0, 1, out_frames),
        leftover: Vec::with_capacity(1024),
        pos: 0,
        pending_in: Vec::with_capacity(2048),
    })
}

struct OutState {
    rub: Option<OutRubato>,
    scratch: Vec<f32>,
    last: f32,
    promo: PriorityHandle,
}

impl OutState {
    fn new(out_rate: u32) -> Self {
        Self {
            rub: make_out_rubato(out_rate),
            scratch: vec![0.0f32; 1024],
            last: 0.0,
            promo: PriorityHandle(None),
        }
    }

    fn ensure_promo(&mut self) {
        if self.promo.0.is_none() {
            self.promo.0 = audio_thread_priority::promote_current_thread_to_real_time(480, 48000).ok();
        }
    }

    fn fill_mono(&mut self, cons: &mut HeapCons<f32>, out: &mut [f32]) {
        let mut filled = 0usize;
        while filled < out.len() {
            if let Some(rub) = &mut self.rub {
                if rub.pos < rub.leftover.len() {
                    let take = (rub.leftover.len() - rub.pos).min(out.len() - filled);
                    out[filled..filled + take].copy_from_slice(&rub.leftover[rub.pos..rub.pos + take]);
                    rub.pos += take;
                    filled += take;
                    continue;
                }
                let mut attempts = 0usize;
                while rub.pending_in.len() < rub.resampler.input_frames_next() && attempts < 4 {
                    attempts += 1;
                    let n = cons.pop_slice(&mut self.scratch);
                    if n == 0 {
                        break;
                    }
                    rub.pending_in.extend_from_slice(&self.scratch[..n]);
                }
                if rub.pending_in.len() < rub.resampler.input_frames_next() {
                    break;
                }
                let need_in = rub.resampler.input_frames_next();
                rub.in_buf.copy_from_slice_to_channel(0, 0, &rub.pending_in[..need_in]);
                rub.pending_in.drain(..need_in);
                match rub.resampler.process_into_buffer(&rub.in_buf, &mut rub.out_buf, None) {
                    Ok((_, produced)) => {
                        if produced == 0 {
                            break;
                        }
                        let mut tmp = [0.0f32; 1024];
                        rub.out_buf.copy_from_channel_to_slice(0, 0, &mut tmp);
                        rub.leftover.clear();
                        rub.leftover.extend_from_slice(&tmp[..produced.min(1024)]);
                        rub.pos = 0;
                    }
                    Err(_) => break,
                }
            } else {
                let n = cons.pop_slice(&mut out[filled..]);
                if n == 0 {
                    break;
                }
                filled += n;
            }
        }
        if filled > 0 {
            self.last = out[filled - 1];
        }
        while filled < out.len() {
            self.last *= 0.95;
            out[filled] = self.last;
            filled += 1;
        }
    }
}

fn build_input_f32(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, wake: Arc<std::sync::OnceLock<std::thread::Thread>>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut promo = PriorityHandle(None);
    dev.build_input_stream::<f32, _, _>(cfg, move |data, _info| {
        promo.ensure();
        let frames = data.len() / channels;
        let mut scratch = [0.0f32; 256];
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(256);
            for i in 0..chunk {
                let base = (done + i) * channels;
                let mut sum = 0.0f32;
                for c in 0..channels {
                    sum += data[base + c];
                }
                scratch[i] = sum / (channels as f32);
            }
            let _ = prod.push_slice(&scratch[..chunk]);
            let _ = prod_ui.push_slice(&scratch[..chunk]);
            done += chunk;
        }
        if let Some(thread) = wake.get() {
            thread.unpark();
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_input_i16(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, wake: Arc<std::sync::OnceLock<std::thread::Thread>>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut promo = PriorityHandle(None);
    dev.build_input_stream::<i16, _, _>(cfg, move |data, _info| {
        promo.ensure();
        let frames = data.len() / channels;
        let mut scratch = [0.0f32; 256];
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(256);
            for i in 0..chunk {
                let base = (done + i) * channels;
                let mut sum = 0.0f32;
                for c in 0..channels {
                    sum += f32::from(data[base + c]) / 32768.0;
                }
                scratch[i] = sum / (channels as f32);
            }
            let _ = prod.push_slice(&scratch[..chunk]);
            let _ = prod_ui.push_slice(&scratch[..chunk]);
            done += chunk;
        }
        if let Some(thread) = wake.get() {
            thread.unpark();
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_f32(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, monitor: Option<Arc<SharedParams>>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut state = OutState::new(cfg.sample_rate);
    let mut tmp: Vec<f32> = Vec::with_capacity(1024);
    dev.build_output_stream::<f32, _, _>(cfg, move |data, _info| {
        state.ensure_promo();
        if let Some(sh) = &monitor {
            if !sh.monitor_enabled.load(Ordering::Relaxed) {
                let mut scratch = [0.0f32; 512];
                while cons.pop_slice(&mut scratch) > 0 {}
                data.fill(0.0);
                return;
            }
        }
        let frames = data.len() / channels;
        tmp.clear();
        tmp.resize(frames, 0.0);
        state.fill_mono(&mut cons, &mut tmp);
        for f in 0..frames {
            let idx = f * channels;
            for c in 0..channels {
                data[idx + c] = tmp[f];
            }
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_i16(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, monitor: Option<Arc<SharedParams>>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut state = OutState::new(cfg.sample_rate);
    let mut tmp: Vec<f32> = Vec::with_capacity(1024);
    dev.build_output_stream::<i16, _, _>(cfg, move |data, _info| {
        state.ensure_promo();
        if let Some(sh) = &monitor {
            if !sh.monitor_enabled.load(Ordering::Relaxed) {
                let mut scratch = [0.0f32; 512];
                while cons.pop_slice(&mut scratch) > 0 {}
                data.fill(0);
                return;
            }
        }
        let frames = data.len() / channels;
        tmp.clear();
        tmp.resize(frames, 0.0);
        state.fill_mono(&mut cons, &mut tmp);
        for f in 0..frames {
            let v = (tmp[f].clamp(-1.0, 1.0) * 32767.0) as i16;
            let idx = f * channels;
            for c in 0..channels {
                data[idx + c] = v;
            }
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_by_fmt(dev: &cpal::Device, cfg: StreamConfig, fmt: SampleFormat, cons: HeapCons<f32>, monitor: Option<Arc<SharedParams>>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    match fmt {
        SampleFormat::F32 => build_output_f32(dev, cfg, cons, monitor, err_flag),
        SampleFormat::I16 => build_output_i16(dev, cfg, cons, monitor, err_flag),
        _ => Err(format!("Неподдерживаемый формат вывода: {fmt:?}")),
    }
}

fn dsp_loop(mut cons_in: HeapCons<f32>, mut prod_out: HeapProd<f32>, mut prod_mon: HeapProd<f32>, mut prod_ui_out: HeapProd<f32>, in_rate: u32, running: Arc<AtomicBool>, shared: Arc<SharedParams>, meters: Arc<Meters>, err_in: Arc<AtomicBool>, err_out: Arc<AtomicBool>, err_mon: Arc<AtomicBool>, wake_slot: Arc<std::sync::OnceLock<std::thread::Thread>>) {
    let _ = wake_slot.set(std::thread::current());
    let mut promo = audio_thread_priority::promote_current_thread_to_real_time(480, 48000).ok();
    let mut processor = Processor::new();
    let in_ratio = 48000.0f64 / f64::from(in_rate.max(1));
    let sinc_params = low_latency_sinc();
    let mut in_resampler = Async::<f32>::new_sinc(in_ratio, 1.01, &sinc_params, 480, 1, FixedAsync::Input).ok();
    let mut res_in_buf = in_resampler.as_ref().map(|r| InterleavedOwned::<f32>::new(0.0, 1, r.input_frames_next()));
    let mut res_out_buf = in_resampler.as_ref().map(|r| InterleavedOwned::<f32>::new(0.0, 1, r.output_frames_max()));
    let mut staging: Vec<f32> = Vec::with_capacity(8192);
    let mut raw_buf = vec![0.0f32; 4096];
    let mut resampled: Vec<f32> = Vec::with_capacity(4096);
    let mut processed: Vec<f32> = Vec::with_capacity(4096);
    let mut settled: usize = 0;
    let mut pi_integral = 0.0f64;
    let mut ratio_rel = 1.0f64;
    while running.load(Ordering::Relaxed) {
        let occupied = cons_in.occupied_len();
        if occupied < 96 {
            std::thread::park_timeout(Duration::from_millis(5));
            continue;
        }
        let capacity = cons_in.capacity().get().max(1) as f32;
        let fill_in = occupied as f32 / capacity;
        let out_capacity = prod_out.capacity().get().max(1) as f32;
        let fill_out = prod_out.occupied_len() as f32 / out_capacity;
        let n = cons_in.pop_slice(&mut raw_buf);
        if n == 0 {
            std::thread::park_timeout(Duration::from_millis(5));
            continue;
        }
        staging.extend_from_slice(&raw_buf[..n]);
        resampled.clear();
        if let Some(res) = &mut in_resampler {
            let err = f64::from((fill_in - TARGET_FILL) + (fill_out - TARGET_FILL));
            pi_integral = (pi_integral + err * 0.0002).clamp(-0.004, 0.004);
            let desired = (1.0 - (err * 0.004 + pi_integral)).clamp(0.995, 1.005);
            ratio_rel += (desired - ratio_rel).clamp(-0.0001, 0.0001);
            let _ = res.set_resample_ratio_relative(ratio_rel, false);
            if let (Some(ib), Some(ob)) = (&mut res_in_buf, &mut res_out_buf) {
                while staging.len() >= res.input_frames_next() {
                    let need = res.input_frames_next();
                    ib.copy_from_slice_to_channel(0, 0, &staging[..need]);
                    staging.drain(..need);
                    match res.process_into_buffer(ib, ob, None) {
                        Ok((_, produced)) => {
                            let mut tmp = [0.0f32; 2048];
                            ob.copy_from_channel_to_slice(0, 0, &mut tmp);
                            resampled.extend_from_slice(&tmp[..produced.min(2048)]);
                        }
                        Err(_) => break,
                    }
                }
            }
        } else {
            resampled.extend_from_slice(&staging);
            staging.clear();
        }
        processed.clear();
        processor.process_block(&resampled, &mut processed, &shared, &meters);
        let vacant = prod_out.vacant_len();
        if processed.len() > vacant {
            let excess = processed.len() - vacant;
            let _ = prod_out.push_slice(&processed[excess..]);
        } else {
            let _ = prod_out.push_slice(&processed);
        }
        if shared.monitor_enabled.load(Ordering::Relaxed) {
            let _ = prod_mon.push_slice(&processed);
        }
        let _ = prod_ui_out.push_slice(&processed);
        settled += processed.len();
        if settled <= IN_CAPACITY {
            err_in.store(false, Ordering::Relaxed);
            err_out.store(false, Ordering::Relaxed);
            err_mon.store(false, Ordering::Relaxed);
        }
    }
    if let Some(handle) = promo.take() {
        let _ = audio_thread_priority::demote_current_thread_from_real_time(handle);
    }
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
    pub main_ok: bool,
    ui_in_cons: Option<HeapCons<f32>>,
    ui_out_cons: Option<HeapCons<f32>>,
    out_sink_cons: Option<HeapCons<f32>>,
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
            main_ok: false,
            ui_in_cons: None,
            ui_out_cons: None,
            out_sink_cons: None,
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
        self.last_error = String::new();
        let mut errors: Vec<String> = Vec::new();
        let host = cpal::default_host();
        let wake_slot = Arc::new(std::sync::OnceLock::new());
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
                        SampleFormat::F32 => build_input_f32(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone(), wake_slot.clone()),
                        SampleFormat::I16 => build_input_i16(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone(), wake_slot.clone()),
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
                    errors.push(format!("Вход «{in_desc}»: {last_err}"));
                }
            }
            None => errors.push(String::from("Вход: устройство не найдено")),
        }
        let mut out_stream: Option<cpal::Stream> = None;
        let mut prod_out: Option<HeapProd<f32>> = None;
        let mut out_rate: u32 = SAMPLE_RATE;
        let mut out_desc = String::from("—");
        let mut main_dev_id: Option<String> = None;
        let mut mon_pre_id: Option<String> = None;
        let mut mon_pre_desc = String::new();
        if let Some(mname) = monitor_name {
            if let Some(mdev) = find_output_device(&host, Some(mname)) {
                mon_pre_id = mdev.id().ok().map(|i| format!("{i:?}"));
                mon_pre_desc = mdev.to_string();
            }
        }
        match find_output_device(&host, output_name) {
            Some(dev) => {
                out_desc = dev.to_string();
                main_dev_id = dev.id().ok().map(|i| format!("{i:?}"));
                let same_pre = match (&main_dev_id, &mon_pre_id) {
                    (Some(a), Some(b)) => a == b,
                    _ => !mon_pre_desc.is_empty() && mon_pre_desc == out_desc,
                };
                let main_monitor = if same_pre { Some(self.shared.clone()) } else { None };
                let mut last_err = String::from("нет подходящих конфигураций устройства");
                for (cfg, fmt) in output_candidates(&dev) {
                    let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                    let (prod_candidate, cons_candidate) = out_rb.split();
                    match build_output_by_fmt(&dev, cfg, fmt, cons_candidate, main_monitor.clone(), self.out_error.clone()) {
                        Ok(s) => {
                            out_stream = Some(s);
                            prod_out = Some(prod_candidate);
                            out_rate = cfg.sample_rate;
                            break;
                        }
                        Err(e) => { last_err = e; }
                    }
                }
                if out_stream.is_none() {
                    errors.push(format!("Основной выход «{out_desc}»: {last_err}"));
                    let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                    let (p, c) = out_rb.split();
                    prod_out = Some(p);
                    self.out_sink_cons = Some(c);
                }
            }
            None => {
                errors.push(String::from("Основной выход: устройство не найдено"));
                let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                let (p, c) = out_rb.split();
                prod_out = Some(p);
                self.out_sink_cons = Some(c);
            }
        }
        let mut mon_stream: Option<cpal::Stream> = None;
        let mut prod_mon: Option<HeapProd<f32>> = None;
        let mut mon_note = String::new();
        let monitor_enabled = self.shared.monitor_enabled.load(Ordering::Relaxed);
        if let Some(mname) = monitor_name {
            if !monitor_enabled {
                mon_note = String::from(" · мониторинг выключен");
            } else {
                match find_output_device(&host, Some(mname)) {
                    Some(mdev) => {
                        let mdesc = mdev.to_string();
                        let mid = mdev.id().ok().map(|i| format!("{i:?}"));
                        let same_as_main = match (&main_dev_id, &mid) {
                            (Some(a), Some(b)) => a == b,
                            _ => mdesc == out_desc,
                        };
                        if same_as_main {
                            mon_note = format!(" · мониторинг: «{mdesc}» (то же устройство — общий поток)");
                        } else {
                            let mut last_err = String::from("нет подходящих конфигураций устройства");
                            for (cfg, fmt) in output_candidates(&mdev) {
                                let mon_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                                let (prod_candidate, cons_candidate) = mon_rb.split();
                                match build_output_by_fmt(&mdev, cfg, fmt, cons_candidate, Some(self.shared.clone()), self.mon_error.clone()) {
                                    Ok(s) => {
                                        mon_stream = Some(s);
                                        prod_mon = Some(prod_candidate);
                                        mon_note = format!(" · мониторинг: {mdesc}");
                                        break;
                                    }
                                    Err(e) => { last_err = e; }
                                }
                            }
                            if mon_stream.is_none() {
                                errors.push(format!("Мониторинг «{mdesc}»: {last_err}"));
                                mon_note = String::from(" · мониторинг недоступен");
                            }
                        }
                    }
                    None => {
                        errors.push(String::from("Мониторинг: устройство не найдено"));
                        mon_note = String::from(" · мониторинг недоступен");
                    }
                }
            }
        }
        let mut streams: Vec<cpal::Stream> = Vec::new();
        let mut failed_in = false;
        let mut failed_out = false;
        let mut played_in = false;
        let mut played_out = false;
        if let Some(s) = in_stream {
            match s.play() {
                Ok(()) => { streams.push(s); played_in = true; }
                Err(e) => {
                    errors.push(format!("Вход «{in_desc}»: поток запущен не был: {e}"));
                    failed_in = true;
                }
            }
        }
        if let Some(s) = out_stream {
            match s.play() {
                Ok(()) => { streams.push(s); played_out = true; }
                Err(e) => {
                    errors.push(format!("Основной выход «{out_desc}»: поток запущен не был: {e}"));
                    failed_out = true;
                }
            }
        }
        if let Some(s) = mon_stream {
            match s.play() {
                Ok(()) => streams.push(s),
                Err(e) => {
                    errors.push(format!("Мониторинг: поток запущен не был: {e}"));
                }
            }
        }
        self.main_ok = played_in && played_out;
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
        let prod_mon = match prod_mon {
            Some(p) => p,
            None => {
                let mon_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                mon_rb.split().0
            }
        };
        let ui_out_rb = HeapRb::<f32>::new(UI_CAPACITY);
        let (prod_ui_out, cons_ui_out) = ui_out_rb.split();
        self.ui_out_cons = Some(cons_ui_out);
        self.streams = streams;
        self.in_error.store(false, Ordering::Relaxed);
        self.out_error.store(false, Ordering::Relaxed);
        self.mon_error.store(false, Ordering::Relaxed);
        self.running.store(true, Ordering::Relaxed);
        let running = self.running.clone();
        let shared = self.shared.clone();
        let meters = self.meters.clone();
        let err_in = self.in_error.clone();
        let err_out = self.out_error.clone();
        let err_mon = self.mon_error.clone();
        let handle = std::thread::spawn(move || {
            dsp_loop(cons_in, prod_out, prod_mon, prod_ui_out, in_rate, running, shared, meters, err_in, err_out, err_mon, wake_slot.clone());
        });
        self.dsp_handle = Some(handle);
        self.last_error = errors.join("\n");
        let status = if errors.is_empty() {
            format!("Работает · вход {in_rate} Гц · выход {out_rate} Гц{mon_note}")
        } else {
            format!("Работает с ошибками · ошибок: {} · вход {in_rate} Гц · выход {out_rate} Гц{mon_note}", errors.len())
        };
        self.status = status.clone();
        Ok(status)
    }

    fn stop_inner(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        self.streams.clear();
        if let Some(h) = self.dsp_handle.take() {
            let _ = h.join();
        }
        self.ui_in_cons = None;
        self.ui_out_cons = None;
        self.out_sink_cons = None;
        self.main_ok = false;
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
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop_inner();
    }
}
