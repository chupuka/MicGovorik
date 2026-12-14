use crate::state::{eq_coefficients, Biquad as EqCoeffs, EqBand, DEFAULT_BANDS, SAMPLE_RATE};
use biquad::{Biquad as _, Coefficients, DirectForm1, Hertz, Type};

const IDENTITY: Coefficients<f32> = Coefficients { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

#[derive(Clone, Copy, PartialEq)]
pub(super) enum BandKind {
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

pub(super) struct Band {
    pub(super) filter: DirectForm1<f32>,
    enabled: bool,
    freq_bits: u32,
    gain_bits: u32,
    q_bits: u32,
    ready: bool,
}

impl Band {
    pub(super) fn new() -> Self {
        Self {
            filter: DirectForm1::new(IDENTITY),
            enabled: false,
            freq_bits: 0,
            gain_bits: 0,
            q_bits: 0,
            ready: false,
        }
    }

    pub(super) fn update(&mut self, kind: BandKind, enabled: bool, freq: f32, gain_db: f32, q: f32) {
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
    pub(super) fn process(&mut self, x: f64, c: EqCoeffs) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }
}

pub(super) struct Equalizer {
    current: [EqBand; 5],
    states: [EqBiquadState; 5],
    coefficients: [EqCoeffs; 5],
    count: u32,
}

impl Equalizer {
    pub(super) fn new() -> Self {
        let current = DEFAULT_BANDS.map(|b| b.sanitized());
        Self {
            coefficients: eq_coefficients(&current),
            current,
            states: [EqBiquadState { z1: 0.0, z2: 0.0 }; 5],
            count: 0,
        }
    }

    pub(super) fn process(&mut self, x: f32, targets: &[EqBand; 5]) -> f32 {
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

