use crate::dsp::{BrickwallLimiter, Processor};
use crate::soundpad::{PadRenderer, PadRtState, RtCommand};
use crate::state::{db_to_linear, Meters, SharedParams};
use ringbuf::traits::{Consumer, Observer, Producer};
use ringbuf::{HeapCons, HeapProd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BLOCK: usize = 480;
const IN_CAPACITY: usize = 4800;
const OUT_CAPACITY: usize = 4800;
const MON_CAPACITY: usize = 4800;
const UI_CAPACITY: usize = 8192;
const TARGET_FILL: f64 = 0.5;
const MAIN_GATE: usize = 1680;
const MON_GATE: usize = 1680;
const STAGE_CAPACITY: usize = 8192;
const CALLBACK_CHUNK: usize = 4096;
const DEVICE_CEILING_DB: f32 = -0.5;
const PROBE_CAPACITY: usize = 524_288;

fn ceiling_sample(v: f32, ceiling: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-ceiling, ceiling)
    }
}

mod devices;
mod engine;
mod exclusive;
mod resample;
mod streams;
mod vban;

pub use devices::{enumerate_devices, is_vbcable_input_device, pick_vbcable_input};
pub use engine::AudioEngine;
pub use vban::{CONFIG_KEY as VBAN_CONFIG_KEY, DISPLAY_NAME as VBAN_DISPLAY_NAME};
use resample::{InputResampler, ProAudioThreadGuard};

#[derive(Clone, Copy, PartialEq)]
enum Pacing {
    Main,
    Monitor,
    Timer,
}

fn mix_output_buses(voice: &[f32], pad: &[f32], voice_monitor: bool, pad_monitor: bool, main: &mut [f32], monitor: &mut [f32]) {
    for (((m, mon), v), p) in main.iter_mut().zip(monitor.iter_mut()).zip(voice.iter()).zip(pad.iter()) {
        *m = *v + *p;
        *mon = (if voice_monitor { *v } else { 0.0 }) + (if pad_monitor { *p } else { 0.0 });
    }
}

fn push_block(prod: &mut HeapProd<f32>, block: &[f32]) -> bool {
    prod.vacant_len() >= block.len() && prod.push_slice(block) == block.len()
}

