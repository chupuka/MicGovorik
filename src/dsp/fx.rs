use super::clean::time_coeff;
use crate::state::{db_to_linear, linear_to_db, SAMPLE_RATE};
use biquad::{Biquad as _, Coefficients, DirectForm1, Hertz, Type, Q_BUTTERWORTH_F32};

const IDENTITY: Coefficients<f32> = Coefficients { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

pub(super) struct Compressor {
    env: f32,
    pub(super) gr_db: f32,
}

impl Compressor {
    pub(super) fn new() -> Self {
        Self { env: 0.0, gr_db: 0.0 }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, thr_db: f32, ratio: f32, atk_c: f32, rel_c: f32, makeup_lin: f32) -> f32 {
        if !enabled {
            self.gr_db = 0.0;
            return x;
        }
        let a = x.abs();
        let dc = if a > self.env { atk_c } else { rel_c };
        self.env = dc * self.env + (1.0 - dc) * a;
        let level_db = linear_to_db(self.env.max(1.0e-9));
        let target = if level_db > thr_db {
            -(level_db - thr_db) * (1.0 - 1.0 / ratio.max(1.0))
        } else {
            0.0
        };
        let gc = if target < self.gr_db { atk_c } else { rel_c };
        self.gr_db = gc * self.gr_db + (1.0 - gc) * target;
        x * db_to_linear(self.gr_db) * makeup_lin
    }
}

const PITCH_BUF: usize = 8192;
const PITCH_WINDOW: f64 = 1440.0;
const PITCH_LAG: f64 = 1000.0;

pub(super) struct PitchShifter {
    buf: Vec<f32>,
    write_pos: usize,
    phase: f64,
    cur_semi: f32,
    cur_mix: f32,
}

impl PitchShifter {
    pub(super) fn new() -> Self {
        Self {
            buf: vec![0.0; PITCH_BUF],
            write_pos: 0,
            phase: 0.0,
            cur_semi: 0.0,
            cur_mix: 1.0,
        }
    }

    fn read_at(&self, pos: f64) -> f32 {
        let n = PITCH_BUF as f64;
        let p = pos.rem_euclid(n);
        let i = p.floor() as usize;
        let frac = (p - i as f64) as f32;
        let a = self.buf[i % PITCH_BUF];
        let b = self.buf[(i + 1) % PITCH_BUF];
        a + (b - a) * frac
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, semitones: f32, mix: f32) -> f32 {
        if !enabled || semitones.abs() < 0.01 {
            if semitones.abs() < 0.01 {
                self.cur_semi = 0.0;
            }
            self.buf[self.write_pos] = x;
            self.write_pos = (self.write_pos + 1) % PITCH_BUF;
            return x;
        }
        self.cur_semi += (semitones.clamp(-12.0, 12.0) - self.cur_semi) * 0.0015;
        self.cur_mix += (mix.clamp(0.0, 1.0) - self.cur_mix) * 0.002;
        self.buf[self.write_pos] = x;
        let ratio = 2.0f32.powf(self.cur_semi / 12.0);
        let mut wet = x;
        if self.cur_semi.abs() > 0.01 {
            let mut sum = 0.0f32;
            let mut wsum = 0.0f32;
            for h in 0..2 {
                let ph = (self.phase + (h as f64) * 0.5).rem_euclid(1.0);
                let wgt = (0.5 - 0.5 * (2.0 * std::f64::consts::PI * ph).cos()) as f32;
                let offset = (ph - 0.5) * PITCH_WINDOW;
                let pos = (self.write_pos as f64) - PITCH_LAG + offset;
                sum += wgt * self.read_at(pos);
                wsum += wgt;
            }
            if wsum > 0.001 {
                wet = sum / wsum;
            }
        }
        self.phase = (self.phase + ((ratio as f64) - 1.0) / PITCH_WINDOW).rem_euclid(1.0);
        self.write_pos = (self.write_pos + 1) % PITCH_BUF;
        x * (1.0 - self.cur_mix) + wet * self.cur_mix
    }
}

pub(super) struct Saturation {
    pre: DirectForm1<f32>,
    post: DirectForm1<f32>,
    dc: f32,
    cur_drive: f32,
    cur_mix: f32,
}

impl Saturation {
    pub(super) fn new() -> Self {
        let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
        let pre_c = Coefficients::<f32>::from_params(Type::HighPass, fs, Hertz::<f32>::from_hz(650.0_f32).unwrap(), Q_BUTTERWORTH_F32).unwrap_or(IDENTITY);
        let post_c = Coefficients::<f32>::from_params(Type::LowPass, fs, Hertz::<f32>::from_hz(4200.0_f32).unwrap(), Q_BUTTERWORTH_F32).unwrap_or(IDENTITY);
        Self {
            pre: DirectForm1::new(pre_c),
            post: DirectForm1::new(post_c),
            dc: 0.0,
            cur_drive: 0.0,
            cur_mix: 0.0,
        }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, drive: f32, mix: f32) -> f32 {
        self.cur_drive += (drive.clamp(0.0, 1.0) - self.cur_drive) * 0.002;
        self.cur_mix += (mix.clamp(0.0, 1.0) - self.cur_mix) * 0.002;
        if !enabled {
            return x;
        }
        let pre = self.pre.run(x);
        let g = 1.0 + self.cur_drive * 9.0;
        let a = g * pre;
        let mut s = if a >= 0.0 { a.tanh() } else { (a * 0.82).tanh() * 1.06 };
        self.dc += (s - self.dc) * 0.0008;
        s -= self.dc;
        let makeup = 1.0 / (1.0 + self.cur_drive * 2.0);
        let y = self.post.run(s * makeup);
        x * (1.0 - self.cur_mix) + y * self.cur_mix
    }
}

const BEEP_TOTAL: usize = 4320;

pub(super) struct RadioEffect {
    hp: DirectForm1<f32>,
    lp: DirectForm1<f32>,
    rng: u32,
    env: f32,
    beep_left: usize,
    beep_phase: f64,
    cur_drive: f32,
    cur_mix: f32,
}

impl RadioEffect {
    pub(super) fn new() -> Self {
        let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
        let hp_c = Coefficients::<f32>::from_params(Type::HighPass, fs, Hertz::<f32>::from_hz(400.0_f32).unwrap(), Q_BUTTERWORTH_F32).unwrap_or(IDENTITY);
        let lp_c = Coefficients::<f32>::from_params(Type::LowPass, fs, Hertz::<f32>::from_hz(3000.0_f32).unwrap(), Q_BUTTERWORTH_F32).unwrap_or(IDENTITY);
        Self {
            hp: DirectForm1::new(hp_c),
            lp: DirectForm1::new(lp_c),
            rng: 22222,
            env: 0.0,
            beep_left: 0,
            beep_phase: 0.0,
            cur_drive: 0.0,
            cur_mix: 0.0,
        }
    }

    pub(super) fn trigger_beep(&mut self, on: bool) {
        if on && self.beep_left == 0 {
            self.beep_left = BEEP_TOTAL;
            self.beep_phase = 0.0;
        }
    }

    fn next_noise(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x as f32 / (u32::MAX as f32)) * 2.0 - 1.0
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, drive: f32, mix: f32, noise_on: bool) -> f32 {
        self.cur_drive += (drive.clamp(0.0, 1.0) - self.cur_drive) * 0.002;
        self.cur_mix += (mix.clamp(0.0, 1.0) - self.cur_mix) * 0.002;
        if !enabled {
            self.beep_left = 0;
            return x;
        }
        let filtered = self.lp.run(self.hp.run(x));
        let g = 1.0 + self.cur_drive * 14.0;
        let mut y = (filtered * g).clamp(-0.89, 0.89);
        let a = x.abs();
        let blend = if a > self.env { 0.05 } else { 0.0005 };
        self.env += (a - self.env) * blend;
        let n = self.next_noise();
        if noise_on {
            let squelch = (self.env * 5.0).clamp(0.0, 1.0);
            y += n * 0.09 * squelch;
        }
        if self.beep_left > 0 {
            self.beep_phase += 1150.0 / 48000.0;
            let osc = (self.beep_phase * 2.0 * std::f64::consts::PI).sin() as f32;
            let t = self.beep_left as f32 / (BEEP_TOTAL as f32);
            y += osc * t.powf(1.2) * 0.45;
            self.beep_left -= 1;
        }
        x * (1.0 - self.cur_mix) + y * self.cur_mix
    }
}

