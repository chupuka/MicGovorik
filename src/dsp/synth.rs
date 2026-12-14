use super::fx::PitchShifter;
use crate::state::SAMPLE_RATE;
use biquad::{Biquad as _, Coefficients, DirectForm1, Hertz, Type};

const TRACK_BUF: usize = 960;
const KS_MAX: usize = 2048;
const OSC_DETUNE: [f64; 3] = [1.0, 1.00405, 0.99712];
const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

fn make_bandpass(freq: f32) -> DirectForm1<f32> {
    let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
    let f0 = Hertz::<f32>::from_hz(freq.max(20.0)).unwrap();
    DirectForm1::new(Coefficients::<f32>::from_params(Type::BandPass, fs, f0, 4.0).unwrap())
}

fn midi_to_freq(midi: f32) -> f32 {
    440.0 * (2.0f32).powf((midi - 69.0) / 12.0)
}

pub(super) struct VoiceSynth {
    buf: [f32; TRACK_BUF],
    pos: usize,
    count: usize,
    scratch: [f32; TRACK_BUF],
    energy_cum: [f32; TRACK_BUF + 1],
    env: f32,
    freq_hz: f32,
    voiced: bool,
    cand_midi: f32,
    cand_count: u8,
    held_midi: f32,
    hold_frames: u32,
    cur_freq: f64,
    shifter: PitchShifter,
    chord_filters: [DirectForm1<f32>; 4],
    chord_phases: [f64; 4],
    band_env: [f32; 4],
    last_root: i32,
    osc_phases: [f64; 3],
    sub_phase: f64,
    fm_car_phase: f64,
    fm_mod_phase: f64,
    pulse_phase: f64,
    ks_line: Vec<f32>,
    ks_pos: usize,
    ks_len: usize,
    ks_lcg: u32,
    ks_midi: i32,
}

impl VoiceSynth {
    pub(super) fn new() -> Self {
        Self {
            buf: [0.0; TRACK_BUF],
            pos: 0,
            count: 0,
            scratch: [0.0; TRACK_BUF],
            energy_cum: [0.0; TRACK_BUF + 1],
            env: 0.0,
            freq_hz: 0.0,
            voiced: false,
            cand_midi: 0.0,
            cand_count: 0,
            held_midi: 0.0,
            hold_frames: 0,
            cur_freq: 220.0,
            shifter: PitchShifter::new(),
            chord_filters: [
                make_bandpass(midi_to_freq(48.0)),
                make_bandpass(midi_to_freq(52.0)),
                make_bandpass(midi_to_freq(55.0)),
                make_bandpass(midi_to_freq(60.0)),
            ],
            chord_phases: [0.0; 4],
            band_env: [0.0; 4],
            last_root: -1,
            osc_phases: [0.0; 3],
            sub_phase: 0.0,
            fm_car_phase: 0.0,
            fm_mod_phase: 0.0,
            pulse_phase: 0.0,
            ks_line: vec![0.0; KS_MAX],
            ks_pos: 0,
            ks_len: 96,
            ks_lcg: 22222,
            ks_midi: -1,
        }
    }

    pub(super) fn freq(&self) -> f32 {
        if self.voiced {
            self.freq_hz
        } else {
            0.0
        }
    }

    fn corr_at(&self, lag: usize) -> f32 {
        let n = TRACK_BUF - lag;
        let mut corr = 0.0f32;
        for i in 0..n {
            corr += self.scratch[i] * self.scratch[i + lag];
        }
        let e1 = self.energy_cum[n] - self.energy_cum[0];
        let e2 = self.energy_cum[TRACK_BUF] - self.energy_cum[lag];
        let denom = (e1 * e2).sqrt();
        if denom <= 1.0e-12 {
            0.0
        } else {
            corr / denom
        }
    }

    fn hold_step(&mut self) {
        if self.hold_frames > 0 {
            self.hold_frames -= 1;
            if self.hold_frames > 0 {
                self.voiced = true;
                self.freq_hz = midi_to_freq(self.held_midi);
                return;
            }
        }
        self.voiced = false;
        self.freq_hz = 0.0;
        self.cand_count = 0;
    }

