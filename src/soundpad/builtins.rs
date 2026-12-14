use crate::state::SAMPLE_RATE;
use std::sync::Arc;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (((self.0 >> 40) as f32) / 8388608.0) - 1.0
    }
    fn range(&mut self) -> f32 {
        (self.next() + 1.0) * 0.5
    }
}

fn finish_builtin(mut buf: Vec<f32>) -> Arc<Vec<f32>> {
    let peak = buf.iter().fold(0.0f32, |a, &s| a.max(s.abs())).max(1.0e-6);
    let g = 0.89 / peak;
    for s in buf.iter_mut() {
        *s *= g;
    }
    Arc::new(buf)
}

fn add_echo(buf: &mut [f32], delay: usize, gain: f32) {
    let src: Vec<f32> = buf.to_vec();
    for i in delay..buf.len() {
        buf[i] += gain * src[i - delay];
    }
}

fn synth_airhorn() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 1.1f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let freqs = [420.0f32, 530.0f32, 630.0f32];
    let gains = [0.5f32, 0.35, 0.3];
    let mut phases = [0.0f32; 3];
    for i in 0..n {
        let t = i as f32 / sr;
        let vib = 1.0 + 0.004 * (2.0 * std::f32::consts::PI * 5.3 * t).sin();
        let attack = (t / 0.008).clamp(0.0, 1.0);
        let rel_t = (dur - t) / 0.15;
        let release = if rel_t < 1.0 { 0.15 + 0.85 * rel_t.max(0.0) } else { 1.0 };
        let env = attack * release;
        let mut x = 0.0f32;
        for k in 0..3 {
            phases[k] += freqs[k] * vib / sr;
            let ph = phases[k] - phases[k].floor();
            x += gains[k] * (2.0 * ph - 1.0);
        }
        buf[i] = (1.6 * x).tanh() * env;
    }
    add_echo(&mut buf, (0.07 * sr) as usize, 0.22);
    add_echo(&mut buf, (0.14 * sr) as usize, 0.12);
    finish_builtin(buf)
}

fn synth_vine_boom() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 1.3f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    let mut rng = Lcg(12345);
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 38.0 + 102.0 * (-5.0 * t).exp();
        phase += f / sr;
        let ph = 2.0 * std::f32::consts::PI * phase;
        let mut x = ph.sin() + 0.35 * (2.0 * ph).sin() + 0.12 * (3.0 * ph).sin();
        let attack = (t / 0.004).clamp(0.0, 1.0);
        x = (2.0 * x).tanh() * (-t / 0.38).exp() * attack;
        if t < 0.02 {
            x += rng.next() * 0.25 * (-t / 0.006).exp();
        }
        buf[i] = x;
    }
    finish_builtin(buf)
}

fn synth_bonk() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 0.6f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    let ratios = [1.0f32, 2.71, 5.43];
    let gains = [1.0f32, 0.35, 0.12];
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 520.0 - 220.0 * (-14.0 * t).exp();
        phase += f / sr;
        let mut x = 0.0f32;
        for k in 0..3 {
            x += gains[k] * (2.0 * std::f32::consts::PI * ratios[k] * phase).sin();
        }
        let attack = (t / 0.002).clamp(0.0, 1.0);
        buf[i] = (1.8 * x).tanh() * (-t * 7.0).exp() * attack;
    }
    add_echo(&mut buf, (0.09 * sr) as usize, 0.28);
    add_echo(&mut buf, (0.19 * sr) as usize, 0.13);
    finish_builtin(buf)
}

fn synth_sad_trombone() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let notes = [(233.08f32, 0.45f32), (220.0, 0.45), (207.65, 0.45), (196.0, 1.25)];
    let total: f32 = notes.iter().map(|x| x.1).sum();
    let n = (sr * total) as usize;
    let mut buf = vec![0.0f32; n];
    let mut idx = 0usize;
    let mut start = 0.0f32;
    for (ni, &(freq0, dur)) in notes.iter().enumerate() {
        let count = (sr * dur) as usize;
        let mut phase = 0.0f32;
        let mut lp = 0.0f32;
        for j in 0..count {
            if idx >= n {
                break;
            }
            let t = j as f32 / sr;
            let frac = t / dur;
            let mut f = freq0;
            if ni == 3 {
                let depth = 0.018 * frac;
                f *= 1.0 + depth * (2.0 * std::f32::consts::PI * 5.0 * t).sin();
                f *= 1.0 - 0.035 * frac * frac;
            }
            phase += f / sr;
            let ph = phase - phase.floor();
            let saw = 2.0 * ph - 1.0;
            lp += 0.22 * (saw - lp);
            let p = 2.0 * std::f32::consts::PI * phase;
            let mut x = 0.65 * lp + 0.5 * p.sin() + 0.22 * (2.0 * p).sin();
            let attack = (t / 0.04).clamp(0.0, 1.0);
            let rel = ((dur - t) / 0.08).clamp(0.0, 1.0);
            let env = attack * (0.25 + 0.75 * rel);
            x *= env;
            buf[idx] = (1.3 * x).tanh();
            idx += 1;
        }
        start += dur;
        let _ = start;
    }
    finish_builtin(buf)
}