struct CombFilter {
    buf: Vec<f32>,
    read: usize,
    write: usize,
    stored: f32,
}

impl CombFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len],
            read: 0,
            write: 0,
            stored: 0.0,
        }
    }

    pub(super) fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.read];
        self.stored = out * (1.0 - damp) + self.stored * damp;
        self.buf[self.write] = input + self.stored * feedback;
        self.read += 1;
        if self.read >= self.buf.len() {
            self.read = 0;
        }
        self.write += 1;
        if self.write >= self.buf.len() {
            self.write = 0;
        }
        out
    }
}

struct AllpassFilter {
    buf: Vec<f32>,
    read: usize,
    write: usize,
}

impl AllpassFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len],
            read: 0,
            write: 0,
        }
    }

    pub(super) fn process(&mut self, input: f32) -> f32 {
        let delayed = self.buf[self.read];
        self.buf[self.write] = input + delayed * 0.5;
        self.read += 1;
        if self.read >= self.buf.len() {
            self.read = 0;
        }
        self.write += 1;
        if self.write >= self.buf.len() {
            self.write = 0;
        }
        delayed - input
    }
}

pub(super) struct ReverbEffect {
    combs: Vec<CombFilter>,
    allpasses: Vec<AllpassFilter>,
    cur_mix: f32,
}