    pub(super) fn track(&mut self, gate_open: bool) {
        if self.count < TRACK_BUF {
            self.voiced = false;
            self.freq_hz = 0.0;
            return;
        }
        let mut mean = 0.0f32;
        for i in 0..TRACK_BUF {
            mean += self.buf[(self.pos + i) % TRACK_BUF];
        }
        mean /= TRACK_BUF as f32;
        let mut acc = 0.0f32;
        self.energy_cum[0] = 0.0;
        for i in 0..TRACK_BUF {
            let v = self.buf[(self.pos + i) % TRACK_BUF] - mean;
            self.scratch[i] = v;
            acc += v * v;
            self.energy_cum[i + 1] = acc;
        }
        if acc <= 1.0e-12 {
            self.hold_step();
            return;
        }
        let rms = (acc / TRACK_BUF as f32).sqrt();
        if !gate_open || rms <= 0.01 || self.env < 0.015 {
            self.hold_step();
            return;
        }
        let mut best_lag = 0usize;
        let mut best_score = -1.0f32;
        for lag in 48..=480usize {
            let score = self.corr_at(lag);
            if score > best_score {
                best_score = score;
                best_lag = lag;
            }
        }
        if best_score <= 0.65 || best_lag == 0 {
            self.hold_step();
            return;
        }
        let s_prev = if best_lag > 48 { self.corr_at(best_lag - 1) } else { best_score };
        let s_next = if best_lag < 480 { self.corr_at(best_lag + 1) } else { best_score };
        let denom = s_prev - 2.0 * best_score + s_next;
        let mut shift = 0.0f32;
        if denom.abs() > 1.0e-12 {
            shift = (0.5 * (s_prev - s_next) / denom).clamp(-0.5, 0.5);
        }
        let freq = SAMPLE_RATE as f32 / (best_lag as f32 + shift);
        if !(freq > 20.0 && freq.is_finite()) {
            self.hold_step();
            return;
        }
        let midi = 69.0 + 12.0 * (freq / 440.0).log2();
        if self.cand_count > 0 && (midi - self.cand_midi).abs() <= 0.35 {
            self.cand_count = self.cand_count.saturating_add(1);
        } else {
            self.cand_midi = midi;
            self.cand_count = 1;
        }
        if self.cand_count >= 3 {
            self.held_midi = midi;
            self.hold_frames = 12;
            self.voiced = true;
            self.freq_hz = midi_to_freq(self.held_midi);
        } else {
            self.hold_step();
        }
    }

    fn osc3_process(&mut self, env_gain: f32) -> f32 {
        let f = self.cur_freq;
        let mut sum = 0.0f32;
        for i in 0..3usize {
            let det = OSC_DETUNE[i];
            self.osc_phases[i] = (self.osc_phases[i] + f * det / SAMPLE_RATE as f64).rem_euclid(1.0);
            let p = self.osc_phases[i] as f32;
            let saw = 2.0 * p - 1.0;
            let tri = if p < 0.5 { 4.0 * p - 1.0 } else { 3.0 - 4.0 * p };
            sum += 0.7 * saw + 0.3 * tri;
        }
        self.sub_phase = (self.sub_phase + f * 0.5 / SAMPLE_RATE as f64).rem_euclid(1.0);
        let sub = (2.0 * std::f64::consts::PI * self.sub_phase).sin() as f32;
        let y = (sum * 0.32 + sub * 0.35) * env_gain;
        (y * 1.2).tanh() * 0.8
    }

    fn ks_process(&mut self, x: f32, env_gain: f32) -> f32 {
        if self.voiced && self.freq_hz > 0.0 {
            let midi = (69.0 + 12.0 * (self.freq_hz / 440.0).log2()).round() as i32;
            if midi != self.ks_midi {
                self.ks_midi = midi;
                let f = midi_to_freq(midi as f32).max(20.0);
                let len = (SAMPLE_RATE as f32 / f).round().clamp(2.0, KS_MAX as f32) as usize;
                self.ks_len = len.max(2);
                self.ks_pos = 0;
                for i in 0..self.ks_len {
                    self.ks_lcg = self.ks_lcg.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = ((self.ks_lcg >> 8) as f32) / 16777215.0 * 2.0 - 1.0;
                    self.ks_line[i] = noise * env_gain * 1.2;
                }
            }
        }
        let len = self.ks_len.max(2);
        if self.ks_pos >= len {
            self.ks_pos = 0;
        }
        let idx = self.ks_pos;
        let cur = self.ks_line[idx];
        let next = self.ks_line[(idx + 1) % len];
        let damp = (0.998 - (self.cur_freq as f32 / 8000.0) * 0.004).clamp(0.990, 0.998);
        self.ks_line[idx] = 0.5 * (cur + next) * damp + x * 0.18;
        self.ks_pos = (idx + 1) % len;
        (cur * 1.6).clamp(-1.0, 1.0)
    }

