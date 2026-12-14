use super::fx::PitchShifter;
use crate::state::SAMPLE_RATE;
use biquad::{Biquad as _, Coefficients, DirectForm1, Hertz, Type};

const TRACK_BUF: usize = 960;
const KS_MAX: usize = 2048;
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
    osc_lp: f32,
    pulse_level: f32,
    fm_boost: f32,
    fm_prev_env: f32,
    ks_prev_env: f32,
    ks_cooldown: u32,
    ks_age: u32,
    synth_lp: f32,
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
            osc_lp: 0.0,
            pulse_level: 0.0,
            fm_boost: 0.0,
            fm_prev_env: 0.0,
            ks_prev_env: 0.0,
            ks_cooldown: 0,
            ks_age: 0,
            synth_lp: 0.0,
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
        if !gate_open || rms <= 0.006 || self.env < 0.008 {
            self.hold_step();
            return;
        }
        let mut best_lag = 0usize;
        let mut best_score = -1.0f32;
        for lag in 40..=600usize {
            let score = self.corr_at(lag);
            if score > best_score {
                best_score = score;
                best_lag = lag;
            }
        }
        if best_score <= 0.60 || best_lag == 0 {
            self.hold_step();
            return;
        }
        let peak_threshold = best_score * 0.92;
        for lag in 41..600usize {
            let score = self.corr_at(lag);
            if score < peak_threshold {
                continue;
            }
            let prev = self.corr_at(lag - 1);
            let next = self.corr_at(lag + 1);
            if score >= prev && score >= next {
                best_lag = lag;
                best_score = score;
                break;
            }
        }
        let s_prev = if best_lag > 40 { self.corr_at(best_lag - 1) } else { best_score };
        let s_next = if best_lag < 600 { self.corr_at(best_lag + 1) } else { best_score };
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
            self.cand_midi = self.cand_midi * 0.7 + midi * 0.3;
        } else {
            self.cand_midi = midi;
            self.cand_count = 1;
        }
        if self.cand_count >= 2 || (self.voiced && (midi - self.held_midi).abs() <= 1.0) {
            self.held_midi = midi;
            self.hold_frames = 20;
            self.voiced = true;
            self.freq_hz = midi_to_freq(self.held_midi);
        } else if self.hold_frames > 0 {
            self.hold_step();
        } else {
            self.voiced = false;
            self.freq_hz = 0.0;
        }
    }

    fn osc3_process(&mut self, env_gain: f32) -> f32 {
        let f = self.cur_freq;
        let sr = SAMPLE_RATE as f64;
        self.osc_phases[0] = (self.osc_phases[0] + f / sr).rem_euclid(1.0);
        let saw = 2.0 * self.osc_phases[0] as f32 - 1.0;
        self.osc_phases[1] = (self.osc_phases[1] + f * 1.0035 / sr).rem_euclid(1.0);
        let pulse = if self.osc_phases[1] < 0.30 { 1.0f32 } else { -1.0f32 };
        self.osc_phases[2] = (self.osc_phases[2] + f * 0.9965 / sr).rem_euclid(1.0);
        let saw2 = 2.0 * self.osc_phases[2] as f32 - 1.0;
        self.sub_phase = (self.sub_phase + f * 0.5 / sr).rem_euclid(1.0);
        let sub = (2.0 * std::f64::consts::TAU * self.sub_phase).sin() as f32;
        let mixed = saw * 0.42 + pulse * 0.30 + saw2 * 0.28 + sub * 0.38;
        self.osc_lp += 0.48 * (mixed - self.osc_lp);
        (self.osc_lp * 1.15).tanh() * 0.82 * env_gain
    }

    fn ks_process(&mut self, x: f32, env_gain: f32) -> f32 {
        if self.ks_cooldown > 0 {
            self.ks_cooldown -= 1;
        }
        self.ks_age = self.ks_age.saturating_add(1);
        let attack = env_gain > 0.32 && self.ks_prev_env <= 0.32;
        self.ks_prev_env = env_gain;
        if self.voiced && self.freq_hz > 0.0 {
            let midi = (69.0 + 12.0 * (self.freq_hz / 440.0).log2()).round() as i32;
            let note_changed = midi != self.ks_midi;
            if attack || (note_changed && env_gain > 0.30 && self.ks_cooldown == 0) || (env_gain > 0.45 && self.ks_age > 24000 && self.ks_cooldown == 0) {
                self.ks_midi = midi;
                let f = midi_to_freq(midi as f32).max(20.0);
                let len = (SAMPLE_RATE as f32 / f).round().clamp(2.0, KS_MAX as f32) as usize;
                self.ks_len = len.max(2);
                self.ks_pos = 0;
                let burst = 0.35 + 0.95 * env_gain;
                for i in 0..self.ks_len {
                    self.ks_lcg = self.ks_lcg.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = ((self.ks_lcg >> 8) as f32) / 16777215.0 * 2.0 - 1.0;
                    self.ks_line[i] = noise * burst;
                }
                self.ks_cooldown = 2400;
                self.ks_age = 0;
            }
        }
        let len = self.ks_len.max(2);
        if self.ks_pos >= len {
            self.ks_pos = 0;
        }
        let idx = self.ks_pos;
        let cur = self.ks_line[idx];
        let next = self.ks_line[(idx + 1) % len];
        let f = self.cur_freq.max(20.0) as f32;
        let tau = (12000.0 / f * 0.25).clamp(0.08, 0.8);
        let damp = (-1.0 / (SAMPLE_RATE as f32 * tau)).exp();
        self.ks_line[idx] = 0.5 * (cur + next) * damp + x * 0.035;
        self.ks_pos = (idx + 1) % len;
        (cur * 1.5).clamp(-1.0, 1.0) * (0.30 + 0.70 * env_gain)
    }

    fn fm_process(&mut self, env_gain: f32) -> f32 {
        let attack = (env_gain - self.fm_prev_env).max(0.0);
        self.fm_prev_env = env_gain;
        self.fm_boost = (self.fm_boost * 0.999 + attack * 2.5).min(1.0);
        let f = self.cur_freq;
        let sr = SAMPLE_RATE as f64;
        self.fm_mod_phase = (self.fm_mod_phase + f * 1.4142135 / sr).rem_euclid(1.0);
        self.fm_car_phase = (self.fm_car_phase + f / sr).rem_euclid(1.0);
        let index = 0.7 + f64::from(env_gain) * 5.5 + f64::from(self.fm_boost) * 3.0;
        let y = (2.0 * std::f64::consts::TAU * self.fm_car_phase + index * (2.0 * std::f64::consts::TAU * self.fm_mod_phase).sin()).sin() as f32;
        y * 0.72 * (0.35 + 0.65 * env_gain)
    }

    fn pulse_process(&mut self, env_gain: f32) -> f32 {
        let target = env_gain * 0.62;
        let coeff = if target > self.pulse_level { 0.03 } else { 0.003 };
        self.pulse_level += (target - self.pulse_level) * coeff;
        let f = if self.voiced && self.freq_hz > 0.0 {
            let midi = (69.0 + 12.0 * (self.freq_hz / 440.0).log2()).round();
            f64::from(midi_to_freq(midi))
        } else {
            self.cur_freq
        };
        self.pulse_phase = (self.pulse_phase + f / SAMPLE_RATE as f64).rem_euclid(1.0);
        if self.pulse_phase < 0.25 {
            self.pulse_level
        } else {
            -self.pulse_level
        }
    }

    fn synth_output(&mut self, y: f32) -> f32 {
        self.synth_lp += 0.57 * (y - self.synth_lp);
        (self.synth_lp * 1.25).tanh() * 0.82
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, mode: f32, timbre: f32, root_semi: f32, synth_mix: f32) -> f32 {
        let a = x.abs();
        if a > self.env {
            self.env = a;
        } else {
            self.env *= 0.99975;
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
        let mut env_gain = (self.env * 3.0).clamp(0.0, 1.0);
        if self.voiced {
            env_gain = env_gain.max(0.22);
        }
        let synth_mix = synth_mix.clamp(0.0, 1.0);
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
                let raw = match timbre.round() as i32 {
                    1 => self.ks_process(x, env_gain),
                    2 => self.fm_process(env_gain),
                    3 => self.pulse_process(env_gain),
                    _ => self.osc3_process(env_gain),
                };
                let raw = self.synth_output(raw);
                if synth_mix >= 0.999 {
                    raw
                } else {
                    let dry = if self.voiced && self.freq_hz > 0.0 {
                        let midi = 69.0 + 12.0 * (self.freq_hz / 440.0).log2();
                        let shift = (midi.round() - midi).clamp(-6.0, 6.0);
                        self.shifter.process(x, true, shift, 1.0)
                    } else {
                        x
                    };
                    dry * (1.0 - synth_mix) + raw * synth_mix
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
                let voc = self.synth_output((sum * 0.35).clamp(-1.0, 1.0) * (0.35 + 0.65 * env_gain));
                if synth_mix >= 0.999 {
                    voc
                } else {
                    x * (1.0 - synth_mix) + voc * synth_mix
                }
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
