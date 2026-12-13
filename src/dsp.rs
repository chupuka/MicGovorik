use crate::state::{
    db_to_linear, eq_coefficients, linear_to_db, Biquad as EqCoeffs, EqBand, EqKind,
    Meters, SharedParams, DEFAULT_BANDS, SAMPLE_RATE,
};
use biquad::{Biquad, Coefficients, DirectForm1, Hertz, Type, Q_BUTTERWORTH_F32};
use crate::calibration::CalibrationSession;
use nnnoiseless::DenoiseState;
use std::sync::atomic::Ordering;

const IDENTITY: Coefficients<f32> = Coefficients { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
const RN_FRAME: usize = 480;

#[derive(Clone, Copy, PartialEq)]
enum BandKind {
    HighPass,
}

fn make_coeffs(kind: BandKind, freq: f32, _gain_db: f32, q: f32) -> Coefficients<f32> {
    let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
    let f0 = Hertz::<f32>::from_hz(freq.max(1.0)).unwrap();
    let filter_type = match kind {
        BandKind::HighPass => Type::HighPass,
    };
    Coefficients::<f32>::from_params(filter_type, fs, f0, q).unwrap_or(IDENTITY)
}

struct Band {
    filter: DirectForm1<f32>,
    enabled: bool,
    freq_bits: u32,
    gain_bits: u32,
    q_bits: u32,
    ready: bool,
}

impl Band {
    fn new() -> Self {
        Self {
            filter: DirectForm1::new(IDENTITY),
            enabled: false,
            freq_bits: 0,
            gain_bits: 0,
            q_bits: 0,
            ready: false,
        }
    }

    fn update(&mut self, kind: BandKind, enabled: bool, freq: f32, gain_db: f32, q: f32) {
        let fb = freq.to_bits();
        let gb = gain_db.to_bits();
        let qb = q.to_bits();
        if self.ready && self.enabled == enabled && self.freq_bits == fb && self.gain_bits == gb && self.q_bits == qb {
            return;
        }
        let coeffs = if enabled { make_coeffs(kind, freq, gain_db, q) } else { IDENTITY };
        self.filter.update_coefficients(coeffs);
        self.enabled = enabled;
        self.freq_bits = fb;
        self.gain_bits = gb;
        self.q_bits = qb;
        self.ready = true;
    }
}

#[derive(Clone, Copy)]
struct EqBiquadState {
    z1: f64,
    z2: f64,
}

impl EqBiquadState {
    fn process(&mut self, x: f64, c: EqCoeffs) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }
}

struct Equalizer {
    current: [EqBand; 5],
    states: [EqBiquadState; 5],
    coefficients: [EqCoeffs; 5],
    count: u32,
}

impl Equalizer {
    fn new() -> Self {
        let current = DEFAULT_BANDS.map(|b| b.sanitized());
        Self {
            coefficients: eq_coefficients(&current),
            current,
            states: [EqBiquadState { z1: 0.0, z2: 0.0 }; 5],
            count: 0,
        }
    }

    fn process(&mut self, x: f32, targets: &[EqBand; 5]) -> f32 {
        if self.count % 16 == 0 {
            let alpha = 1.0 - (-(16.0 / 48_000.0) / 0.020_f64).exp();
            for i in 0..5 {
                let target = targets[i].sanitized();
                let cur = &mut self.current[i];
                cur.enabled = target.enabled;
                cur.frequency *= (alpha * (target.frequency / cur.frequency).ln()).exp();
                cur.gain_db += alpha * (target.gain_db - cur.gain_db);
                cur.width *= (alpha * (target.width / cur.width).ln()).exp();
            }
            self.coefficients = eq_coefficients(&self.current);
        }
        self.count = self.count.wrapping_add(1);
        let mut v = f64::from(x);
        for i in 0..5 {
            v = self.states[i].process(v, self.coefficients[i]);
        }
        v as f32
    }
}

