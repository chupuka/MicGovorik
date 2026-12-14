use super::fx::PitchShifter;
use crate::state::SAMPLE_RATE;
use biquad::{Biquad as _, Coefficients, DirectForm1, Hertz, Type};

const TRACK_BUF: usize = 960;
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
    phase: f64,
    cur_freq: f64,
    shifter: PitchShifter,
    chord_filters: [DirectForm1<f32>; 4],
    chord_phases: [f64; 4],
    band_env: [f32; 4],
    last_root: i32,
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
            phase: 0.0,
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

    pub(super) fn track(&mut self) {
        if self.count < TRACK_BUF || self.env < 0.015 {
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
            self.voiced = false;
            self.freq_hz = 0.0;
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
        self.voiced = best_score > 0.55;
        if self.voiced && best_lag > 0 {
            let s_prev = if best_lag > 48 { self.corr_at(best_lag - 1) } else { best_score };
            let s_next = if best_lag < 480 { self.corr_at(best_lag + 1) } else { best_score };
            let denom = s_prev - 2.0 * best_score + s_next;
            let mut shift = 0.0f32;
            if denom.abs() > 1.0e-12 {
                shift = (0.5 * (s_prev - s_next) / denom).clamp(-0.5, 0.5);
            }
            self.freq_hz = SAMPLE_RATE as f32 / (best_lag as f32 + shift);
        } else {
            self.freq_hz = 0.0;
        }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, mode: f32, root_semi: f32) -> f32 {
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
            2 | 3 => {
                if self.voiced && self.freq_hz > 0.0 {
                    let midi = 69.0 + 12.0 * (self.freq_hz / 440.0).log2();
                    let target = midi_to_freq(midi.round()) as f64;
                    self.cur_freq += (target - self.cur_freq) * 0.002;
                }
                self.phase = (self.phase + self.cur_freq / SAMPLE_RATE as f64).rem_euclid(1.0);
                let osc = if m == 2 {
                    (2.0 * self.phase - 1.0) as f32
                } else if self.phase < 0.5 {
                    0.85
                } else {
                    -0.85
                };
                osc * env_gain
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