use super::{ceiling_sample, CALLBACK_CHUNK, DEVICE_CEILING_DB};
use super::resample::OutputResampler;
use crate::state::{db_to_linear, Meters};
use ringbuf::traits::{Consumer, Observer, Producer};
use cpal::traits::DeviceTrait;
use cpal::{SampleFormat, StreamConfig};
use ringbuf::{HeapCons, HeapProd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub(super) fn build_input_f32(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, wake: Arc<std::sync::OnceLock<std::thread::Thread>>, meters: Arc<Meters>, mut probe_prod: Option<HeapProd<f32>>) -> Result<cpal::Stream, String> {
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

pub(super) fn build_input_i16(dev: &cpal::Device, cfg: StreamConfig, mut prod: HeapProd<f32>, mut prod_ui: HeapProd<f32>, err_flag: Arc<AtomicBool>, wake: Arc<std::sync::OnceLock<std::thread::Thread>>, meters: Arc<Meters>, mut probe_prod: Option<HeapProd<f32>>) -> Result<cpal::Stream, String> {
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

pub(super) fn build_output_by_fmt(dev: &cpal::Device, cfg: StreamConfig, fmt: SampleFormat, cons: HeapCons<f32>, drift_on: Arc<AtomicBool>, err_flag: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    match fmt {
        SampleFormat::F32 => build_output_f32(dev, cfg, cons, drift_on, err_flag),
        SampleFormat::I16 => build_output_i16(dev, cfg, cons, drift_on, err_flag),
        _ => Err(format!("Неподдерживаемый формат вывода: {fmt:?}")),
    }
}

impl super::engine::AudioEngine {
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
