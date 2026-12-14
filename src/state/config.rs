use super::eq::{EqBand, EqKind};
use super::{DenoiserKind, MicProfile};
use serde::{Deserialize, Serialize};

fn default_agc_target_db() -> f32 { -14.0 }

fn default_voice_preset_name() -> Option<String> { Some(String::from("Студия")) }

fn default_soundpad_pads() -> Vec<crate::soundpad::PadConfig> {
    (0..crate::soundpad::PAD_COUNT).map(crate::soundpad::default_pad).collect()
}

fn default_low_shelf_freq() -> f32 { 80.0 }

fn default_low_shelf_s() -> f32 { 1.0 }

fn default_high_shelf_freq() -> f32 { 10000.0 }

fn default_high_shelf_s() -> f32 { 1.0 }

fn default_bitcrush_bits() -> f32 { 16.0 }

fn default_bitcrush_downsample() -> f32 { 1.0 }

fn default_ringmod_freq() -> f32 { 220.0 }

fn default_synth_mix() -> f32 { 1.0 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub monitor_device: Option<String>,
    pub monitor_enabled: bool,
    pub bypass: bool,
    pub input_gain_db: f32,
    pub noise_enabled: bool,
    pub noise_mix: f32,
    pub hp_enabled: bool,
    pub hp_freq: f32,
    #[serde(default)]
    pub agc_enabled: bool,
    #[serde(default = "default_agc_target_db")]
    pub agc_target_db: f32,
    pub low_shelf_enabled: bool,
    pub low_shelf_gain_db: f32,
    #[serde(default = "default_low_shelf_freq")]
    pub low_shelf_freq: f32,
    #[serde(default = "default_low_shelf_s")]
    pub low_shelf_s: f32,
    pub mid_enabled: bool,
    pub mid_freq: f32,
    pub mid_gain_db: f32,
    pub mid_q: f32,
    #[serde(default)]
    pub lowmid_enabled: bool,
    #[serde(default)]
    pub lowmid_freq: f32,
    #[serde(default)]
    pub lowmid_gain_db: f32,
    #[serde(default)]
    pub lowmid_q: f32,
    #[serde(default)]
    pub presence_enabled: bool,
    #[serde(default)]
    pub presence_freq: f32,
    #[serde(default)]
    pub presence_gain_db: f32,
    #[serde(default)]
    pub presence_q: f32,
    pub high_shelf_enabled: bool,
    pub high_shelf_gain_db: f32,
    #[serde(default = "default_high_shelf_freq")]
    pub high_shelf_freq: f32,
    #[serde(default = "default_high_shelf_s")]
    pub high_shelf_s: f32,
    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub gate_attack_ms: f32,
    pub gate_release_ms: f32,
    pub comp_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,
    #[serde(default)]
    pub pitch_enabled: bool,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub pitch_mix: f32,
    #[serde(default)]
    pub saturation_enabled: bool,
    #[serde(default)]
    pub saturation_drive: f32,
    #[serde(default)]
    pub saturation_mix: f32,
    #[serde(default)]
    pub radio_enabled: bool,
    #[serde(default)]
    pub radio_drive: f32,
    #[serde(default)]
    pub radio_mix: f32,
    #[serde(default)]
    pub radio_noise: bool,
    #[serde(default)]
    pub radio_roger: bool,
    #[serde(default)]
    pub reverb_enabled: bool,
    #[serde(default)]
    pub reverb_room_size: f32,
    #[serde(default)]
    pub reverb_damping: f32,
    #[serde(default)]
    pub reverb_mix: f32,
    #[serde(default)]
    pub distortion_enabled: bool,
    #[serde(default)]
    pub distortion_mode: f32,
    #[serde(default)]
    pub distortion_drive: f32,
    #[serde(default)]
    pub distortion_mix: f32,
    #[serde(default)]
    pub bitcrush_enabled: bool,
    #[serde(default = "default_bitcrush_bits")]
    pub bitcrush_bits: f32,
    #[serde(default = "default_bitcrush_downsample")]
    pub bitcrush_downsample: f32,
    #[serde(default)]
    pub ringmod_enabled: bool,
    #[serde(default = "default_ringmod_freq")]
    pub ringmod_freq: f32,
    #[serde(default)]
    pub ringmod_mix: f32,
    #[serde(default)]
    pub synth_enabled: bool,
    #[serde(default)]
    pub synth_mode: f32,
    #[serde(default)]
    pub synth_root: f32,
    #[serde(default)]
    pub synth_timbre: f32,
    #[serde(default = "default_synth_mix")]
    pub synth_mix: f32,
    #[serde(default)]
    pub viz_mode: u32,
    #[serde(default)]
    pub output_gain_db: f32,
    #[serde(default)]
    pub monitor_gain_db: f32,
    #[serde(default)]
    pub voice_muted: bool,
    #[serde(default)]
    pub pad_muted: bool,
    #[serde(default)]
    pub mic_profile: MicProfile,
    #[serde(default)]
    pub window_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub rack_open: bool,
    #[serde(default)]
    pub start_in_tray: bool,
    #[serde(default = "default_voice_preset_name")]
    pub default_voice_preset: Option<String>,
    #[serde(default)]
    pub preset_hotkeys: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub denoiser: DenoiserKind,
    #[serde(default = "default_soundpad_pads")]
    pub soundpad_pads: Vec<crate::soundpad::PadConfig>,
    #[serde(default)]
    pub soundpad_master_gain_db: f32,
    #[serde(default)]
    pub soundpad_pad_monitor: bool,
    #[serde(default)]
    pub soundpad_stop_hotkey: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            input_device: None,
            output_device: None,
            monitor_device: None,
            monitor_enabled: false,
            bypass: false,
            input_gain_db: 0.0,
            noise_enabled: true,
            noise_mix: 0.65,
            hp_enabled: true,
            hp_freq: 85.0,
            agc_enabled: true,
            agc_target_db: -14.0,
            low_shelf_enabled: true,
            low_shelf_gain_db: 0.0,
            low_shelf_freq: 80.0,
            low_shelf_s: 1.0,
            mid_enabled: true,
            mid_freq: 1000.0,
            mid_gain_db: 2.5,
            mid_q: 1.0,
            lowmid_enabled: false,
            lowmid_freq: 250.0,
            lowmid_gain_db: 0.0,
            lowmid_q: 1.0,
            presence_enabled: false,
            presence_freq: 3500.0,
            presence_gain_db: 0.0,
            presence_q: 1.0,
            high_shelf_enabled: true,
            high_shelf_gain_db: 0.0,
            high_shelf_freq: 10000.0,
            high_shelf_s: 1.0,
            gate_enabled: true,
            gate_threshold_db: -42.0,
            gate_attack_ms: 10.0,
            gate_release_ms: 150.0,
            comp_enabled: true,
            comp_threshold_db: -18.0,
            comp_ratio: 3.0,
            comp_attack_ms: 10.0,
            comp_release_ms: 150.0,
            comp_makeup_db: 0.0,
            pitch_enabled: false,
            pitch_semitones: 0.0,
            pitch_mix: 1.0,
            saturation_enabled: false,
            saturation_drive: 0.35,
            saturation_mix: 0.6,
            radio_enabled: false,
            radio_drive: 0.6,
            radio_mix: 0.8,
            radio_noise: true,
            radio_roger: true,
            reverb_enabled: false,
            reverb_room_size: 0.5,
            reverb_damping: 0.5,
            reverb_mix: 0.25,
            distortion_enabled: false,
            distortion_mode: 0.0,
            distortion_drive: 0.5,
            distortion_mix: 0.8,
            bitcrush_enabled: false,
            bitcrush_bits: 16.0,
            bitcrush_downsample: 1.0,
            ringmod_enabled: false,
            ringmod_freq: 220.0,
            ringmod_mix: 0.5,
            synth_enabled: false,
            synth_mode: 0.0,
            synth_root: 0.0,
            synth_timbre: 0.0,
            synth_mix: 1.0,
            viz_mode: 0,
            output_gain_db: 0.0,
            monitor_gain_db: 0.0,
            voice_muted: false,
            pad_muted: false,
            mic_profile: MicProfile::default(),
            window_pos: None,
            rack_open: false,
            start_in_tray: false,
            default_voice_preset: default_voice_preset_name(),
            preset_hotkeys: std::collections::BTreeMap::new(),
            denoiser: DenoiserKind::DeepFilter3,
            soundpad_pads: default_soundpad_pads(),
            soundpad_master_gain_db: 0.0,
            soundpad_pad_monitor: false,
            soundpad_stop_hotkey: None,
        }
    }
}