fn dsp_loop(mut cons_in: HeapCons<f32>, mut prod_out: HeapProd<f32>, prod_mon_slot: Arc<Mutex<Option<HeapProd<f32>>>>, mut prod_ui_out: HeapProd<f32>, in_rate: u32, running: Arc<AtomicBool>, shared: Arc<SharedParams>, meters: Arc<Meters>, err_in: Arc<AtomicBool>, wake_slot: Arc<std::sync::OnceLock<std::thread::Thread>>, mut pacing: Pacing, pad_rt: Option<Arc<PadRtState>>, pad_session: Option<(HeapCons<RtCommand>, HeapProd<Arc<Vec<f32>>>)>, err_out: Arc<AtomicBool>, err_mon: Arc<AtomicBool>, mon_drift: Arc<AtomicBool>) {
    let _ = wake_slot.set(std::thread::current());
    let mut guard = ProAudioThreadGuard::new();
    guard.ensure();
    let mut processor = Processor::new();
    let mut in_resampler = InputResampler::new(in_rate);
    let mut main_limiter = BrickwallLimiter::new();
    let mut monitor_limiter = BrickwallLimiter::new();
    let mut voice_in = [0.0f32; BLOCK];
    let mut voice_out = [0.0f32; BLOCK];
    let mut main_mix = [0.0f32; BLOCK];
    let mut monitor_mix = [0.0f32; BLOCK];
    let mut pad_bus = [0.0f32; BLOCK];
    let mut pad_renderer = match (pad_rt.clone(), pad_session) {
        (Some(rt), Some((cmd_cons, retire_prod))) => Some(PadRenderer::new(rt, cmd_cons, retire_prod)),
        _ => None,
    };
    let mut primed = false;
    let mut wait_blocks = 0usize;
    let mut next_tick = Instant::now() + Duration::from_millis(10);
    while running.load(Ordering::Relaxed) {
        if pacing == Pacing::Main && err_out.load(Ordering::Relaxed) {
            if prod_mon_slot.lock().map(|s| s.is_some()).unwrap_or(false) {
                pacing = Pacing::Monitor;
                mon_drift.store(false, Ordering::Relaxed);
            } else {
                pacing = Pacing::Timer;
                next_tick = Instant::now() + Duration::from_millis(10);
            }
        }
        if pacing == Pacing::Monitor && err_mon.load(Ordering::Relaxed) {
            pacing = Pacing::Timer;
            next_tick = Instant::now() + Duration::from_millis(10);
        }
        match pacing {
            Pacing::Main => {
                if prod_out.occupied_len() > MAIN_GATE {
                    std::thread::park_timeout(Duration::from_millis(1));
                    continue;
                }
            }
            Pacing::Monitor => {
                let mon_occupied = prod_mon_slot.lock().map(|s| s.as_ref().map(|p| p.occupied_len())).unwrap_or(None);
                match mon_occupied {
                    Some(occupied) if occupied > MON_GATE => {
                        std::thread::park_timeout(Duration::from_millis(1));
                        continue;
                    }
                    Some(_) => {}
                    None => {
                        let now = Instant::now();
                        if now < next_tick {
                            std::thread::park_timeout(next_tick - now);
                            continue;
                        }
                        next_tick = now + Duration::from_millis(10);
                    }
                }
            }
            Pacing::Timer => {
                let now = Instant::now();
                if now < next_tick {
                    std::thread::park_timeout(next_tick - now);
                    continue;
                }
                next_tick = now + Duration::from_millis(10);
            }
        }
        if !primed {
            if cons_in.occupied_len() >= 960 {
                primed = true;
            } else {
                wait_blocks += 1;
                if wait_blocks >= 5 {
                    primed = true;
                }
            }
        }
        if primed {
            if let Some(res) = &mut in_resampler {
                res.process(&mut cons_in, &mut voice_in, &meters, &err_in);
            } else {
                voice_in.fill(0.0);
                err_in.store(true, Ordering::Relaxed);
            }
        } else {
            voice_in.fill(0.0);
        }
        processor.process_block(&voice_in, &mut voice_out, &shared, &meters);
        if let Some(renderer) = pad_renderer.as_mut() {
            renderer.render_block(&mut pad_bus);
        } else {
            pad_bus.fill(0.0);
        }
        if shared.voice_muted() {
            voice_out.fill(0.0);
        }
        if shared.pad_muted() {
            pad_bus.fill(0.0);
        }
        let voice_monitor = shared.monitor_enabled.load(Ordering::Relaxed);
        let pad_monitor = pad_rt.as_ref().map(|c| c.pad_monitor()).unwrap_or(false);
        mix_output_buses(&voice_out, &pad_bus, voice_monitor, pad_monitor, &mut main_mix, &mut monitor_mix);
        let out_gain = db_to_linear(shared.output_gain_db());
        let mon_gain = db_to_linear(shared.monitor_gain_db());
        for s in main_mix.iter_mut() {
            *s *= out_gain;
        }
        for s in monitor_mix.iter_mut() {
            *s *= mon_gain;
        }
        main_limiter.process_block(&mut main_mix);
        let main_peak = main_mix.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        meters.output_peak.store(main_peak.to_bits(), Ordering::Relaxed);
        if !push_block(&mut prod_out, &main_mix) {
            meters.dropped_main_blocks.fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut mon_slot = prod_mon_slot.lock().unwrap();
            if let Some(prod_mon) = mon_slot.as_mut() {
                monitor_limiter.process_block(&mut monitor_mix);
                if !push_block(prod_mon, &monitor_mix) {
                    meters.dropped_monitor_blocks.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        let _ = push_block(&mut prod_ui_out, &main_mix);
    }
    guard.release();
}

fn drain_cons(cons: &mut Option<HeapCons<f32>>, buf: &mut Vec<f32>) {
    if let Some(c) = cons.as_mut() {
        let mut scratch = [0.0f32; 1024];
        loop {
            let n = c.pop_slice(&mut scratch);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&scratch[..n]);
        }
        if buf.len() > 8192 {
            let drop_n = buf.len() - 8192;
            buf.drain(..drop_n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::devices::is_vbcable_input_device;
    use super::resample::drift_step;

    #[test]
    fn device_ceiling_clamps_overshoot_and_handles_nan() {
        let ceiling = db_to_linear(DEVICE_CEILING_DB);
        assert!((ceiling - 0.9440609).abs() < 1.0e-6);
        assert!((ceiling_sample(2.0, ceiling) - ceiling).abs() < 1.0e-7);
        assert!((ceiling_sample(-2.0, ceiling) + ceiling).abs() < 1.0e-7);
        assert_eq!(ceiling_sample(f32::NAN, ceiling), 0.0);
        assert!((ceiling_sample(f32::INFINITY, ceiling) - ceiling).abs() < 1.0e-7);
        assert!((ceiling_sample(f32::NEG_INFINITY, ceiling) + ceiling).abs() < 1.0e-7);
        assert!((ceiling_sample(0.25, ceiling) - 0.25).abs() < 1.0e-7);
    }

    #[test]
    fn picks_cable_input_not_cable_output() {
        let outputs = vec![
            String::from("CABLE Output (VB-Audio Virtual Cable)"),
            String::from("CABLE Input (VB-Audio Virtual Cable)"),
        ];
        assert_eq!(pick_vbcable_input(&outputs), Some(String::from("CABLE Input (VB-Audio Virtual Cable)")));
        assert!(is_vbcable_input_device("CABLE Input"));
        assert!(!is_vbcable_input_device("CABLE Output (VB-Audio Virtual Cable)"));
    }

    #[test]
    fn drift_step_sign_and_bounds() {
        let mut rel = 1.0f64;
        let mut integral = 0.0f64;
        drift_step(&mut rel, &mut integral, 0.9, 0.5);
        assert!(rel < 1.0);
        let mut rel2 = 1.0f64;
        let mut integral2 = 0.0f64;
        drift_step(&mut rel2, &mut integral2, 0.1, 0.5);
        assert!(rel2 > 1.0);
        let mut rel3 = 1.0f64;
        let mut integral3 = 0.0f64;
        for _ in 0..100000 {
            drift_step(&mut rel3, &mut integral3, 1.0, 0.5);
        }
        assert!(rel3 >= 0.995 && rel3 <= 1.005);
    }
}
#[cfg(test)]
mod mix_bus_tests {
    use super::mix_output_buses;

    #[test]
    fn main_always_sums_and_monitor_gates_independently() {
        let voice = [0.2f32, 0.2, 0.2, 0.2];
        let pad = [0.3f32, 0.3, 0.3, 0.3];
        let cases: [(bool, bool, f32); 4] = [(true, true, 0.5), (true, false, 0.2), (false, true, 0.3), (false, false, 0.0)];
        for (voice_monitor, pad_monitor, expected_monitor) in cases {
            let mut main = [0.0f32; 4];
            let mut monitor = [0.0f32; 4];
            mix_output_buses(&voice, &pad, voice_monitor, pad_monitor, &mut main, &mut monitor);
            assert!(main.iter().all(|v| (*v - 0.5).abs() < 1.0e-6));
            assert!(monitor.iter().all(|v| (*v - expected_monitor).abs() < 1.0e-6));
        }
    }
}
