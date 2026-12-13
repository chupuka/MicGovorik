use crate::state::{db_to_linear, linear_to_db, DspParams, Meters, SharedParams, SAMPLE_RATE};
use biquad::{Biquad, Coefficients, DirectForm1, Hertz, Type, Q_BUTTERWORTH_F32};
use nnnoiseless::DenoiseState;
use std::sync::atomic::Ordering;

const IDENTITY: Coefficients<f32> = Coefficients { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
const RN_FRAME: usize = 480;

#[derive(Clone, Copy, PartialEq)]
enum BandKind {
    HighPass,
    LowShelf,
    Peaking,
    HighShelf,
}

fn make_coeffs(kind: BandKind, freq: f32, gain_db: f32, q: f32) -> Coefficients<f32> {
    let fs = Hertz::<f32>::from_hz(SAMPLE_RATE as f32).unwrap();
    let f0 = Hertz::<f32>::from_hz(freq.max(1.0)).unwrap();
    let filter_type = match kind {
        BandKind::HighPass => Type::HighPass,
        BandKind::LowShelf => Type::LowShelf(gain_db),
        BandKind::Peaking => Type::PeakingEQ(gain_db),
        BandKind::HighShelf => Type::HighShelf(gain_db),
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

struct EqState {
    hp: Band,
    low: Band,
    mid: Band,
    high: Band,
}

impl EqState {
    fn new() -> Self {
        Self { hp: Band::new(), low: Band::new(), mid: Band::new(), high: Band::new() }
    }

    fn update(&mut self, p: &DspParams) {
        self.hp.update(BandKind::HighPass, p.hp_enabled, p.hp_freq, 0.0, Q_BUTTERWORTH_F32);
        self.low.update(BandKind::LowShelf, p.low_shelf_enabled, 120.0, p.low_shelf_gain_db, Q_BUTTERWORTH_F32);
        self.mid.update(BandKind::Peaking, p.mid_enabled, p.mid_freq, p.mid_gain_db, p.mid_q);
        self.high.update(BandKind::HighShelf, p.high_shelf_enabled, 6000.0, p.high_shelf_gain_db, Q_BUTTERWORTH_F32);
    }

    fn process_hp(&mut self, x: f32) -> f32 {
        self.hp.filter.run(x)
    }

    fn process_bands(&mut self, mut x: f32) -> f32 {
        x = self.low.filter.run(x);
        x = self.mid.filter.run(x);
        x = self.high.filter.run(x);
        x
    }
}

struct RnDenoise {
    state: Box<DenoiseState<'static>>,
    in_buf: [f32; RN_FRAME],
    out_buf: [f32; RN_FRAME],
    vad: f32,
}

impl RnDenoise {
    fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            in_buf: [0.0; RN_FRAME],
            out_buf: [0.0; RN_FRAME],
            vad: 0.0,
        }
    }

    fn reset(&mut self) {
        self.vad = 0.0;
    }

    fn process_block(&mut self, frame: &mut [f32], enabled: bool, mix: f32) {
        if !enabled {
            self.vad = 0.0;
            return;
        }
        let n = frame.len().min(RN_FRAME);
        for i in 0..n {
            self.in_buf[i] = frame[i].clamp(-1.0, 1.0) * 32767.0;
        }
        for i in n..RN_FRAME {
            self.in_buf[i] = 0.0;
        }
        self.vad = self.state.process_frame(&mut self.out_buf, &self.in_buf);
        let m = mix.clamp(0.0, 1.0);
        for i in 0..n {
            let wet = self.out_buf[i] / 32767.0;
            let dry = self.in_buf[i] / 32767.0;
            frame[i] = dry * (1.0 - m) + wet * m;
        }
    }
}

struct Gate {
    env: f32,
    gain: f32,
    open: bool,
    hold: u32,
}

impl Gate {
    fn new() -> Self {
        Self { env: 0.0, gain: 1.0, open: false, hold: 0 }
    }

    fn process(&mut self, x: f32, enabled: bool, thr_lin: f32, atk_c: f32, rel_c: f32) -> f32 {
        let a = x.abs();
        let dc = if a > self.env { atk_c } else { rel_c };
        self.env = dc * self.env + (1.0 - dc) * a;
        if !enabled {
            self.gain = 1.0;
            self.open = false;
            self.hold = 0;
            return x;
        }
        if self.env >= thr_lin {
            self.open = true;
            self.hold = 8640;
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.open = false;
        }
        let target = if self.open { 1.0 } else { 0.0 };
        let gc = if target > self.gain { atk_c } else { rel_c };
        self.gain = gc * self.gain + (1.0 - gc) * target;
        x * self.gain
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
        if !enabled {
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
        let pre = self.pre.run(x);
        let g = 1.0 + self.cur_drive * 9.0;
        let a = g * pre;
        let mut s = if a >= 0.0 { a.tanh() } else { (a * 0.82).tanh() * 1.06 };
        self.dc += (s - self.dc) * 0.0008;
        s -= self.dc;
        let makeup = 1.0 / (1.0 + self.cur_drive * 2.0);
        let y = self.post.run(s * makeup);
        if !enabled {
            return x;
        }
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
        if !enabled {
            self.beep_left = 0;
            return x;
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
        let target = if enabled { mix.clamp(0.0, 1.0) } else { 0.0 };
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

struct Agc {
    env: f32,
    gain_db: f32,
    hangover: usize,
}

impl Agc {
    fn new() -> Self {
        Self { env: 0.0, gain_db: 0.0, hangover: 0 }
    }

    fn process(&mut self, x: f32, enabled: bool, target_db: f32, vad: f32, rn_active: bool, noise_floor_lin: f32, env_atk_c: f32, env_rel_c: f32, atk_c: f32, rel_c: f32) -> f32 {
        let a = x.abs();
        let dc = if a > self.env { env_atk_c } else { env_rel_c };
        self.env = dc * self.env + (1.0 - dc) * a;
        if !enabled {
            self.gain_db = 0.0;
            self.hangover = 0;
            return x;
        }
        let voice = if rn_active { vad > 0.35 } else { self.env > noise_floor_lin };
        if voice {
            self.hangover = 4800;
        } else if self.hangover > 0 {
            self.hangover -= 1;
        }
        let speech = self.hangover > 0 && (voice || self.env > noise_floor_lin * 0.5);
        if speech {
            let level_db = linear_to_db(self.env.max(1.0e-9));
            let desired = (target_db - level_db).clamp(-12.0, 24.0);
            let c = if desired > self.gain_db { atk_c } else { rel_c };
            self.gain_db = c * self.gain_db + (1.0 - c) * desired;
        } else {
            self.gain_db = rel_c * self.gain_db;
        }
        x * db_to_linear(self.gain_db)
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


pub struct Processor {
    rn: RnDenoise,
    eq: EqState,
    agc: Agc,
    gate: Gate,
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
            rn: RnDenoise::new(),
            eq: EqState::new(),
            agc: Agc::new(),
            gate: Gate::new(),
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
            self.rn.vad = 0.0;
            self.gate.open = false;
            self.gate.hold = 0;
            self.comp.gr_db = 0.0;
            self.agc.env = 0.0;
            self.agc.gain_db = 0.0;
            self.agc.hangover = 0;
            self.prev_gate_open = false;
            meters.input_peak.store(in_peak.to_bits(), Ordering::Relaxed);
            meters.output_peak.store(out_peak.to_bits(), Ordering::Relaxed);
            meters.gain_reduction_db.store(0.0f32.to_bits(), Ordering::Relaxed);
            meters.agc_gain_db.store(0.0f32.to_bits(), Ordering::Relaxed);
            meters.noise_vad.store(0.0f32.to_bits(), Ordering::Relaxed);
            meters.gate_open.store(false, Ordering::Relaxed);
            return;
        }
        self.eq.update(&p);
        let in_gain = db_to_linear(p.input_gain_db);
        let thr_lin = db_to_linear(p.gate_threshold_db);
        let gate_atk = time_coeff(p.gate_attack_ms);
        let gate_rel = time_coeff(p.gate_release_ms.max(120.0));
        let comp_atk = time_coeff(p.comp_attack_ms);
        let comp_rel = time_coeff(p.comp_release_ms);
        let makeup = db_to_linear(p.comp_makeup_db);
        let agc_env_atk = time_coeff(5.0);
        let agc_env_rel = time_coeff(120.0);
        let agc_atk = time_coeff(30.0);
        let agc_rel = time_coeff(800.0);
        let mut chunk_in = [0.0f32; RN_FRAME];
        let mut chunk_out = [0.0f32; RN_FRAME];
        for (c_in, c_out) in input.chunks_exact(RN_FRAME).zip(output.chunks_exact_mut(RN_FRAME)) {
            for i in 0..RN_FRAME {
                in_peak = in_peak.max(c_in[i].abs());
                chunk_in[i] = c_in[i] * in_gain;
            }
            self.rn.process_block(&mut chunk_in, p.noise_enabled, p.noise_mix);
            let vad_now = if p.noise_enabled { self.rn.vad } else { 0.0 };
            for i in 0..RN_FRAME {
                let mut x = chunk_in[i];
                x = self.eq.process_hp(x);
                x = self.agc.process(x, p.agc_enabled, p.agc_target_db, vad_now, p.noise_enabled, thr_lin, agc_env_atk, agc_env_rel, agc_atk, agc_rel);
                x = self.eq.process_bands(x);
                x = self.gate.process(x, p.gate_enabled, thr_lin, gate_atk, gate_rel);
                let now_open = self.gate.open;
                if self.prev_gate_open && !now_open && p.radio_enabled && p.radio_roger {
                    self.radio.trigger_beep(true);
                }
                self.prev_gate_open = now_open;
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
        meters.agc_gain_db.store(self.agc.gain_db.to_bits(), Ordering::Relaxed);
        meters.noise_vad.store(self.rn.vad.to_bits(), Ordering::Relaxed);
        meters.gate_open.store(self.gate.open, Ordering::Relaxed);
    }

}


#[cfg(test)]
mod tests {
    use super::*;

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
        let mut rn = RnDenoise::new();
        let mut out = Vec::new();
        for f in 0..3usize {
            let v = (f as f32) * 0.1;
            let mut frame = [v; RN_FRAME];
            rn.process_block(&mut frame, true, 0.0);
            out.extend_from_slice(&frame);
        }
        assert!(out[0].abs() < 1.0e-6);
        assert!(out[479].abs() < 1.0e-6);
        assert!((out[480] - 0.1).abs() < 1.0e-4);
        assert!((out[1439] - 0.2).abs() < 1.0e-4);
    }

    #[test]
    fn rn_wet_finite_and_disabled_passes_dry() {
        let mut rn = RnDenoise::new();
        let mut dry = [0.25f32; RN_FRAME];
        rn.process_block(&mut dry, false, 1.0);
        assert!(dry.iter().all(|&s| (s - 0.25).abs() < 1.0e-6));
        let mut wet = [0.25f32; RN_FRAME];
        rn.process_block(&mut wet, true, 1.0);
        assert!(wet.iter().all(|s| s.is_finite()));
        let mut rn_fresh = RnDenoise::new();
        let mut silence = [0.0f32; RN_FRAME];
        rn_fresh.process_block(&mut silence, true, 1.0);
        assert!(silence.iter().all(|&s| s.abs() < 1.0e-4));
    }
}