struct VoiceParams {
    enabled: bool,
    mix: f32,
    gate_enabled: bool,
    open_db: f32,
    agc_enabled: bool,
    agc_target_db: f32,
    dfn3: bool,
    atten_lim_db: f32,
}

struct PendingFrame {
    dry: [f32; RN_FRAME],
    wet: [f32; RN_FRAME],
    input_db: f32,
    open: bool,
    wet_cap: f32,
    vad: f32,
}

struct NoiseMix {
    state: Box<DenoiseState<'static>>,
    delayed_dry: [f32; RN_FRAME],
    has_delayed: bool,
    pending: Option<PendingFrame>,
    detector_power: f32,
    gate_state: bool,
    below_ms: u32,
    gate_gain: f32,
    agc_db: f32,
    wet_gain: f32,
    vad: f32,
    gate_open: bool,
    agc_hold_frames: u32,
    dfn3: Option<crate::dfn3::Dfn3Bridge>,
    dfn3_last_try: Option<std::time::Instant>,
}

impl NoiseMix {
    fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            delayed_dry: [0.0; RN_FRAME],
            has_delayed: false,
            pending: None,
            detector_power: 0.0,
            gate_state: false,
            below_ms: 0,
            gate_gain: 0.001,
            agc_db: 0.0,
            wet_gain: 0.0,
            vad: 0.0,
            gate_open: false,
            agc_hold_frames: 0,
            dfn3: None,
            dfn3_last_try: None,
        }
    }

    fn reset(&mut self) {
        self.delayed_dry = [0.0; RN_FRAME];
        self.has_delayed = false;
        self.pending = None;
        self.detector_power = 0.0;
        self.gate_state = false;
        self.below_ms = 0;
        self.gate_gain = 0.001;
        self.agc_db = 0.0;
        self.wet_gain = 0.0;
        self.vad = 0.0;
        self.gate_open = false;
        self.agc_hold_frames = 0;
    }

    fn detector_step(&mut self, dry_power: f32, open_db: f32, close_db: f32) -> f32 {
        let attack = 1.0 - (-0.010_f32 / 0.010_f32).exp();
        let release = 1.0 - (-0.010_f32 / 0.080_f32).exp();
        let alpha = if dry_power > self.detector_power { attack } else { release };
        self.detector_power += alpha * (dry_power - self.detector_power);
        let detector_db = 10.0 * self.detector_power.max(1.0e-12).log10();
        let was_open = self.gate_state;
        if !self.gate_state {
            self.below_ms = 0;
            if detector_db >= open_db {
                self.gate_state = true;
            }
        } else if detector_db < close_db {
            self.below_ms = self.below_ms.saturating_add(10);
            if self.below_ms >= 250 {
                self.gate_state = false;
                self.below_ms = 0;
            }
        } else {
            self.below_ms = 0;
        }
        if !was_open && self.gate_state {
            self.agc_hold_frames = 25;
        } else if self.agc_hold_frames > 0 {
            self.agc_hold_frames -= 1;
        }
        10.0 * dry_power.max(1.0e-12).log10()
    }

    fn process_frame(&mut self, frame: &mut [f32], vp: &VoiceParams) {
        let n = frame.len().min(RN_FRAME);
        if n == 0 {
            return;
        }
        let mut input = [0.0f32; RN_FRAME];
        input[..n].copy_from_slice(&frame[..n]);
        if !vp.agc_enabled {
            self.agc_db = 0.0;
        }
        let open_db = vp.open_db.clamp(-70.0, -10.0);
        let close_db = open_db - 6.0;
        let gate_attack = 1.0 - (-(1.0_f32 / 48_000.0) / 0.005_f32).exp();
        let gate_release = 1.0 - (-(1.0_f32 / 48_000.0) / 0.060_f32).exp();
        let agc_down = 1.0 - (-0.010_f32 / 0.080_f32).exp();
        let agc_up = 1.0 - (-0.010_f32 / 1.500_f32).exp();
        let agc_decay = 1.0 - (-0.010_f32 / 0.400_f32).exp();
        let user_mix = vp.mix.clamp(0.0, 1.0);
        if !vp.enabled {
            self.pending = None;
            self.has_delayed = false;
            self.delayed_dry = [0.0; RN_FRAME];
            self.wet_gain = 0.0;
            self.vad = 0.0;
            let mut dry_power = 0.0f32;
            for i in 0..RN_FRAME {
                dry_power += input[i] * input[i];
            }
            dry_power /= RN_FRAME as f32;
            let input_db = self.detector_step(dry_power, open_db, close_db);
            let agc_start = db_to_linear(self.agc_db);
            if vp.agc_enabled {
                if self.gate_state {
                    if input_db >= -50.0 {
                        let target_db = (vp.agc_target_db - input_db).clamp(-12.0, 12.0);
                        let rise_blocked = input_db < open_db + 4.0;
                        if target_db <= self.agc_db || (self.agc_hold_frames == 0 && !rise_blocked) {
                            let alpha = if target_db < self.agc_db { agc_down } else { agc_up };
                            self.agc_db += alpha * (target_db - self.agc_db);
                        }
                    }
                } else {
                    self.agc_db += agc_decay * (0.0 - self.agc_db);
                }
            }
            let agc_end = db_to_linear(self.agc_db);
            self.gate_open = self.gate_state;
            for i in 0..n {
                let t = (i + 1) as f32 / RN_FRAME as f32;
                let agc_lin = if vp.agc_enabled { agc_start + t * (agc_end - agc_start) } else { 1.0 };
                if vp.gate_enabled {
                    let gate_target = if self.gate_state { 1.0 } else { 0.001 };
                    let ga = if gate_target > self.gate_gain { gate_attack } else { gate_release };
                    self.gate_gain += ga * (gate_target - self.gate_gain);
                } else {
                    self.gate_gain = 1.0;
                }
                frame[i] = input[i] * self.gate_gain * agc_lin;
            }
            return;
        }
        if !self.has_delayed {
            self.delayed_dry = input;
            self.has_delayed = true;
            for s in frame[..n].iter_mut() {
                *s = 0.0;
            }
            self.vad = 0.0;
            return;
        }
        let dry = self.delayed_dry;
        self.delayed_dry = input;
        let mut wet = [0.0f32; RN_FRAME];
        let mut vad_now = 0.0f32;
        let mut dfn3_used = false;
        if vp.dfn3 {
            wet.copy_from_slice(&dry);
            if let Some(bridge) = &mut self.dfn3 {
                if bridge.available.load(Ordering::Relaxed) {
                    bridge.set_atten_db(vp.atten_lim_db);
                    let mut frame_in = [0.0f32; crate::dfn3::DFN3_FRAME];
                    frame_in.copy_from_slice(&input);
                    let _ = bridge.push_frame(&frame_in);
                    let mut frame_out = [0.0f32; crate::dfn3::DFN3_FRAME];
                    if bridge.pop_frame(&mut frame_out) {
                        wet.copy_from_slice(&frame_out);
                        dfn3_used = true;
                    }
                }
            }
        }
        if !dfn3_used {
            let mut pcm = [0.0f32; RN_FRAME];
            for i in 0..RN_FRAME {
                pcm[i] = input[i].clamp(-1.0, 1.0) * 32768.0;
            }
            vad_now = self.state.process_frame(&mut wet, &pcm);
            for s in wet.iter_mut() {
                *s /= 32768.0;
            }
        }
        let mut dry_power = 0.0f32;
        let mut residual_power = 0.0f32;
        for i in 0..RN_FRAME {
            let residual = wet[i] - dry[i];
            dry_power += dry[i] * dry[i];
            residual_power += residual * residual;
        }
        dry_power /= RN_FRAME as f32;
        residual_power /= RN_FRAME as f32;
        let input_db = self.detector_step(dry_power, open_db, close_db);
        let rho = 1.0 - 10.0_f32.powf(-1.0 / 20.0);
        let wet_cap = if self.gate_state && input_db >= open_db + 6.0 {
            (rho * (dry_power / residual_power.max(1.0e-20)).sqrt()).min(user_mix)
        } else {
            user_mix
        };
        let current = PendingFrame {
            dry,
            wet,
            input_db,
            open: self.gate_state,
            wet_cap,
            vad: vad_now,
        };
        let Some(done) = self.pending.replace(current) else {
            for s in frame[..n].iter_mut() {
                *s = 0.0;
            }
            self.vad = 0.0;
            return;
        };
        let wet_start = self.wet_gain;
        let wet_end = (self.wet_gain + 0.04).min(done.wet_cap).min(wet_cap);
        let agc_start = db_to_linear(self.agc_db);
        if vp.agc_enabled {
            if done.open {
                if done.input_db >= -50.0 {
                    let target_db = (vp.agc_target_db - done.input_db).clamp(-12.0, 12.0);
                    let rise_blocked = done.input_db < open_db + 4.0;
                    if target_db <= self.agc_db || (self.agc_hold_frames == 0 && !rise_blocked) {
                        let alpha = if target_db < self.agc_db { agc_down } else { agc_up };
                        self.agc_db += alpha * (target_db - self.agc_db);
                    }
                }
            } else {
                self.agc_db += agc_decay * (0.0 - self.agc_db);
            }
        }
        let agc_end = db_to_linear(self.agc_db);
        self.vad = done.vad;
        self.gate_open = done.open;
        for i in 0..n {
            let t = (i + 1) as f32 / RN_FRAME as f32;
            let mix = wet_start + t * (wet_end - wet_start);
            let agc_lin = if vp.agc_enabled { agc_start + t * (agc_end - agc_start) } else { 1.0 };
            if vp.gate_enabled {
                let gate_target = if done.open { 1.0 } else { 0.001 };
                let ga = if gate_target > self.gate_gain { gate_attack } else { gate_release };
                self.gate_gain += ga * (gate_target - self.gate_gain);
            } else {
                self.gate_gain = 1.0;
            }
            let mixed = done.dry[i] + mix * (done.wet[i] - done.dry[i]);
            frame[i] = mixed * self.gate_gain * agc_lin;
        }
        self.wet_gain = wet_end;
    }
}

