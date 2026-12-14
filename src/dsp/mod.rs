use crate::state::{db_to_linear, EqBand, EqKind, Meters, SharedParams};
use biquad::{Biquad as _, Q_BUTTERWORTH_F32};
use crate::calibration::CalibrationSession;
use std::sync::atomic::Ordering;

mod clean;
mod eq;
mod fx;
mod synth;

pub use fx::BrickwallLimiter;
pub use synth::note_name;
use clean::{time_coeff, Agc, Gate, RnDenoise, RN_FRAME};
use eq::{Band, BandKind, Equalizer};
use fx::{Bitcrusher, Compressor, Distortion, PitchShifter, RadioEffect, ReverbEffect, RingMod, Saturation};
use synth::VoiceSynth;

pub struct Processor {
    rn: RnDenoise,
    gate: Gate,
    agc: Agc,
    hp: Band,
    calib_hp: Band,
    calib: Option<CalibrationSession>,
    eq: Equalizer,
    comp: Compressor,
    pitch: PitchShifter,
    saturation: Saturation,
    radio: RadioEffect,
    reverb: ReverbEffect,
    distortion: Distortion,
    bitcrush: Bitcrusher,
    ringmod: RingMod,
    synth: VoiceSynth,
    prev_gate_open: bool,
}

impl Processor {
    pub fn new() -> Self {
        Self {
            rn: RnDenoise::new(),
            gate: Gate::new(),
            agc: Agc::new(),
            hp: Band::new(),
            calib_hp: Band::new(),
            calib: None,
            eq: Equalizer::new(),
            comp: Compressor::new(),
            pitch: PitchShifter::new(),
            saturation: Saturation::new(),
            radio: RadioEffect::new(),
            reverb: ReverbEffect::new(),
            distortion: Distortion::new(),
            bitcrush: Bitcrusher::new(),
            ringmod: RingMod::new(),
            synth: VoiceSynth::new(),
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
        }
        let in_gain = db_to_linear(p.input_gain_db);
        let thr_lin = db_to_linear(p.gate_threshold_db);
        let gate_atk = time_coeff(p.gate_attack_ms);
        let gate_rel = time_coeff(p.gate_release_ms);
        let comp_atk = time_coeff(p.comp_attack_ms);
        let comp_rel = time_coeff(p.comp_release_ms);
        let makeup = db_to_linear(p.comp_makeup_db);
        let agc_env_atk = time_coeff(5.0);
        let agc_env_rel = time_coeff(120.0);
        let agc_atk = time_coeff(30.0);
        let agc_rel = time_coeff(800.0);
        let targets: [EqBand; 5] = [
            EqBand { kind: EqKind::LowShelf, frequency: f64::from(p.low_shelf_freq), gain_db: f64::from(p.low_shelf_gain_db), width: f64::from(p.low_shelf_s), enabled: p.low_shelf_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(p.lowmid_freq), gain_db: f64::from(p.lowmid_gain_db), width: f64::from(p.lowmid_q), enabled: p.lowmid_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(p.mid_freq), gain_db: f64::from(p.mid_gain_db), width: f64::from(p.mid_q), enabled: p.mid_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(p.presence_freq), gain_db: f64::from(p.presence_gain_db), width: f64::from(p.presence_q), enabled: p.presence_enabled },
            EqBand { kind: EqKind::HighShelf, frequency: f64::from(p.high_shelf_freq), gain_db: f64::from(p.high_shelf_gain_db), width: f64::from(p.high_shelf_s), enabled: p.high_shelf_enabled },
        ];
        let mut calib_power = 0.0f64;
        let mut calib_peak = 0.0f32;
        let mut calib_count = 0usize;
        for (&raw, slot) in input.iter().zip(output.iter_mut()) {
            in_peak = in_peak.max(raw.abs());
            if self.calib.is_some() {
                let mut v = raw;
                if p.hp_enabled {
                    v = self.calib_hp.filter.run(v);
                }
                calib_power += f64::from(v) * f64::from(v);
                calib_peak = calib_peak.max(v.abs());
                calib_count += 1;
                if calib_count >= RN_FRAME {
                    calib_count = 0;
                    let calib_rms_db = 10.0 * (calib_power / RN_FRAME as f64).max(1.0e-12).log10();
                    let outcome = self.calib.as_mut().unwrap().push_frame(calib_rms_db, f64::from(calib_peak));
                    calib_power = 0.0;
                    calib_peak = 0.0;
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
            }
            let mut x = raw * in_gain;
            x = self.rn.process(x, p.noise_enabled, p.noise_mix);
            x = self.hp.filter.run(x);
            let vad_now = if p.noise_enabled { self.rn.vad } else { 0.0 };
            x = self.agc.process(x, p.agc_enabled, p.agc_target_db, vad_now, p.noise_enabled, thr_lin, agc_env_atk, agc_env_rel, agc_atk, agc_rel);
            x = self.eq.process(x, &targets);
            x = self.gate.process(x, p.gate_enabled, thr_lin, gate_atk, gate_rel);
            let now_open = self.gate.open;
            if self.prev_gate_open && !now_open && p.radio_enabled && p.radio_roger {
                self.radio.trigger_beep(true);
            }
            self.prev_gate_open = now_open;
            x = self.pitch.process(x, p.pitch_enabled, p.pitch_semitones, p.pitch_mix);
            x = self.saturation.process(x, p.saturation_enabled, p.saturation_drive, p.saturation_mix);
            x = self.radio.process(x, p.radio_enabled, p.radio_drive, p.radio_mix, p.radio_noise);
            x = self.synth.process(x, p.synth_enabled, p.synth_mode, p.synth_timbre, p.synth_root, p.synth_mix);
            x = self.distortion.process(x, p.distortion_enabled, p.distortion_mode, p.distortion_drive, p.distortion_mix);
            x = self.bitcrush.process(x, p.bitcrush_enabled, p.bitcrush_bits, p.bitcrush_downsample);
            x = self.ringmod.process(x, p.ringmod_enabled, p.ringmod_freq, p.ringmod_mix);
            x = self.comp.process(x, p.comp_enabled, p.comp_threshold_db, p.comp_ratio, comp_atk, comp_rel, makeup);
            x = self.reverb.process(x, p.reverb_enabled, p.reverb_room_size, p.reverb_damping, p.reverb_mix);
            out_peak = out_peak.max(x.abs());
            *slot = x;
        }
        meters.input_peak.store(in_peak.to_bits(), Ordering::Relaxed);
        meters.output_peak.store(out_peak.to_bits(), Ordering::Relaxed);
        meters.gain_reduction_db.store(self.comp.gr_db.to_bits(), Ordering::Relaxed);
        meters.agc_gain_db.store(self.agc.gain_db.to_bits(), Ordering::Relaxed);
        meters.noise_vad.store(self.rn.vad.to_bits(), Ordering::Relaxed);
        meters.gate_open.store(self.gate.open, Ordering::Relaxed);
        self.synth.track(!p.gate_enabled || self.gate.open);
        meters.synth_freq.store(self.synth.freq().to_bits(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::clean::{RnDenoise, RN_FRAME};
    use super::fx::{Bitcrusher, Compressor, Distortion, PitchShifter, RadioEffect, ReverbEffect, RingMod, Saturation};
    use super::synth::VoiceSynth;
    use crate::state::Config;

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
        for i in 0..1440usize {
            let v = ((i / RN_FRAME) as f32) * 0.1;
            out.push(rn.process(v, true, 0.0));
        }
        assert!(out[0].abs() < 1.0e-6);
        assert!(out[479].abs() < 1.0e-6);
        assert!(out[958].abs() < 1.0e-6);
        assert!((out[1439] - 0.1).abs() < 1.0e-4);
    }

    #[test]
    fn rn_wet_finite_and_disabled_passes_dry() {
        let mut rn = RnDenoise::new();
        for _ in 0..1920 {
            assert_eq!(rn.process(0.25, false, 1.0), 0.25);
        }
        let mut wet_ok = true;
        for i in 0..1920 {
            let v = rn.process(0.25 * ((i as f32) * 0.02).sin(), true, 1.0);
            wet_ok = wet_ok && v.is_finite();
        }
        assert!(wet_ok);
    }

    #[test]
    fn disabled_effects_are_hard_bypass() {
        let mut pitch = PitchShifter::new();
        let mut sat = Saturation::new();
        let mut radio = RadioEffect::new();
        let mut reverb = ReverbEffect::new();
        let mut comp = Compressor::new();
        let mut dist = Distortion::new();
        let mut crush = Bitcrusher::new();
        let mut ring = RingMod::new();
        let mut synth = VoiceSynth::new();
        for n in 0..4800 {
            let x = 0.6f32 * (n as f32 * 0.02).sin();
            let _ = pitch.process(x, true, 5.0, 1.0);
            assert_eq!(pitch.process(x, false, 5.0, 1.0), x);
            assert_eq!(sat.process(x, false, 0.9, 1.0), x);
            assert_eq!(radio.process(x, false, 0.9, 1.0, true), x);
            assert_eq!(reverb.process(x, false, 0.9, 0.5, 0.8), x);
            assert_eq!(comp.process(x, false, -10.0, 4.0, 0.99, 0.99, 2.0), x);
            assert_eq!(dist.process(x, false, 1.0, 0.8, 1.0), x);
            assert_eq!(crush.process(x, false, 4.0, 8.0), x);
            assert_eq!(ring.process(x, false, 440.0, 1.0), x);
            assert_eq!(synth.process(x, false, 2.0, 0.0, 0.0, 1.0), x);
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
        assert!(settled.iter().all(|l| l.is_finite()));
        let mean: f64 = settled.iter().sum::<f64>() / settled.len() as f64;
        assert!(mean > -32.0 && mean < -8.0, "settled mean={mean}");
    }

    #[test]
    fn distortion_modes_bounded_and_rect_dc_blocked() {
        for mode in 1..=4 {
            let mut dist = Distortion::new();
            let mut peak = 0.0f32;
            let mut sum = 0.0f32;
            let mut count = 0usize;
            let mut finite = true;
            for n in 0..48000usize {
                let x = 0.5f32 * (2.0 * std::f64::consts::PI * 220.0 * n as f64 / 48_000.0).sin() as f32;
                let y = dist.process(x, true, mode as f32, 0.25, 1.0);
                finite = finite && y.is_finite();
                peak = peak.max(y.abs());
                if n >= 24000 {
                    sum += y;
                    count += 1;
                }
            }
            assert!(finite);
            assert!(peak <= 1.0, "mode {mode} peak {peak}");
            assert!(peak > 0.05, "mode {mode} silent");
            if mode == 4 {
                let mean = sum / count as f32;
                assert!(mean.abs() < 0.08, "rect dc {mean}");
            }
        }
    }

    #[test]
    fn synth_timbres_distinct_and_bounded() {
        let mut rms_values = [0.0f32; 4];
        for timbre in 0..4usize {
            let mut synth = VoiceSynth::new();
            let mut power = 0.0f32;
            let mut count = 0usize;
            let mut peak = 0.0f32;
            let mut finite = true;
            let mut voiced_blocks = 0usize;
            for n in 0..48000usize {
                let x = 0.4f32 * (2.0 * std::f64::consts::PI * 220.0 * n as f64 / 48_000.0).sin() as f32;
                let y = synth.process(x, true, 2.0, timbre as f32, 0.0, 1.0);
                finite = finite && y.is_finite();
                peak = peak.max(y.abs());
                if n % 480 == 479 {
                    synth.track(true);
                    if synth.freq() > 0.0 {
                        voiced_blocks += 1;
                    }
                }
                if n >= 12000 {
                    power += y * y;
                    count += 1;
                }
            }
            let rms = (power / count as f32).sqrt();
            rms_values[timbre] = rms;
            assert!(finite, "timbre {timbre}");
            assert!(voiced_blocks > 10, "timbre {timbre} voiced_blocks {voiced_blocks}");
            assert!(peak <= 1.0, "timbre {timbre} peak {peak}");
        }
        assert!(rms_values.iter().all(|r| *r > 0.03), "timbre rms values: {rms_values:?}");
        let max_rms = rms_values.iter().copied().fold(0.0f32, f32::max);
        let min_rms = rms_values.iter().copied().fold(f32::MAX, f32::min);
        assert!(max_rms - min_rms > 0.03, "timbres too similar: {rms_values:?}");
    }
}
