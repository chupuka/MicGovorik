use crate::state::{db_to_linear, linear_to_db, SAMPLE_RATE};
use nnnoiseless::DenoiseState;

pub(super) const RN_FRAME: usize = 480;
const RN_FIFO: usize = 960;

pub(super) struct RnDenoise {
    state: Box<DenoiseState<'static>>,
    in_buf: [f32; RN_FRAME],
    out_buf: [f32; RN_FRAME],
    prev_dry: [f32; RN_FRAME],
    has_prev: bool,
    in_pos: usize,
    fifo: [f32; RN_FIFO],
    fifo_read: usize,
    fifo_count: usize,
    pub(super) vad: f32,
}

impl RnDenoise {
    pub(super) fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            in_buf: [0.0; RN_FRAME],
            out_buf: [0.0; RN_FRAME],
            prev_dry: [0.0; RN_FRAME],
            has_prev: false,
            in_pos: 0,
            fifo: [0.0; RN_FIFO],
            fifo_read: 0,
            fifo_count: 0,
            vad: 0.0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.in_pos = 0;
        self.fifo_read = 0;
        self.fifo_count = 0;
        self.has_prev = false;
    }

    fn push_fifo(&mut self, v: f32) {
        if self.fifo_count >= RN_FIFO {
            return;
        }
        let idx = (self.fifo_read + self.fifo_count) % RN_FIFO;
        self.fifo[idx] = v;
        self.fifo_count += 1;
    }

    fn pop_fifo(&mut self) -> f32 {
        let v = self.fifo[self.fifo_read];
        self.fifo_read = (self.fifo_read + 1) % RN_FIFO;
        self.fifo_count -= 1;
        v
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, mix: f32) -> f32 {
        if !enabled {
            self.reset();
            self.vad = 0.0;
            return x;
        }
        self.in_buf[self.in_pos] = x.clamp(-1.0, 1.0) * 32767.0;
        self.in_pos += 1;
        if self.in_pos >= RN_FRAME {
            self.in_pos = 0;
            self.vad = self.state.process_frame(&mut self.out_buf, &self.in_buf);
            let m = mix.clamp(0.0, 1.0);
            if !self.has_prev {
                self.has_prev = true;
            } else {
                for i in 0..RN_FRAME {
                    let wet = self.out_buf[i] / 32767.0;
                    self.push_fifo(self.prev_dry[i] * (1.0 - m) + wet * m);
                }
            }
            for i in 0..RN_FRAME {
                self.prev_dry[i] = self.in_buf[i] / 32767.0;
            }
        }
        if self.fifo_count > 0 { self.pop_fifo() } else { 0.0 }
    }
}

pub(super) struct Gate {
    pub(super) env: f32,
    gain: f32,
    pub(super) open: bool,
}

impl Gate {
    pub(super) fn new() -> Self {
        Self { env: 0.0, gain: 1.0, open: false }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, thr_lin: f32, atk_c: f32, rel_c: f32) -> f32 {
        let a = x.abs();
        let dc = if a > self.env { atk_c } else { rel_c };
        self.env = dc * self.env + (1.0 - dc) * a;
        if !enabled {
            self.gain = 1.0;
            self.open = false;
            return x;
        }
        self.open = self.env >= thr_lin;
        let target = if self.open { 1.0 } else { 0.0 };
        let gc = if target > self.gain { atk_c } else { rel_c };
        self.gain = gc * self.gain + (1.0 - gc) * target;
        x * self.gain
    }
}

pub(super) fn time_coeff(ms: f32) -> f32 {
    let samples = ms.max(0.01) * 0.001 * (SAMPLE_RATE as f32);
    (-1.0 / samples).exp()
}

pub(super) struct Agc {
    pub(super) env: f32,
    pub(super) gain_db: f32,
    pub(super) hangover: usize,
}

impl Agc {
    pub(super) fn new() -> Self {
        Self { env: 0.0, gain_db: 0.0, hangover: 0 }
    }

    pub(super) fn process(&mut self, x: f32, enabled: bool, target_db: f32, vad: f32, rn_active: bool, noise_floor_lin: f32, env_atk_c: f32, env_rel_c: f32, atk_c: f32, rel_c: f32) -> f32 {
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