struct Compressor {
    env: f32,
    gr_db: f32,
}

impl Compressor {
    fn new() -> Self {
        Self { env: 0.0, gr_db: 0.0 }
    }

    fn process(&mut self, x: f32, enabled: bool, thr_db: f32, ratio: f32, atk_c: f32, rel_c: f32, makeup_lin: f32) -> f32 {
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

struct PitchShifter {
    buf: Vec<f32>,
    write_pos: usize,
    phase: f64,
    cur_semi: f32,
    cur_mix: f32,
}

impl PitchShifter {
    fn new() -> Self {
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

    fn process(&mut self, x: f32, enabled: bool, semitones: f32, mix: f32) -> f32 {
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

struct Saturation {
    pre: DirectForm1<f32>,
    post: DirectForm1<f32>,
    dc: f32,
    cur_drive: f32,
    cur_mix: f32,
}

impl Saturation {
    fn new() -> Self {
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

    fn process(&mut self, x: f32, enabled: bool, drive: f32, mix: f32) -> f32 {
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

struct RadioEffect {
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
    fn new() -> Self {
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

    fn trigger_beep(&mut self, on: bool) {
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

    fn process(&mut self, x: f32, enabled: bool, drive: f32, mix: f32, noise_on: bool) -> f32 {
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

    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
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

    fn process(&mut self, input: f32) -> f32 {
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

struct ReverbEffect {
    combs: Vec<CombFilter>,
    allpasses: Vec<AllpassFilter>,
    cur_mix: f32,
}

impl ReverbEffect {
    fn new() -> Self {
        let comb_delays = [1215usize, 1293, 1390, 1476, 1548, 1623];
        let allpass_delays = [605usize, 480];
        Self {
            combs: comb_delays.iter().map(|&d| CombFilter::new(d)).collect(),
            allpasses: allpass_delays.iter().map(|&d| AllpassFilter::new(d)).collect(),
            cur_mix: 0.0,
        }
    }

    fn process(&mut self, x: f32, enabled: bool, room: f32, damping: f32, mix: f32) -> f32 {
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

fn time_coeff(ms: f32) -> f32 {
    let samples = ms.max(0.01) * 0.001 * (SAMPLE_RATE as f32);
    (-1.0 / samples).exp()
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


pub struct Processor {
    rn: NoiseMix,
    hp: Band,
    calib_hp: Band,
    calib: Option<CalibrationSession>,
    eq: Equalizer,
    comp: Compressor,
    pitch: PitchShifter,
    saturation: Saturation,
    radio: RadioEffect,
    reverb: ReverbEffect,
    prev_gate_open: bool,
}

impl Processor {
    pub fn new() -> Self {
        Self {
            rn: NoiseMix::new(),
            hp: Band::new(),
            calib_hp: Band::new(),
            calib: None,
            eq: Equalizer::new(),
            comp: Compressor::new(),
            pitch: PitchShifter::new(),
            saturation: Saturation::new(),
            radio: RadioEffect::new(),
            reverb: ReverbEffect::new(),
            prev_gate_open: false,
        }
    }

    pub fn process_block(&mut self, input: &[f32], output: &mut [f32], shared: &SharedParams, meters: &Meters) {
        let p = shared.snapshot();
        let mut in_peak = 0.0f32;
        let mut out_peak = 0.0f32;
        if p.bypass {
            for (slot, &s) in output.iter_mut().zip(input.iter()) {
                in_peak = in_peak.max(s.abs());
                *slot = s;
            }
            out_peak = in_peak;
            self.rn.reset();
            self.comp.gr_db = 0.0;
            self.prev_gate_open = false;
            meters.input_peak.store(in_peak.to_bits(), Ordering::Relaxed);
            meters.output_peak.store(out_peak.to_bits(), Ordering::Relaxed);
            meters.gain_reduction_db.store(0.0f32.to_bits(), Ordering::Relaxed);
            meters.agc_gain_db.store(0.0f32.to_bits(), Ordering::Relaxed);
            meters.noise_vad.store(0.0f32.to_bits(), Ordering::Relaxed);
            meters.gate_open.store(false, Ordering::Relaxed);
            return;
        }
        self.hp.update(BandKind::HighPass, p.hp_enabled, p.hp_freq, 0.0, Q_BUTTERWORTH_F32);
        self.calib_hp.update(BandKind::HighPass, p.hp_enabled, p.hp_freq, 0.0, Q_BUTTERWORTH_F32);
        let calib_cmd = meters.calib_command.load(Ordering::Relaxed);
        if calib_cmd == 1 {
            self.calib = Some(CalibrationSession::new());
            meters.calib_command.store(0, Ordering::Relaxed);
            meters.calib_status.store(1, Ordering::Relaxed);
            meters.calib_error.store(0, Ordering::Relaxed);
        } else if calib_cmd == 2 {
            self.calib = None;
            meters.calib_command.store(0, Ordering::Relaxed);
            meters.calib_status.store(0, Ordering::Relaxed);
        }
        let in_gain = db_to_linear(p.input_gain_db);
        let comp_atk = time_coeff(p.comp_attack_ms);
        let comp_rel = time_coeff(p.comp_release_ms);
        let makeup = db_to_linear(p.comp_makeup_db);
        if p.denoiser_kind > 0.5 {
            let bridge_failed = self.rn.dfn3.as_ref().map(|b| b.failed.load(Ordering::Relaxed)).unwrap_or(false);
            if bridge_failed {
                self.rn.dfn3 = None;
            }
            if self.rn.dfn3.is_none() && crate::state::dfn3_model_exists() {
                let retry_due = match self.rn.dfn3_last_try {
                    Some(at) => at.elapsed() >= std::time::Duration::from_secs(5),
                    None => true,
                };
                if retry_due {
                    self.rn.dfn3_last_try = Some(std::time::Instant::now());
                    self.rn.dfn3 = Some(crate::dfn3::Dfn3Bridge::spawn(crate::state::dfn3_model_path()));
                }
            }
        }
        let vp = VoiceParams {
            enabled: p.noise_enabled,
            mix: p.noise_mix,
            gate_enabled: p.gate_enabled,
            open_db: p.gate_threshold_db,
            agc_enabled: p.agc_enabled,
            agc_target_db: p.agc_target_db,
            dfn3: p.denoiser_kind > 0.5,
            atten_lim_db: p.atten_lim_db,
        };
        let targets: [EqBand; 5] = [
            EqBand { kind: EqKind::LowShelf, frequency: f64::from(p.low_shelf_freq), gain_db: f64::from(p.low_shelf_gain_db), width: f64::from(p.low_shelf_s), enabled: p.low_shelf_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(p.lowmid_freq), gain_db: f64::from(p.lowmid_gain_db), width: f64::from(p.lowmid_q), enabled: p.lowmid_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(p.mid_freq), gain_db: f64::from(p.mid_gain_db), width: f64::from(p.mid_q), enabled: p.mid_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(p.presence_freq), gain_db: f64::from(p.presence_gain_db), width: f64::from(p.presence_q), enabled: p.presence_enabled },
            EqBand { kind: EqKind::HighShelf, frequency: f64::from(p.high_shelf_freq), gain_db: f64::from(p.high_shelf_gain_db), width: f64::from(p.high_shelf_s), enabled: p.high_shelf_enabled },
        ];
        let mut chunk_in = [0.0f32; RN_FRAME];
        let mut chunk_out = [0.0f32; RN_FRAME];
        for (c_in, c_out) in input.chunks_exact(RN_FRAME).zip(output.chunks_exact_mut(RN_FRAME)) {
            for i in 0..RN_FRAME {
                in_peak = in_peak.max(c_in[i].abs());
                chunk_in[i] = c_in[i] * in_gain;
            }
            if self.calib.is_some() {
                let mut calib_power = 0.0f64;
                let mut calib_peak = 0.0f32;
                for i in 0..RN_FRAME {
                    let mut v = c_in[i];
                    if p.hp_enabled {
                        v = self.calib_hp.filter.run(v);
                    }
                    calib_power += f64::from(v) * f64::from(v);
                    calib_peak = calib_peak.max(v.abs());
                }
                let calib_rms_db = 10.0 * (calib_power / RN_FRAME as f64).max(1.0e-12).log10();
                let outcome = self.calib.as_mut().unwrap().push_frame(calib_rms_db, f64::from(calib_peak));
                match outcome {
                    Some(Ok(result)) => {
                        self.calib = None;
                        meters.calib_input_gain_db.store((result.input_gain_db as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_gate_open_db.store((result.gate_open_db as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_gate_close_db.store((result.gate_close_db as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_noise_mix.store((result.noise_mix as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_agc_target_db.store((result.agc_target_db as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_snr_db.store((result.snr_db as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_noise_p90.store((result.noise_p90 as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_high_pass_hz.store((result.high_pass_hz as f32).to_bits(), Ordering::Relaxed);
                        meters.calib_error.store(0, Ordering::Relaxed);
                        meters.calib_status.store(3, Ordering::Relaxed);
                    }
                    Some(Err(err)) => {
                        self.calib = None;
                        meters.calib_error.store(err.code(), Ordering::Relaxed);
                        meters.calib_status.store(4, Ordering::Relaxed);
                    }
                    None => {
                        let phase = self.calib.as_ref().unwrap().phase();
                        meters.calib_status.store(phase, Ordering::Relaxed);
                    }
                }
            }
            self.rn.process_frame(&mut chunk_in, &vp);
            if self.prev_gate_open && !self.rn.gate_open && p.radio_enabled && p.radio_roger {
                self.radio.trigger_beep(true);
            }
            self.prev_gate_open = self.rn.gate_open;
            for i in 0..RN_FRAME {
                let mut x = chunk_in[i];
                x = self.hp.filter.run(x);
                x = self.eq.process(x, &targets);
                x = self.pitch.process(x, p.pitch_enabled, p.pitch_semitones, p.pitch_mix);
                x = self.saturation.process(x, p.saturation_enabled, p.saturation_drive, p.saturation_mix);
                x = self.radio.process(x, p.radio_enabled, p.radio_drive, p.radio_mix, p.radio_noise);
                x = self.comp.process(x, p.comp_enabled, p.comp_threshold_db, p.comp_ratio, comp_atk, comp_rel, makeup);
                x = self.reverb.process(x, p.reverb_enabled, p.reverb_room_size, p.reverb_damping, p.reverb_mix);
                out_peak = out_peak.max(x.abs());
                chunk_out[i] = x;
            }
            c_out.copy_from_slice(&chunk_out);
        }
        let rem = input.len() % RN_FRAME;
        if rem > 0 {
            let tail_in = &input[input.len() - rem..];
            let tail_start = output.len() - rem;
            let tail_out = &mut output[tail_start..];
            for (slot, &raw) in tail_out.iter_mut().zip(tail_in.iter()) {
                in_peak = in_peak.max(raw.abs());
                *slot = 0.0;
            }
        }
        meters.input_peak.store(in_peak.to_bits(), Ordering::Relaxed);
        meters.output_peak.store(out_peak.to_bits(), Ordering::Relaxed);
        meters.gain_reduction_db.store(self.comp.gr_db.to_bits(), Ordering::Relaxed);
        meters.agc_gain_db.store(self.rn.agc_db.to_bits(), Ordering::Relaxed);
        meters.noise_vad.store(self.rn.vad.to_bits(), Ordering::Relaxed);
        meters.gate_open.store(self.rn.gate_open, Ordering::Relaxed);
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Config;

    fn voice_params(enabled: bool, mix: f32) -> VoiceParams {
        VoiceParams {
            enabled,
            mix,
            gate_enabled: false,
            open_db: -42.0,
            agc_enabled: false,
            agc_target_db: -18.0,
            dfn3: false,
            atten_lim_db: 100.0,
        }
    }

    #[test]
    fn limiter_never_exceeds_ceiling_and_recovers() {
        let mut lim = BrickwallLimiter::new();
        let ceiling = db_to_linear(-0.5);
        let mut block = vec![0.0f32; 480];
        block[0] = 10.0;
        block[1] = -10.0;
        block[2] = 0.5;
        block[3] = -0.5;
        lim.process_block(&mut block);
        for &s in &block {
            assert!(s.abs() <= ceiling + 1.0e-6);
        }
        let mut silence = vec![0.0f32; 48000];
        lim.process_block(&mut silence);
        let recovered = lim.process_sample(0.5);
        assert!(recovered > 0.45);
    }

    #[test]
    fn rn_dry_mix_is_frame_aligned() {
        let mut rn = NoiseMix::new();
        let vp = voice_params(true, 0.0);
        let mut out = Vec::new();
        for f in 0..5usize {
            let v = (f as f32) * 0.1;
            let mut frame = [v; RN_FRAME];
            rn.process_frame(&mut frame, &vp);
            out.extend_from_slice(&frame);
        }
        assert!(out[0].abs() < 1.0e-6);
        assert!(out[479].abs() < 1.0e-6);
        assert!(out[1439].abs() < 1.0e-6);
        assert!((out[1440] - 0.1).abs() < 1.0e-4);
        assert!((out[1919] - 0.1).abs() < 1.0e-4);
        assert!((out[1920] - 0.2).abs() < 1.0e-4);
    }

    #[test]
    fn rn_wet_finite_and_disabled_passes_dry() {
        let mut rn = NoiseMix::new();
        let off = voice_params(false, 1.0);
        let mut dry = [0.25f32; RN_FRAME];
        rn.process_frame(&mut dry, &off);
        assert!(dry.iter().all(|&s| (s - 0.25).abs() < 1.0e-6));
        let on = voice_params(true, 1.0);
        let mut wet = [0.25f32; RN_FRAME];
        for _ in 0..4 {
            rn.process_frame(&mut wet, &on);
            wet.copy_from_slice(&[0.25f32; RN_FRAME]);
        }
        assert!(wet.iter().all(|s| s.is_finite()));
        let mut rn_fresh = NoiseMix::new();
        let mut silence = [0.0f32; RN_FRAME];
        rn_fresh.process_frame(&mut silence, &on);
        assert!(silence.iter().all(|&s| s.abs() < 1.0e-4));
    }

    #[test]
    fn disabled_effects_are_hard_bypass() {
        let mut pitch = PitchShifter::new();
        let mut sat = Saturation::new();
        let mut radio = RadioEffect::new();
        let mut reverb = ReverbEffect::new();
        let mut comp = Compressor::new();
        for n in 0..4800 {
            let x = 0.6f32 * (n as f32 * 0.02).sin();
            let _ = pitch.process(x, true, 5.0, 1.0);
            assert_eq!(pitch.process(x, true, 0.0, 1.0), x);
            assert_eq!(pitch.process(x, true, 0.005, 1.0), x);
            assert_eq!(pitch.process(x, false, 5.0, 1.0), x);
            assert_eq!(sat.process(x, false, 0.9, 1.0), x);
            assert_eq!(radio.process(x, false, 0.9, 1.0, true), x);
            assert_eq!(reverb.process(x, false, 0.9, 0.5, 0.8), x);
            assert_eq!(comp.process(x, false, -10.0, 4.0, 0.99, 0.99, 2.0), x);
        }
    }

    #[test]
    fn steady_tone_has_no_level_dips() {
        let shared = SharedParams::new(&Config::default());
        let meters = Meters::new();
        let mut proc = Processor::new();
        let amplitude = 2.0_f64.sqrt() * 10.0_f64.powf(-24.0 / 20.0);
        let mut levels: Vec<f64> = Vec::new();
        let mut input = [0.0f32; RN_FRAME];
        let mut output = [0.0f32; RN_FRAME];
        for frame_index in 0..1000usize {
            for i in 0..RN_FRAME {
                let n = frame_index * RN_FRAME + i;
                let phase = std::f64::consts::TAU * 200.0 * n as f64 / 48_000.0;
                input[i] = (amplitude * phase.sin()) as f32;
            }
            proc.process_block(&input, &mut output, &shared, &meters);
            let mut power = 0.0f64;
            for &s in &output {
                power += f64::from(s) * f64::from(s);
            }
            power /= RN_FRAME as f64;
            levels.push(10.0 * power.max(1.0e-12).log10());
        }
        let settled = &levels[500..];
        let lo = settled.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = settled.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert!(hi - lo < 1.0, "settled range lo={lo} hi={hi}");
        let mean: f64 = settled.iter().sum::<f64>() / settled.len() as f64;
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (k, &level) in settled.iter().enumerate() {
            let angle = std::f64::consts::TAU * 2.0 * k as f64 / 100.0;
            re += (level - mean) * angle.cos();
            im -= (level - mean) * angle.sin();
        }
        let modulation = 2.0 * re.hypot(im) / settled.len() as f64;
        assert!(modulation < 0.2, "2 Hz modulation={modulation}");
    }
}