fn clamp_f(v: f32, lo: f32, hi: f32, def: f32) -> f32 { if v.is_finite() { v.clamp(lo, hi) } else { def } }

impl Config {
    pub fn sanitized(mut self) -> Self {
        self.input_gain_db = clamp_f(self.input_gain_db, -24.0, 36.0, 0.0);
        self.noise_mix = clamp_f(self.noise_mix, 0.0, 1.0, 1.0);
        self.hp_freq = clamp_f(self.hp_freq, 20.0, 500.0, 80.0);
        self.agc_target_db = clamp_f(self.agc_target_db, -24.0, -6.0, -14.0);
        self.low_shelf_gain_db = clamp_f(self.low_shelf_gain_db, -18.0, 18.0, 0.0);
        self.low_shelf_freq = clamp_f(self.low_shelf_freq, 20.0, 20_000.0, 80.0);
        self.low_shelf_s = clamp_f(self.low_shelf_s, 0.1, 1.0, 1.0);
        self.mid_freq = clamp_f(self.mid_freq, 20.0, 20_000.0, 1000.0);
        self.mid_gain_db = clamp_f(self.mid_gain_db, -18.0, 18.0, 0.0);
        self.mid_q = clamp_f(self.mid_q, 0.15, 12.0, 1.0);
        self.lowmid_freq = clamp_f(self.lowmid_freq, 20.0, 20_000.0, 250.0);
        self.lowmid_gain_db = clamp_f(self.lowmid_gain_db, -18.0, 18.0, 0.0);
        self.lowmid_q = clamp_f(self.lowmid_q, 0.15, 12.0, 1.0);
        self.presence_freq = clamp_f(self.presence_freq, 20.0, 20_000.0, 3500.0);
        self.presence_gain_db = clamp_f(self.presence_gain_db, -18.0, 18.0, 0.0);
        self.presence_q = clamp_f(self.presence_q, 0.15, 12.0, 1.0);
        self.high_shelf_gain_db = clamp_f(self.high_shelf_gain_db, -18.0, 18.0, 0.0);
        self.high_shelf_freq = clamp_f(self.high_shelf_freq, 20.0, 20_000.0, 10000.0);
        self.high_shelf_s = clamp_f(self.high_shelf_s, 0.1, 1.0, 1.0);
        self.gate_threshold_db = clamp_f(self.gate_threshold_db, -70.0, -10.0, -42.0);
        self.gate_attack_ms = clamp_f(self.gate_attack_ms, 0.1, 100.0, 10.0);
        self.gate_release_ms = clamp_f(self.gate_release_ms, 10.0, 1000.0, 150.0);
        self.comp_threshold_db = clamp_f(self.comp_threshold_db, -36.0, 0.0, -18.0);
        self.comp_ratio = clamp_f(self.comp_ratio, 1.0, 20.0, 4.0);
        self.comp_attack_ms = clamp_f(self.comp_attack_ms, 0.1, 100.0, 10.0);
        self.comp_release_ms = clamp_f(self.comp_release_ms, 10.0, 1000.0, 150.0);
        self.comp_makeup_db = clamp_f(self.comp_makeup_db, 0.0, 24.0, 0.0);
        self.pitch_semitones = clamp_f(self.pitch_semitones, -12.0, 12.0, 0.0);
        self.pitch_mix = clamp_f(self.pitch_mix, 0.0, 1.0, 1.0);
        self.saturation_drive = clamp_f(self.saturation_drive, 0.0, 1.0, 0.35);
        self.saturation_mix = clamp_f(self.saturation_mix, 0.0, 1.0, 0.6);
        self.radio_drive = clamp_f(self.radio_drive, 0.0, 1.0, 0.6);
        self.radio_mix = clamp_f(self.radio_mix, 0.0, 1.0, 0.8);
        self.reverb_room_size = clamp_f(self.reverb_room_size, 0.0, 1.0, 0.5);
        self.reverb_damping = clamp_f(self.reverb_damping, 0.0, 1.0, 0.5);
        self.reverb_mix = clamp_f(self.reverb_mix, 0.0, 1.0, 0.25);
        self.distortion_mode = clamp_f(self.distortion_mode, 0.0, 4.0, 0.0);
        self.distortion_drive = clamp_f(self.distortion_drive, 0.0, 1.0, 0.5);
        self.distortion_mix = clamp_f(self.distortion_mix, 0.0, 1.0, 0.8);
        self.bitcrush_bits = clamp_f(self.bitcrush_bits, 2.0, 16.0, 16.0).round();
        self.bitcrush_downsample = clamp_f(self.bitcrush_downsample, 1.0, 24.0, 1.0).round();
        self.ringmod_freq = clamp_f(self.ringmod_freq, 20.0, 1200.0, 220.0);
        self.ringmod_mix = clamp_f(self.ringmod_mix, 0.0, 1.0, 0.5);
        self.synth_timbre = clamp_f(self.synth_timbre, 0.0, 3.0, 0.0).round();
        self.synth_mix = clamp_f(self.synth_mix, 0.0, 1.0, 1.0);
        let raw_synth_mode = self.synth_mode.round();
        if raw_synth_mode == 3.0 {
            self.synth_mode = 2.0;
            self.synth_timbre = 3.0;
        } else if raw_synth_mode == 1.0 || raw_synth_mode == 2.0 || raw_synth_mode == 4.0 {
            self.synth_mode = raw_synth_mode;
        } else {
            self.synth_mode = 0.0;
        }
        self.synth_root = clamp_f(self.synth_root, 0.0, 11.0, 0.0).round();
        self.viz_mode = self.viz_mode.min(2);
        self.output_gain_db = clamp_f(self.output_gain_db, -30.0, 12.0, 0.0);
        self.monitor_gain_db = clamp_f(self.monitor_gain_db, -30.0, 12.0, 0.0);
        self.mic_profile.input_gain_db = clamp_f(self.mic_profile.input_gain_db, -24.0, 36.0, 0.0);
        self.mic_profile.gate_open_db = clamp_f(self.mic_profile.gate_open_db, -70.0, -10.0, -42.0);
        self.mic_profile.gate_close_db = clamp_f(self.mic_profile.gate_close_db, -76.0, -10.0, -48.0);
        self.mic_profile.rnnoise_mix = clamp_f(self.mic_profile.rnnoise_mix, 0.0, 1.0, 0.65);
        self.mic_profile.high_pass_hz = clamp_f(self.mic_profile.high_pass_hz, 20.0, 500.0, 100.0);
        if let Some(p) = self.window_pos {
            if !p[0].is_finite() || !p[1].is_finite() {
                self.window_pos = None;
            }
        }
        self.preset_hotkeys.retain(|name, text| !name.trim().is_empty() && !text.trim().is_empty());
        let sp = crate::soundpad::SoundpadConfig {
            pads: std::mem::take(&mut self.soundpad_pads),
            master_gain_db: self.soundpad_master_gain_db,
            pad_monitor: self.soundpad_pad_monitor,
            stop_hotkey: self.soundpad_stop_hotkey.take(),
        }
        .sanitized();
        self.soundpad_pads = sp.pads;
        self.soundpad_master_gain_db = sp.master_gain_db;
        self.soundpad_pad_monitor = sp.pad_monitor;
        self.soundpad_stop_hotkey = sp.stop_hotkey;
        if self.default_voice_preset.as_deref().map(|n| n.trim().is_empty()).unwrap_or(false) {
            self.default_voice_preset = None;
        }
        self
    }
}

