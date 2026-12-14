pub const FS: f64 = 48_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EqKind {
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(Clone, Copy, Debug)]
pub struct EqBand {
    pub kind: EqKind,
    pub frequency: f64,
    pub gain_db: f64,
    pub width: f64,
    pub enabled: bool,
}

pub const DEFAULT_BANDS: [EqBand; 5] = [
    EqBand { kind: EqKind::LowShelf, frequency: 80.0, gain_db: 0.0, width: 1.0, enabled: true },
    EqBand { kind: EqKind::Peak, frequency: 250.0, gain_db: 0.0, width: 1.0, enabled: true },
    EqBand { kind: EqKind::Peak, frequency: 1000.0, gain_db: 0.0, width: 1.0, enabled: true },
    EqBand { kind: EqKind::Peak, frequency: 3500.0, gain_db: 0.0, width: 1.0, enabled: true },
    EqBand { kind: EqKind::HighShelf, frequency: 10000.0, gain_db: 0.0, width: 1.0, enabled: true },
];

#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Biquad {
    pub fn identity() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }
    }

    pub fn response(&self, frequency: f64) -> (f64, f64) {
        let omega = std::f64::consts::TAU * frequency / FS;
        let (s, c) = omega.sin_cos();
        let c2 = c * c - s * s;
        let s2 = 2.0 * s * c;
        let br = self.b0 + self.b1 * c + self.b2 * c2;
        let bi = -self.b1 * s - self.b2 * s2;
        let ar = 1.0 + self.a1 * c + self.a2 * c2;
        let ai = -self.a1 * s - self.a2 * s2;
        let denominator = ar * ar + ai * ai;
        (
            (br * ar + bi * ai) / denominator,
            (bi * ar - br * ai) / denominator,
        )
    }

    #[allow(dead_code)]
    pub fn response_db(&self, frequency: f64) -> f64 {
        let (re, im) = self.response(frequency);
        20.0 * re.hypot(im).max(1.0e-15).log10()
    }
}

impl EqBand {
    pub fn sanitized(mut self) -> Self {
        let default_freq = match self.kind {
            EqKind::LowShelf => 80.0,
            EqKind::Peak => 1000.0,
            EqKind::HighShelf => 10000.0,
        };
        self.frequency = if self.frequency.is_finite() { self.frequency.clamp(20.0, 20_000.0) } else { default_freq };
        self.gain_db = if self.gain_db.is_finite() { self.gain_db.clamp(-18.0, 18.0) } else { 0.0 };
        self.width = if self.width.is_finite() {
            match self.kind {
                EqKind::Peak => self.width.clamp(0.15, 12.0),
                EqKind::LowShelf | EqKind::HighShelf => self.width.clamp(0.1, 1.0),
            }
        } else {
            1.0
        };
        self
    }

    pub fn coefficients(self) -> Biquad {
        let band = self.sanitized();
        if !band.enabled {
            return Biquad::identity();
        }
        let a = 10.0_f64.powf(band.gain_db / 40.0);
        let omega = std::f64::consts::TAU * band.frequency / FS;
        let (s, c) = omega.sin_cos();
        let p = a + 1.0;
        let m = a - 1.0;
        let (b0, b1, b2, a0, a1, a2) = match band.kind {
            EqKind::Peak => {
                let alpha = s / (2.0 * band.width);
                (
                    1.0 + alpha * a,
                    -2.0 * c,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * c,
                    1.0 - alpha / a,
                )
            }
            EqKind::LowShelf => {
                let alpha = 0.5 * s * ((a + 1.0 / a) * (1.0 / band.width - 1.0) + 2.0).sqrt();
                let beta = 2.0 * a.sqrt() * alpha;
                (
                    a * (p - m * c + beta),
                    2.0 * a * (m - p * c),
                    a * (p - m * c - beta),
                    p + m * c + beta,
                    -2.0 * (m + p * c),
                    p + m * c - beta,
                )
            }
            EqKind::HighShelf => {
                let alpha = 0.5 * s * ((a + 1.0 / a) * (1.0 / band.width - 1.0) + 2.0).sqrt();
                let beta = 2.0 * a.sqrt() * alpha;
                (
                    a * (p + m * c + beta),
                    -2.0 * a * (m + p * c),
                    a * (p + m * c - beta),
                    p - m * c + beta,
                    2.0 * (m - p * c),
                    p - m * c - beta,
                )
            }
        };
        let inverse_a0 = 1.0 / a0;
        Biquad {
            b0: b0 * inverse_a0,
            b1: b1 * inverse_a0,
            b2: b2 * inverse_a0,
            a1: a1 * inverse_a0,
            a2: a2 * inverse_a0,
        }
    }
}

pub fn eq_coefficients(bands: &[EqBand; 5]) -> [Biquad; 5] {
    std::array::from_fn(|i| bands[i].coefficients())
}

pub fn cascade_response(coefficients: &[Biquad; 5], frequency: f64) -> (f64, f64) {
    let mut re = 1.0;
    let mut im = 0.0;
    for filter in coefficients {
        let (hr, hi) = filter.response(frequency);
        let next_re = re * hr - im * hi;
        let next_im = re * hi + im * hr;
        re = next_re;
        im = next_im;
    }
    (re, im)
}

pub fn cascade_db(coefficients: &[Biquad; 5], frequency: f64) -> f64 {
    let (re, im) = cascade_response(coefficients, frequency);
    20.0 * re.hypot(im).max(1.0e-15).log10()
}