impl ReverbEffect {
    pub(super) fn new() -> Self {
        let comb_delays = [1215usize, 1293, 1390, 1476, 1548, 1623];
        let allpass_delays = [605usize, 480];
        Self {
            combs: comb_delays.iter().map(|&d| CombFilter::new(d)).collect(),
            allpasses: allpass_delays.iter().map(|&d| AllpassFilter::new(d)).collect(),
            cur_mix: 0.0,
        }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, room: f32, damping: f32, mix: f32) -> f32 {
        if !enabled {
            self.cur_mix = 0.0;
            return x;
        }
        let target = mix.clamp(0.0, 1.0);
        self.cur_mix += (target - self.cur_mix) * 0.002;
        let feedback = 0.72 + room.clamp(0.0, 1.0) * 0.26;
        let damp = damping.clamp(0.0, 1.0);
        let mut sum = 0.0f32;
        for c in &mut self.combs {
            sum += c.process(x, feedback, damp);
        }
        let mut y = sum * 0.25;
        for ap in &mut self.allpasses {
            y = ap.process(y);
        }
        y *= 0.9;
        x * (1.0 - self.cur_mix) + y * self.cur_mix
    }
}

pub struct BrickwallLimiter {
    ceiling: f32,
    gain: f32,
    release_coeff: f32,
}

impl BrickwallLimiter {
    pub fn new() -> Self {
        Self {
            ceiling: db_to_linear(-0.5),
            gain: 1.0,
            release_coeff: time_coeff(50.0),
        }
    }

    pub fn process_sample(&mut self, x: f32) -> f32 {
        let peak = x.abs();
        let target = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
        if target < self.gain {
            self.gain = target;
        } else {
            self.gain = self.release_coeff * self.gain + (1.0 - self.release_coeff) * target;
        }
        x * self.gain
    }

    pub fn process_block(&mut self, block: &mut [f32]) {
        for s in block.iter_mut() {
            *s = self.process_sample(*s);
        }
    }
}

pub(super) struct Distortion {
    cur_drive: f32,
    cur_mix: f32,
    lp: DirectForm1<f32>,
    dc: f32,
}