impl Config {
    pub fn eq_bands(&self) -> [EqBand; 5] {
        [
            EqBand { kind: EqKind::LowShelf, frequency: f64::from(self.low_shelf_freq), gain_db: f64::from(self.low_shelf_gain_db), width: f64::from(self.low_shelf_s), enabled: self.low_shelf_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(self.lowmid_freq), gain_db: f64::from(self.lowmid_gain_db), width: f64::from(self.lowmid_q), enabled: self.lowmid_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(self.mid_freq), gain_db: f64::from(self.mid_gain_db), width: f64::from(self.mid_q), enabled: self.mid_enabled },
            EqBand { kind: EqKind::Peak, frequency: f64::from(self.presence_freq), gain_db: f64::from(self.presence_gain_db), width: f64::from(self.presence_q), enabled: self.presence_enabled },
            EqBand { kind: EqKind::HighShelf, frequency: f64::from(self.high_shelf_freq), gain_db: f64::from(self.high_shelf_gain_db), width: f64::from(self.high_shelf_s), enabled: self.high_shelf_enabled },
        ]
    }

    pub fn apply_eq_bands(&mut self, bands: &[EqBand; 5]) {
        let b: [EqBand; 5] = std::array::from_fn(|i| bands[i].sanitized());
        self.low_shelf_freq = b[0].frequency as f32;
        self.low_shelf_gain_db = b[0].gain_db as f32;
        self.low_shelf_s = b[0].width as f32;
        self.low_shelf_enabled = b[0].enabled;
        self.lowmid_freq = b[1].frequency as f32;
        self.lowmid_gain_db = b[1].gain_db as f32;
        self.lowmid_q = b[1].width as f32;
        self.lowmid_enabled = b[1].enabled;
        self.mid_freq = b[2].frequency as f32;
        self.mid_gain_db = b[2].gain_db as f32;
        self.mid_q = b[2].width as f32;
        self.mid_enabled = b[2].enabled;
        self.presence_freq = b[3].frequency as f32;
        self.presence_gain_db = b[3].gain_db as f32;
        self.presence_q = b[3].width as f32;
        self.presence_enabled = b[3].enabled;
        self.high_shelf_freq = b[4].frequency as f32;
        self.high_shelf_gain_db = b[4].gain_db as f32;
        self.high_shelf_s = b[4].width as f32;
        self.high_shelf_enabled = b[4].enabled;
    }
}

