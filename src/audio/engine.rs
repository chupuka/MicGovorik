use super::devices::{find_input_device, find_main_output_device, find_monitor_output_device, input_candidates, is_vbcable_input_device, output_candidates, same_endpoint};
use super::streams::{build_input_f32, build_input_i16, build_output_by_fmt};
use super::{dsp_loop, drain_cons, Pacing};
use crate::soundpad::PadControl;
use crate::state::{Meters, SharedParams, SAMPLE_RATE};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::SampleFormat;
use ringbuf::traits::{Consumer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use super::{IN_CAPACITY, MON_CAPACITY, OUT_CAPACITY, PROBE_CAPACITY, UI_CAPACITY};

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
    vban_handle: Option<JoinHandle<()>>,
    vban_stop: Arc<AtomicBool>,
    pub main_output_mode: String,
    probe_prod: Option<HeapProd<f32>>,
    pub(super) probe_cons: Option<HeapCons<f32>>,
    pub(super) probe_cons_rx: Option<std::sync::mpsc::Receiver<(HeapCons<f32>, f32, u32, u32, bool)>>,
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
            vban_handle: None,
            vban_stop: Arc::new(AtomicBool::new(false)),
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
        let mut vban_handled = false;
        if super::vban::is_vban_output(output_name) {
            vban_handled = true;
            let vban_rb = HeapRb::<f32>::new(OUT_CAPACITY);
            let (vban_prod, vban_cons) = vban_rb.split();
            match super::vban::try_start(vban_cons, self.out_error.clone(), self.vban_stop.clone()) {
                Ok((handle, rate, label)) => {
                    prod_out = Some(vban_prod);
                    out_rate = rate;
                    exclusive_played = true;
                    self.vban_handle = Some(handle);
                    self.main_output_mode = String::from("VBAN -> Voicemeeter");
                    out_note = format!(" · выход VBAN -> Voicemeeter ({label})");
                }
                Err(reason) => {
                    errors.push(format!("Выход VBAN -> Voicemeeter: {reason}"));
                    let sink_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                    let (p, c) = sink_rb.split();
                    prod_out = Some(p);
                    self.out_sink_cons = Some(c);
                    self.main_output_mode = String::from("VBAN недоступен");
                    out_note = format!(" · выход VBAN недоступен: {reason}");
                }
            }
        }
        if !vban_handled {
        match main_dev {
            Some(dev) => {
                let dev_name = dev.to_string();
                let mut exclusive_done = false;
                if is_vbcable_input_device(&dev_name) {
                    let endpoint_id = dev.id().map(|d| d.id().to_string()).unwrap_or_default();
                    let out_rb = HeapRb::<f32>::new(OUT_CAPACITY);
                    let (prod_candidate, cons_candidate) = out_rb.split();
                    match super::exclusive::try_start(&endpoint_id, &dev_name, cons_candidate, self.out_error.clone(), self.excl_stop.clone()) {
                        Ok((handle, rate, label)) => {
                            prod_out = Some(prod_candidate);
                            out_rate = rate;
                            exclusive_played = true;
                            exclusive_done = true;
                            self.excl_handle = Some(handle);
                            self.main_output_mode = String::from("Exclusive");
                            out_note = format!(" · выход Exclusive ({label})");
                        }
                        Err(reason) => {
                            self.main_output_mode = String::from("Shared");
                            out_note = format!(" · выход Shared, Exclusive недоступен: {reason}");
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
        self.vban_stop.store(true, Ordering::Relaxed);
        self.streams.clear();
        if let Some(h) = self.dsp_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.excl_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.vban_handle.take() {
            let _ = h.join();
        }
        self.excl_stop = Arc::new(AtomicBool::new(false));
        self.vban_stop = Arc::new(AtomicBool::new(false));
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
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