impl Distortion {
    pub(super) fn new() -> Self {
        let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
        let lp_c = Coefficients::<f32>::from_params(Type::LowPass, fs, Hertz::<f32>::from_hz(6800.0_f32).unwrap(), Q_BUTTERWORTH_F32).unwrap_or(IDENTITY);
        Self { cur_drive: 0.5, cur_mix: 0.8, lp: DirectForm1::new(lp_c), dc: 0.0 }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, mode: f32, drive: f32, mix: f32) -> f32 {
        if !enabled {
            return x;
        }
        let m = mode.round() as i32;
        if m <= 0 {
            return x;
        }
        self.cur_drive += (drive.clamp(0.0, 1.0) - self.cur_drive) * 0.002;
        self.cur_mix += (mix.clamp(0.0, 1.0) - self.cur_mix) * 0.002;
        let d = self.cur_drive;
        let pre_gain = 1.5 + d.powf(1.3) * 22.0;
        let a = x * pre_gain;
        let mut wet = match m {
            1 => {
                let bias = 0.06 + 0.09 * d;
                ((a + bias).tanh() - bias.tanh()) * 1.08
            }
            2 => (a * 0.58).clamp(-0.85, 0.85) * 1.1764706,
            3 => (a * 1.9).sin() * 0.92,
            4 => {
                let rect = (a * 0.55).abs().min(1.0);
                self.dc += (rect - self.dc) * 0.002;
                (rect - self.dc) * 2.1
            }
            _ => x,
        };
        let base = match m {
            1 => 0.82,
            2 => 0.64,
            3 => 0.78,
            4 => 1.02,
            _ => 1.0,
        };
        wet *= base / (1.0 + d * 0.35);
        wet = wet.clamp(-1.0, 1.0);
        let wet = self.lp.run(wet).clamp(-1.0, 1.0);
        x * (1.0 - self.cur_mix) + wet * self.cur_mix
    }
}

pub(super) struct Bitcrusher {
    held: f32,
    counter: u32,
    lp: DirectForm1<f32>,
}

impl Bitcrusher {
    pub(super) fn new() -> Self {
        let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
        let lp_c = Coefficients::<f32>::from_params(Type::LowPass, fs, Hertz::<f32>::from_hz(4500.0_f32).unwrap(), Q_BUTTERWORTH_F32).unwrap_or(IDENTITY);
        Self { held: 0.0, counter: 0, lp: DirectForm1::new(lp_c) }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, bits: f32, downsample: f32) -> f32 {
        if !enabled {
            return x;
        }
        let ds = (downsample.round() as u32).clamp(1, 24);
        if self.counter == 0 {
            let bits_i = (bits.round() as u32).clamp(2, 16);
            let levels = (1u32 << bits_i) as f32;
            let step = 2.0 / levels;
            self.held = ((x / step).round() * step).clamp(-1.0, 1.0);
        }
        self.counter += 1;
        if self.counter >= ds {
            self.counter = 0;
        }
        self.lp.run(self.held)
    }
}

pub(super) struct RingMod {
    phase: f64,
    cur_freq: f64,
    cur_mix: f32,
}

impl RingMod {
    pub(super) fn new() -> Self {
        Self { phase: 0.0, cur_freq: 220.0, cur_mix: 0.5 }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, freq: f32, mix: f32) -> f32 {
        if !enabled {
            return x;
        }
        self.cur_freq += (freq.clamp(20.0, 1200.0) as f64 - self.cur_freq) * 0.002;
        self.cur_mix += (mix.clamp(0.0, 1.0) - self.cur_mix) * 0.002;
        self.phase = (self.phase + self.cur_freq / SAMPLE_RATE as f64).rem_euclid(1.0);
        let carrier = (2.0 * std::f64::consts::TAU * self.phase).sin() as f32;
        let wet = x * carrier * 1.6;
        x * (1.0 - self.cur_mix) + wet * self.cur_mix
    }
}