    fn fm_process(&mut self, env_gain: f32) -> f32 {
        let f = self.cur_freq;
        self.fm_mod_phase = (self.fm_mod_phase + f * 1.41 / SAMPLE_RATE as f64).rem_euclid(1.0);
        self.fm_car_phase = (self.fm_car_phase + f / SAMPLE_RATE as f64).rem_euclid(1.0);
        let index = f64::from(env_gain) * 5.0;
        let y = (2.0 * std::f64::consts::PI * self.fm_car_phase + index * (2.0 * std::f64::consts::PI * self.fm_mod_phase).sin()).sin() as f32;
        (y * 1.8).tanh() * env_gain
    }

    fn pulse_process(&mut self, env_gain: f32) -> f32 {
        self.pulse_phase = (self.pulse_phase + self.cur_freq / SAMPLE_RATE as f64).rem_euclid(1.0);
        let osc = if self.pulse_phase < 0.25 { 1.0 } else { -1.0 };
        let y = osc * env_gain * 0.85;
        (y * 8.0).round() / 8.0
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, mode: f32, timbre: f32, root_semi: f32) -> f32 {
        let a = x.abs();
        if a > self.env {
            self.env = a;
        } else {
            self.env *= 0.9992;
        }
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % TRACK_BUF;
        if self.count < TRACK_BUF {
            self.count += 1;
        }
        if !enabled {
            return x;
        }
        let m = mode.round() as i32;
        if m <= 0 {
            return x;
        }
        let env_gain = (self.env * 2.4).clamp(0.0, 1.0);
        match m {
            1 => {
                if self.voiced && self.freq_hz > 0.0 {
                    let midi = 69.0 + 12.0 * (self.freq_hz / 440.0).log2();
                    let shift = (midi.round() - midi).clamp(-6.0, 6.0);
                    self.shifter.process(x, true, shift, 1.0)
                } else {
                    x
                }
            }
            2 => {
                if self.voiced && self.freq_hz > 0.0 {
                    let midi = 69.0 + 12.0 * (self.freq_hz / 440.0).log2();
                    let target = midi_to_freq(midi.round()) as f64;
                    self.cur_freq += (target - self.cur_freq) * 0.002;
                }
                match timbre.round() as i32 {
                    1 => self.ks_process(x, env_gain),
                    2 => self.fm_process(env_gain),
                    3 => self.pulse_process(env_gain),
                    _ => self.osc3_process(env_gain),
                }
            }
            4 => {
                let root = (root_semi.round() as i32).clamp(0, 11);
                if root != self.last_root {
                    self.last_root = root;
                    let base = 48.0 + root as f32;
                    self.chord_filters = [
                        make_bandpass(midi_to_freq(base)),
                        make_bandpass(midi_to_freq(base + 4.0)),
                        make_bandpass(midi_to_freq(base + 7.0)),
                        make_bandpass(midi_to_freq(base + 12.0)),
                    ];
                }
                let base = 48.0 + root as f32;
                let mut sum = 0.0f32;
                for i in 0..4 {
                    let f = midi_to_freq(base + [0.0, 4.0, 7.0, 12.0][i]) as f64;
                    self.chord_phases[i] = (self.chord_phases[i] + f / SAMPLE_RATE as f64).rem_euclid(1.0);
                    let bp = self.chord_filters[i].run(x);
                    let ba = bp.abs();
                    if ba > self.band_env[i] {
                        self.band_env[i] = ba;
                    } else {
                        self.band_env[i] *= 0.999;
                    }
                    sum += (2.0 * std::f64::consts::PI * self.chord_phases[i]).sin() as f32 * self.band_env[i] * 3.0;
                }
                (sum * 0.35).clamp(-1.0, 1.0) * (0.35 + 0.65 * env_gain)
            }
            _ => x,
        }
    }
}

pub fn note_name(freq: f32) -> String {
    if freq <= 0.0 || !freq.is_finite() {
        return String::from("—");
    }
    let midi = (69.0 + 12.0 * (freq / 440.0).log2()).round() as i32;
    let name = NOTE_NAMES[midi.rem_euclid(12) as usize];
    format!("{}{}", name, midi.div_euclid(12) - 1)
}
