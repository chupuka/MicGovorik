use crate::dsp::Processor;
use crate::state::{Meters, SharedParams, SAMPLE_RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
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
    if list.iter().any(|(c, f)| c.channels == cfg.channels && c.sample_rate == cfg.sample_rate && *f == fmt) {
        return;
    }
    list.push((cfg, fmt));
}

fn config_candidates(ranges: Vec<cpal::SupportedStreamConfigRange>, default_cfg: Option<cpal::SupportedStreamConfig>) -> Vec<(StreamConfig, SampleFormat)> {
    let mut out: Vec<(StreamConfig, SampleFormat)> = Vec::new();
    if let Some(d) = default_cfg {
        add_candidate(&mut out, d.config(), d.sample_format());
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
                    add_candidate(&mut out, s.config(), s.sample_format());
                    added = true;
                }
            }
        }
        if !added {
            let rate = if 48000 < range.min_sample_rate() { range.min_sample_rate() } else { range.max_sample_rate() };
            if let Some(s) = range.try_with_sample_rate(rate) {
                add_candidate(&mut out, s.config(), s.sample_format());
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

struct OutPull {
    prev: f32,
    next: f32,
    has_next: bool,
    phase: f64,
    step: f64,
}

impl OutPull {
    fn new(out_rate: u32) -> Self {
        Self {
            prev: 0.0,
            next: 0.0,
            has_next: false,
            phase: 0.0,
            step: f64::from(SAMPLE_RATE) / f64::from(out_rate.max(1)),
        }
    }

    fn sample(&mut self, cons: &mut HeapCons<f32>) -> f32 {
        if !self.has_next {
            match cons.try_pop() {
                Some(s) => { self.prev = s; }
                None => return 0.0,
            }
            match cons.try_pop() {
                Some(s) => {
                    self.next = s;
                    self.has_next = true;
                    self.phase = 0.0;
                }
                None => return self.prev,
            }
        }
        let out = self.prev + (self.next - self.prev) * (self.phase as f32);
        self.phase += self.step;
        while self.phase >= 1.0 {
            self.phase -= 1.0;
            self.prev = self.next;
            match cons.try_pop() {
                Some(s) => { self.next = s; }
                None => {
                    self.has_next = false;
                    break;
                }
            }
        }
        out
    }
}

struct InResampler {
    pending: Vec<f32>,
    base: i64,
    hist_m1: f32,
    hist_m2: f32,
    cursor: f64,
    step: f64,
}

impl InResampler {
    fn new(rate: u32) -> Self {
        Self {
            pending: Vec::with_capacity(8192),
            base: 0,
            hist_m1: 0.0,
            hist_m2: 0.0,
            cursor: 0.0,
            step: f64::from(rate.max(1)) / f64::from(SAMPLE_RATE),
        }
    }

    fn set_step(&mut self, rate: u32, adj: f32) {
        self.step = (f64::from(rate.max(1)) / f64::from(SAMPLE_RATE)) * (1.0 + f64::from(adj));
    }

    fn at(&self, rel: i64) -> f32 {
        if rel == -1 {
            self.hist_m1
        } else if rel == -2 {
            self.hist_m2
        } else if rel < 0 {
            0.0
        } else if (rel as usize) < self.pending.len() {
            self.pending[rel as usize]
        } else {
            *self.pending.last().unwrap_or(&0.0)
        }
    }

    fn process(&mut self, raw: &[f32], out: &mut Vec<f32>) {
        self.pending.extend_from_slice(raw);
        loop {
            let idx = self.cursor.floor() as i64 - self.base;
            if idx < 0 {
                self.cursor = self.base as f64;
                continue;
            }
            if (idx as usize) + 1 >= self.pending.len() {
                break;
            }
            let t = (self.cursor - (self.base + idx) as f64) as f32;
            let p0 = self.at(idx - 1);
            let p1 = self.at(idx);
            let p2 = self.at(idx + 1);
            let p3 = self.at(idx + 2);
            let v = 0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t * t * t);
            out.push(v);
            self.cursor += self.step;
        }
        let keep = (self.cursor.floor() as i64 - 1) - self.base;
        if keep > 0 {
            let idx = keep as usize;
            self.hist_m2 = self.at(keep - 2);
            self.hist_m1 = self.at(keep - 1);
            self.pending.drain(..idx);
            self.base += keep;
        }
    }
}

fn build_input_f32(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    dev.build_input_stream::<f32, _, _>(cfg, move |data, _info| {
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
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_input_i16(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    dev.build_input_stream::<i16, _, _>(cfg, move |data, _info| {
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
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_f32(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, monitor: Option<Arc<SharedParams>>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut pull = OutPull::new(cfg.sample_rate);
    dev.build_output_stream::<f32, _, _>(cfg, move |data, _info| {
        if let Some(sh) = &monitor {
            if !sh.monitor_enabled.load(Ordering::Relaxed) {
                let mut scratch = [0.0f32; 512];
                while cons.pop_slice(&mut scratch) > 0 {}
                data.fill(0.0);
                return;
            }
        }
        let frames = data.len() / channels;
        for f in 0..frames {
            let s = pull.sample(&mut cons);
            let idx = f * channels;
            for c in 0..channels {
                data[idx + c] = s;
            }
        }
    }, move |_e| {
        err_flag.store(true, Ordering::Relaxed);
    }, None).map_err(|e| e.to_string())
}

fn build_output_i16(dev: &cpal::Device, cfg: StreamConfig, mut cons: HeapCons<f32>, monitor: Option<Arc<SharedParams>>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = cfg.channels.max(1) as usize;
    let mut pull = OutPull::new(cfg.sample_rate);
    dev.build_output_stream::<i16, _, _>(cfg, move |data, _info| {
        if let Some(sh) = &monitor {
            if !sh.monitor_enabled.load(Ordering::Relaxed) {
                let mut scratch = [0.0f32; 512];
                while cons.pop_slice(&mut scratch) > 0 {}
                data.fill(0);
                return;
            }
        }
        let frames = data.len() / channels;
        for f in 0..frames {
            let s = pull.sample(&mut cons);
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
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

fn dsp_loop(mut cons_in: HeapCons<f32>, mut prod_out: HeapProd<f32>, mut prod_mon: HeapProd<f32>, mut prod_ui_out: HeapProd<f32>, in_rate: u32, running: Arc<AtomicBool>, shared: Arc<SharedParams>, meters: Arc<Meters>, err_in: Arc<AtomicBool>, err_out: Arc<AtomicBool>, err_mon: Arc<AtomicBool>) {
    let mut processor = Processor::new();
    let mut resampler = InResampler::new(in_rate);
    let mut raw_buf = vec![0.0f32; 4096];
    let mut resampled: Vec<f32> = Vec::with_capacity(4096);
    let mut processed: Vec<f32> = Vec::with_capacity(4096);
    let mut settled: usize = 0;
    while running.load(Ordering::Relaxed) {
        let occupied = cons_in.occupied_len();
        if occupied < 96 {
            std::thread::sleep(Duration::from_micros(300));
            continue;
        }
        let capacity = cons_in.capacity().get().max(1) as f32;
        let fill_in = occupied as f32 / capacity;
        let out_capacity = prod_out.capacity().get().max(1) as f32;
        let fill_out = prod_out.occupied_len() as f32 / out_capacity;
        let adj = (((fill_in - TARGET_FILL) + (TARGET_FILL - fill_out)) * 0.02).clamp(-0.005, 0.005);
        resampler.set_step(in_rate, adj);
        let n = cons_in.pop_slice(&mut raw_buf);
        if n == 0 {
            std::thread::sleep(Duration::from_micros(300));
            continue;
        }
        resampled.clear();
        resampler.process(&raw_buf[..n], &mut resampled);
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
                        SampleFormat::F32 => build_input_f32(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone()),
                        SampleFormat::I16 => build_input_i16(&dev, cfg, prod_in, prod_ui_in, self.in_error.clone()),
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
            dsp_loop(cons_in, prod_out, prod_mon, prod_ui_out, in_rate, running, shared, meters, err_in, err_out, err_mon);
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