fn synth_crickets() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 3.2f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut rng = Lcg(777);
    for i in 0..n {
        let t = i as f32 / sr;
        let cyc = t.rem_euclid(0.85);
        let burst = if cyc < 0.5 {
            let u = cyc / 0.5;
            (std::f32::consts::PI * u).sin().powf(2.0)
        } else {
            0.0
        };
        let cyc2 = (t + 0.31).rem_euclid(1.15);
        let burst2 = if cyc2 < 0.55 {
            let u = cyc2 / 0.55;
            (std::f32::consts::PI * u).sin().powf(2.0)
        } else {
            0.0
        };
        let am1 = (0.5 + 0.5 * (2.0 * std::f32::consts::PI * 19.0 * t).sin()).powf(3.0);
        let am2 = (0.5 + 0.5 * (2.0 * std::f32::consts::PI * 23.0 * t + 1.7).sin()).powf(3.0);
        let x1 = (2.0 * std::f32::consts::PI * 4200.0 * t).sin() + 0.6 * (2.0 * std::f32::consts::PI * 4450.0 * t + 1.3).sin();
        let x2 = (2.0 * std::f32::consts::PI * 4600.0 * t + 0.7).sin();
        buf[i] = (burst * am1 * x1 * 0.55 + burst2 * am2 * x2 * 0.35) + rng.next() * 0.012;
    }
    finish_builtin(buf)
}

fn synth_laser() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 0.5f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 180.0 + 2220.0 * (-9.0 * t).exp();
        phase += f / sr;
        let ph = 2.0 * std::f32::consts::PI * phase;
        let mut x = (ph + 1.6 * ph.sin()).sin() + 0.35 * (2.0 * ph).sin();
        let attack = (t / 0.004).clamp(0.0, 1.0);
        x *= attack * (-t * 5.5).exp();
        buf[i] = (1.4 * x).tanh();
    }
    finish_builtin(buf)
}

fn synth_siren() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 2.4f32;
    let n = (sr * dur) as usize;
    let mut buf = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let f = 800.0 + 300.0 * (2.0 * std::f32::consts::PI * 0.5 * t).sin();
        phase += f / sr;
        let ph = phase - phase.floor();
        let saw = 2.0 * ph - 1.0;
        let p = 2.0 * std::f32::consts::PI * phase;
        let x = 0.55 * saw + 0.65 * p.sin();
        let attack = (t / 0.12).clamp(0.0, 1.0);
        let rel = ((dur - t) / 0.25).clamp(0.0, 1.0);
        let env = attack * (0.2 + 0.8 * rel);
        buf[i] = (1.7 * x).tanh() * env;
    }
    finish_builtin(buf)
}

fn synth_applause() -> Arc<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let dur = 1.8f32;
    let n = (sr * dur) as usize;
    let mut rng = Lcg(424242);
    let mut noise = vec![0.0f32; n];
    let mut lp_fast = 0.0f32;
    let mut lp_slow = 0.0f32;
    for i in 0..n {
        let w = rng.next();
        lp_fast += 0.35 * (w - lp_fast);
        lp_slow += 0.015 * (w - lp_slow);
        noise[i] = (lp_fast - lp_slow) * 1.6;
    }
    let mut events: Vec<(usize, f32)> = Vec::new();
    let mut t = 0.04f32;
    while t < 1.65 {
        let density = (-t * 1.1).exp();
        let gain = (0.35 + 0.65 * rng.range()) * (0.3 + 0.7 * density);
        events.push(((t * sr) as usize, gain));
        let step = 0.004 + rng.range() * rng.range() * 0.08;
        t += step;
    }
    let mut buf = vec![0.0f32; n];
    for i in 0..n {
        let tt = i as f32 / sr;
        let attack = (tt / 0.08).clamp(0.0, 1.0);
        let tail = (-tt * 1.15).exp() * 0.75 + 0.25;
        buf[i] = noise[i] * 0.30 * attack * tail;
    }
    let clap_len = (0.09 * sr) as usize;
    for &(start_idx, gain) in &events {
        let end = (start_idx + clap_len).min(n);
        for j in start_idx..end {
            let k = (j - start_idx) as f32;
            let dec = (-k / (0.028 * sr)).exp();
            buf[j] += noise[j] * gain * dec * 2.4;
        }
    }
    for s in buf.iter_mut() {
        *s = (1.2 * *s).tanh();
    }
    finish_builtin(buf)
}

pub(super) fn builtin_sound(pad: usize) -> (&'static str, Arc<Vec<f32>>) {
    match pad {
        0 => ("Airhorn", synth_airhorn()),
        1 => ("Vine Boom", synth_vine_boom()),
        2 => ("Bonk", synth_bonk()),
        3 => ("Сад Тромбон", synth_sad_trombone()),
        4 => ("Сверчки", synth_crickets()),
        5 => ("Лазер", synth_laser()),
        6 => ("Сирена", synth_siren()),
        _ => ("Аплодисменты", synth_applause()),
    }
}
