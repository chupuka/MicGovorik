use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const SAMPLE_RATE: u32 = 48000;

fn default_agc_target_db() -> f32 { -14.0 }

fn default_voice_preset_name() -> Option<String> { Some(String::from("Ровный")) }

fn default_soundpad_pads() -> Vec<crate::soundpad::PadConfig> {
    (0..crate::soundpad::PAD_COUNT).map(crate::soundpad::default_pad).collect()
}

fn default_low_shelf_freq() -> f32 { 80.0 }

fn default_low_shelf_s() -> f32 { 1.0 }

fn default_high_shelf_freq() -> f32 { 10000.0 }

fn default_high_shelf_s() -> f32 { 1.0 }

pub fn db_to_linear(db: f32) -> f32 { 10.0f32.powf(db / 20.0) }

pub fn linear_to_db(lin: f32) -> f32 { 20.0 * lin.max(1.0e-6).log10() }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PresetCategory {
    #[default]
    Voice,
    Fun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DenoiserKind {
    RnNoise,
    #[default]
    DeepFilter3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicProfile {
    pub calibrated: bool,
    pub device_name: String,
    pub input_gain_db: f32,
    pub gate_open_db: f32,
    pub gate_close_db: f32,
    pub rnnoise_mix: f32,
    pub high_pass_hz: f32,
    pub lock_to_presets: bool,
    pub denoiser: DenoiserKind,
}

impl Default for MicProfile {
    fn default() -> Self {
        Self {
            calibrated: false,
            device_name: String::new(),
            input_gain_db: 0.0,
            gate_open_db: -42.0,
            gate_close_db: -48.0,
            rnnoise_mix: 0.65,
            high_pass_hz: 85.0,
            lock_to_presets: true,
            denoiser: DenoiserKind::DeepFilter3,
        }
    }
}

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
        self.hp_freq = clamp_f(self.hp_freq, 40.0, 160.0, 80.0);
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

fn app_data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("VoiceDSP")
    } else if let Some(profile) = std::env::var_os("USERPROFILE") {
        PathBuf::from(profile).join("AppData").join("Roaming").join("VoiceDSP")
    } else {
        PathBuf::from("VoiceDSP")
    }
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn presets_path() -> PathBuf {
    app_data_dir().join("presets.json")
}

pub fn sounds_dir_path() -> PathBuf {
    app_data_dir().join("sounds")
}

pub fn ensure_sounds_dir() -> std::io::Result<PathBuf> {
    let dir = sounds_dir_path();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn load_config() -> Config {
    let path = config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Config>(&text).map(|c| c.sanitized()).unwrap_or_default(),
        Err(_) => Config::default(),
    }
}

pub fn save_config(config: &Config) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(config).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn autostart_in_tray_enabled() -> bool {
    unsafe {
        use windows_sys::Win32::System::Registry::*;
        let subkey = wide_null("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let name = wide_null("MicGovorik");
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
            return false;
        }
        let mut typ: u32 = 0;
        let mut size: u32 = 0;
        let rc = RegQueryValueExW(hkey, name.as_ptr(), std::ptr::null_mut(), &mut typ, std::ptr::null_mut(), &mut size);
        let exists = rc == 0 && size > 0;
        RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart_in_tray(enabled: bool) -> bool {
    unsafe {
        use windows_sys::Win32::System::Registry::*;
        let subkey = wide_null("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let name = wide_null("MicGovorik");
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE | KEY_QUERY_VALUE, &mut hkey) != 0 {
            return false;
        }
        let ok = if enabled {
            let exe = std::env::current_exe().unwrap_or_default();
            let value = format!("\"{}\" --tray", exe.display());
            let wide_value = wide_null(&value);
            let data = std::slice::from_raw_parts(wide_value.as_ptr() as *const u8, wide_value.len() * 2);
            RegSetValueExW(hkey, name.as_ptr(), 0, REG_SZ, data.as_ptr(), data.len() as u32) == 0
        } else {
            RegDeleteValueW(hkey, name.as_ptr()) == 0
        };
        RegCloseKey(hkey);
        ok
    }
}

pub fn spawn_config_saver() -> std::sync::mpsc::Sender<Config> {
    let (tx, rx) = std::sync::mpsc::channel::<Config>();
    std::thread::spawn(move || {
        let mut latest: Option<Config> = None;
        loop {
            match rx.recv() {
                Ok(cfg) => {
                    latest = Some(cfg);
                    loop {
                        match rx.try_recv() {
                            Ok(c) => latest = Some(c),
                            Err(_) => break,
                        }
                    }
                    if let Some(c) = latest.take() {
                        let _ = save_config(&c);
                    }
                }
                Err(_) => {
                    if let Some(c) = latest.take() {
                        let _ = save_config(&c);
                    }
                    break;
                }
            }
        }
    });
    tx
}

fn store_f32(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

macro_rules! dsp_shared {
    (bools: [$($b:ident),+ $(,)?], floats: [$($f:ident),+ $(,)?], extra_bools: [$($xb:ident),+ $(,)?], extra_floats: [$($xf:ident),+ $(,)?]) => {
        #[derive(Clone, Copy, Debug)]
        pub struct DspParams { $(pub $b: bool,)+ $(pub $f: f32,)+ }
        pub struct SharedParams { $(pub $b: AtomicBool,)+ $(pub $xb: AtomicBool,)+ $(pub $f: AtomicU32,)+ $(pub $xf: AtomicU32,)+ }
        impl SharedParams {
            pub fn new(config: &Config) -> Self {
                let shared = Self { $($b: AtomicBool::new(false),)+ $($xb: AtomicBool::new(false),)+ $($f: AtomicU32::new(0),)+ $($xf: AtomicU32::new(0),)+ };
                shared.apply(config);
                shared
            }
            pub fn apply(&self, c: &Config) {
                $(self.$b.store(c.$b, Ordering::Relaxed);)+
                $(store_f32(&self.$f, c.$f);)+
                $(self.$xb.store(c.$xb, Ordering::Relaxed);)+
                $(store_f32(&self.$xf, c.$xf);)+
            }
            pub fn snapshot(&self) -> DspParams {
                DspParams { $($b: self.$b.load(Ordering::Relaxed),)+ $($f: load_f32(&self.$f),)+ }
            }
        }
    };
}

dsp_shared! {
    bools: [bypass, noise_enabled, hp_enabled, low_shelf_enabled, mid_enabled, high_shelf_enabled, gate_enabled, comp_enabled, agc_enabled, pitch_enabled, saturation_enabled, radio_enabled, radio_noise, radio_roger, reverb_enabled, lowmid_enabled, presence_enabled],
    floats: [input_gain_db, noise_mix, hp_freq, low_shelf_gain_db, low_shelf_freq, low_shelf_s, mid_freq, mid_gain_db, mid_q, high_shelf_gain_db, high_shelf_freq, high_shelf_s, gate_threshold_db, gate_attack_ms, gate_release_ms, comp_threshold_db, comp_ratio, comp_attack_ms, comp_release_ms, comp_makeup_db, agc_target_db, pitch_semitones, pitch_mix, saturation_drive, saturation_mix, radio_drive, radio_mix, reverb_room_size, reverb_damping, reverb_mix, lowmid_freq, lowmid_gain_db, lowmid_q, presence_freq, presence_gain_db, presence_q],
    extra_bools: [monitor_enabled, voice_muted, pad_muted],
    extra_floats: [output_gain_db, monitor_gain_db]
}

impl SharedParams {
    pub fn voice_muted(&self) -> bool { self.voice_muted.load(Ordering::Relaxed) }
    pub fn pad_muted(&self) -> bool { self.pad_muted.load(Ordering::Relaxed) }
    pub fn output_gain_db(&self) -> f32 { load_f32(&self.output_gain_db) }
    pub fn monitor_gain_db(&self) -> f32 { load_f32(&self.monitor_gain_db) }
}
pub struct Meters {
    pub input_peak: AtomicU32,
    pub output_peak: AtomicU32,
    pub gain_reduction_db: AtomicU32,
    pub agc_gain_db: AtomicU32,
    pub noise_vad: AtomicU32,
    pub gate_open: AtomicBool,
    pub dropped_main_blocks: AtomicU32,
    pub dropped_monitor_blocks: AtomicU32,
    pub voice_zero_samples: AtomicU32,
    pub dsp_load_permille: AtomicU32,
    pub in_fill_samples: AtomicU32,
    pub raw_input_peak: AtomicU32,
    pub raw_input_rms_db: AtomicU32,
    pub calib_command: AtomicU32,
    pub calib_status: AtomicU32,
    pub calib_error: AtomicU32,
    pub calib_input_gain_db: AtomicU32,
    pub calib_gate_open_db: AtomicU32,
    pub calib_gate_close_db: AtomicU32,
    pub calib_noise_mix: AtomicU32,
    pub calib_agc_target_db: AtomicU32,
    pub calib_snr_db: AtomicU32,
    pub calib_noise_p90: AtomicU32,
    pub calib_high_pass_hz: AtomicU32,
}

impl Meters {
    pub fn new() -> Self {
        Self {
            input_peak: AtomicU32::new(0),
            output_peak: AtomicU32::new(0),
            gain_reduction_db: AtomicU32::new(0),
            agc_gain_db: AtomicU32::new(0),
            noise_vad: AtomicU32::new(0),
            gate_open: AtomicBool::new(false),
            dropped_main_blocks: AtomicU32::new(0),
            dropped_monitor_blocks: AtomicU32::new(0),
            voice_zero_samples: AtomicU32::new(0),
            dsp_load_permille: AtomicU32::new(0),
            in_fill_samples: AtomicU32::new(0),
            raw_input_peak: AtomicU32::new(0),
            raw_input_rms_db: AtomicU32::new(0),
            calib_command: AtomicU32::new(0),
            calib_status: AtomicU32::new(0),
            calib_error: AtomicU32::new(0),
            calib_input_gain_db: AtomicU32::new(0),
            calib_gate_open_db: AtomicU32::new(0),
            calib_gate_close_db: AtomicU32::new(0),
            calib_noise_mix: AtomicU32::new(0),
            calib_agc_target_db: AtomicU32::new(0),
            calib_snr_db: AtomicU32::new(0),
            calib_noise_p90: AtomicU32::new(0),
            calib_high_pass_hz: AtomicU32::new(0),
        }
    }

    pub fn input_peak(&self) -> f32 { load_f32(&self.input_peak) }

    pub fn output_peak(&self) -> f32 { load_f32(&self.output_peak) }

    pub fn gain_reduction_db(&self) -> f32 { load_f32(&self.gain_reduction_db) }

    pub fn agc_gain_db(&self) -> f32 { load_f32(&self.agc_gain_db) }

    pub fn noise_vad(&self) -> f32 { load_f32(&self.noise_vad) }

    pub fn dropped_main_blocks(&self) -> u32 { self.dropped_main_blocks.load(Ordering::Relaxed) }

    pub fn dropped_monitor_blocks(&self) -> u32 { self.dropped_monitor_blocks.load(Ordering::Relaxed) }

    pub fn dsp_load_percent(&self) -> f32 { self.dsp_load_permille.load(Ordering::Relaxed) as f32 / 10.0 }

    pub fn in_fill_samples(&self) -> u32 { self.in_fill_samples.load(Ordering::Relaxed) }

    pub fn calib_status(&self) -> u32 { self.calib_status.load(Ordering::Relaxed) }

    pub fn calib_error(&self) -> u32 { self.calib_error.load(Ordering::Relaxed) }

    pub fn calib_input_gain_db(&self) -> f32 { load_f32(&self.calib_input_gain_db) }

    pub fn calib_gate_open_db(&self) -> f32 { load_f32(&self.calib_gate_open_db) }

    pub fn calib_gate_close_db(&self) -> f32 { load_f32(&self.calib_gate_close_db) }

    pub fn calib_noise_mix(&self) -> f32 { load_f32(&self.calib_noise_mix) }

    pub fn calib_agc_target_db(&self) -> f32 { load_f32(&self.calib_agc_target_db) }

    pub fn calib_snr_db(&self) -> f32 { load_f32(&self.calib_snr_db) }

    pub fn calib_noise_p90(&self) -> f32 { load_f32(&self.calib_noise_p90) }

    pub fn calib_high_pass_hz(&self) -> f32 { load_f32(&self.calib_high_pass_hz) }

    pub fn raw_input_peak(&self) -> f32 { load_f32(&self.raw_input_peak) }

    pub fn raw_input_rms_db(&self) -> f32 { load_f32(&self.raw_input_rms_db) }

}


#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    pub config: Config,
    #[serde(default)]
    pub category: PresetCategory,
}

pub fn load_user_presets() -> Vec<UserPreset> {
    let path = presets_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Vec<UserPreset>>(&text).map(|list| list.into_iter().map(|mut p| { p.config = p.config.sanitized(); p }).collect()).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_user_presets(presets: &[UserPreset]) -> std::io::Result<()> {
    let path = presets_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(presets).map_err(std::io::Error::other)?;
    std::fs::write(&path, text)
}

pub fn factory_presets() -> Vec<(&'static str, Config, PresetCategory)> {
    let mut rovny = Config::default();
    rovny.mid_gain_db = 0.0;
    rovny.lowmid_enabled = false;
    rovny.presence_enabled = false;
    rovny.comp_ratio = 2.0;
    let mut dictor = Config::default();
    dictor.low_shelf_gain_db = 3.0;
    dictor.lowmid_enabled = true; dictor.lowmid_freq = 250.0; dictor.lowmid_gain_db = -2.0;
    dictor.mid_gain_db = 0.0;
    dictor.presence_enabled = true; dictor.presence_freq = 3500.0; dictor.presence_gain_db = 2.5;
    dictor.high_shelf_gain_db = 1.5;
    dictor.comp_ratio = 3.5; dictor.comp_makeup_db = 2.0;
    dictor.comp_attack_ms = 8.0; dictor.comp_release_ms = 180.0;
    let mut teply = Config::default();
    teply.low_shelf_gain_db = 2.5;
    teply.lowmid_enabled = true; teply.lowmid_freq = 250.0; teply.lowmid_gain_db = 2.0;
    teply.mid_gain_db = 0.0;
    teply.presence_enabled = true; teply.presence_freq = 3500.0; teply.presence_gain_db = 0.5;
    teply.high_shelf_gain_db = -1.5;
    teply.comp_ratio = 2.5; teply.comp_makeup_db = 1.0;
    let mut chetky = Config::default();
    chetky.low_shelf_gain_db = -1.0;
    chetky.lowmid_enabled = true; chetky.lowmid_freq = 250.0; chetky.lowmid_gain_db = -3.0;
    chetky.mid_gain_db = 0.5;
    chetky.presence_enabled = true; chetky.presence_freq = 3500.0; chetky.presence_gain_db = 4.0;
    chetky.high_shelf_gain_db = 2.0;
    chetky.comp_ratio = 4.0; chetky.comp_makeup_db = 2.0;
    chetky.comp_attack_ms = 8.0; chetky.comp_release_ms = 150.0;
    let mut nochnoy = Config::default();
    nochnoy.low_shelf_gain_db = 1.5;
    nochnoy.lowmid_enabled = true; nochnoy.lowmid_freq = 250.0; nochnoy.lowmid_gain_db = -1.5;
    nochnoy.mid_gain_db = 0.0;
    nochnoy.presence_enabled = true; nochnoy.presence_freq = 3500.0; nochnoy.presence_gain_db = 2.0;
    nochnoy.comp_threshold_db = -20.0; nochnoy.comp_ratio = 4.5;
    nochnoy.comp_attack_ms = 5.0; nochnoy.comp_release_ms = 200.0; nochnoy.comp_makeup_db = 2.0;
    nochnoy.agc_enabled = true; nochnoy.agc_target_db = -12.0;
    nochnoy.gate_threshold_db = -54.0;
    let mut radiya = Config::default();
    radiya.hp_freq = 100.0;
    radiya.low_shelf_gain_db = -4.0;
    radiya.lowmid_enabled = true; radiya.lowmid_freq = 250.0; radiya.lowmid_gain_db = 2.0;
    radiya.mid_gain_db = 3.0;
    radiya.presence_enabled = true; radiya.presence_freq = 3500.0; radiya.presence_gain_db = -2.0;
    radiya.high_shelf_gain_db = -8.0;
    radiya.saturation_enabled = true; radiya.saturation_drive = 0.3; radiya.saturation_mix = 0.4;
    radiya.radio_enabled = true; radiya.radio_drive = 0.65; radiya.radio_mix = 0.9;
    radiya.radio_noise = true; radiya.radio_roger = true;
    radiya.comp_threshold_db = -14.0; radiya.comp_ratio = 6.0;
    radiya.comp_attack_ms = 3.0; radiya.comp_release_ms = 120.0; radiya.comp_makeup_db = 6.0;
    radiya.agc_enabled = false;
    let mut megafon = Config::default();
    megafon.hp_freq = 120.0;
    megafon.low_shelf_gain_db = -10.0;
    megafon.lowmid_enabled = false;
    megafon.mid_gain_db = 6.5;
    megafon.presence_enabled = true; megafon.presence_freq = 3500.0; megafon.presence_gain_db = 3.5;
    megafon.high_shelf_gain_db = -8.0;
    megafon.saturation_enabled = true; megafon.saturation_drive = 0.55; megafon.saturation_mix = 0.8;
    megafon.comp_threshold_db = -14.0; megafon.comp_ratio = 8.0;
    megafon.comp_attack_ms = 3.0; megafon.comp_release_ms = 120.0; megafon.comp_makeup_db = 8.0;
    megafon.agc_enabled = false;
    let mut demon = Config::default();
    demon.pitch_enabled = true; demon.pitch_semitones = -5.0; demon.pitch_mix = 1.0;
    demon.low_shelf_gain_db = 4.0;
    demon.lowmid_enabled = false;
    demon.mid_gain_db = 0.0;
    demon.presence_enabled = true; demon.presence_freq = 3500.0; demon.presence_gain_db = 3.0;
    demon.saturation_enabled = true; demon.saturation_drive = 0.45; demon.saturation_mix = 0.65;
    demon.reverb_enabled = true; demon.reverb_room_size = 0.55; demon.reverb_damping = 0.6; demon.reverb_mix = 0.22;
    demon.comp_ratio = 4.0; demon.comp_makeup_db = 2.0;
    let mut geliy = Config::default();
    geliy.pitch_enabled = true; geliy.pitch_semitones = 6.0; geliy.pitch_mix = 1.0;
    geliy.lowmid_enabled = false;
    geliy.mid_gain_db = 0.0;
    geliy.presence_enabled = true; geliy.presence_freq = 3500.0; geliy.presence_gain_db = 1.5;
    geliy.high_shelf_gain_db = -2.0;
    geliy.comp_threshold_db = -20.0; geliy.comp_ratio = 2.5; geliy.comp_makeup_db = 2.0;
    let mut stadion = Config::default();
    stadion.lowmid_enabled = false;
    stadion.mid_gain_db = 0.0;
    stadion.presence_enabled = true; stadion.presence_freq = 3500.0; stadion.presence_gain_db = 2.0;
    stadion.reverb_enabled = true; stadion.reverb_room_size = 0.7; stadion.reverb_damping = 0.5; stadion.reverb_mix = 0.38;
    stadion.comp_ratio = 3.0; stadion.comp_makeup_db = 2.0;
    let mut peregruz = Config::default();
    peregruz.low_shelf_gain_db = -2.0;
    peregruz.lowmid_enabled = false;
    peregruz.mid_gain_db = 1.0;
    peregruz.presence_enabled = true; peregruz.presence_freq = 3500.0; peregruz.presence_gain_db = 2.0;
    peregruz.high_shelf_gain_db = -2.0;
    peregruz.saturation_enabled = true; peregruz.saturation_drive = 0.85; peregruz.saturation_mix = 0.9;
    peregruz.comp_threshold_db = -12.0; peregruz.comp_ratio = 10.0;
    peregruz.comp_attack_ms = 2.0; peregruz.comp_release_ms = 100.0; peregruz.comp_makeup_db = 10.0;
    peregruz.agc_enabled = false;
    let mut presets = vec![
        ("Ровный", rovny, PresetCategory::Voice),
        ("Диктор", dictor, PresetCategory::Voice),
        ("Тёплый", teply, PresetCategory::Voice),
        ("Чёткий", chetky, PresetCategory::Voice),
        ("Ночной", nochnoy, PresetCategory::Voice),
        ("Рация", radiya, PresetCategory::Fun),
        ("Мегафон", megafon, PresetCategory::Fun),
        ("Демон", demon, PresetCategory::Fun),
        ("Гелий", geliy, PresetCategory::Fun),
        ("Стадион", stadion, PresetCategory::Fun),
        ("Перегруз", peregruz, PresetCategory::Fun),
    ];
    for (_, cfg, _) in &mut presets {
        if !cfg.pitch_enabled {
            cfg.pitch_semitones = 0.0; cfg.pitch_mix = 0.0;
        }
        if !cfg.saturation_enabled {
            cfg.saturation_drive = 0.0; cfg.saturation_mix = 0.0;
        }
        if !cfg.radio_enabled {
            cfg.radio_drive = 0.0; cfg.radio_mix = 0.0;
            cfg.radio_noise = false; cfg.radio_roger = false;
        }
        if !cfg.reverb_enabled {
            cfg.reverb_room_size = 0.0; cfg.reverb_damping = 0.0;
            cfg.reverb_mix = 0.0;
        }
    }
    presets
}
#[cfg(test)]
mod tests {
    use super::*;

    fn assert_db(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1.0e-6, "actual={actual}, expected={expected}");
    }

    #[test]
    fn flat_equalizer_is_unity() {
        let coefficients = eq_coefficients(&DEFAULT_BANDS);
        for i in 0..=1000 {
            let t = i as f64 / 1000.0;
            let frequency = 20.0 * 1000.0_f64.powf(t);
            assert_db(cascade_db(&coefficients, frequency), 0.0);
        }
    }

    #[test]
    fn peak_has_requested_center_gain() {
        let mut band = DEFAULT_BANDS[2];
        band.frequency = 1000.0;
        band.gain_db = 12.0;
        band.width = 2.0;
        let filter = band.coefficients();
        assert_db(filter.response_db(1000.0), 12.0);
    }

    #[test]
    fn low_shelf_has_correct_limits() {
        let mut band = DEFAULT_BANDS[0];
        band.gain_db = 12.0;
        let filter = band.coefficients();
        assert_db(filter.response_db(0.0), 12.0);
        assert_db(filter.response_db(band.frequency), 6.0);
        assert_db(filter.response_db(FS * 0.5), 0.0);
    }

    #[test]
    fn high_shelf_has_correct_limits() {
        let mut band = DEFAULT_BANDS[4];
        band.gain_db = -12.0;
        let filter = band.coefficients();
        assert_db(filter.response_db(0.0), 0.0);
        assert_db(filter.response_db(band.frequency), -6.0);
        assert_db(filter.response_db(FS * 0.5), -12.0);
    }

    #[test]
    fn disabled_band_is_identity_and_sanitized_clamps() {
        let mut band = DEFAULT_BANDS[2];
        band.gain_db = 12.0;
        band.enabled = false;
        let filter = band.coefficients();
        assert_db(filter.response_db(band.frequency), 0.0);
        let clamped = EqBand { kind: EqKind::Peak, frequency: 99_999.0, gain_db: 40.0, width: 30.0, enabled: true }.sanitized();
        assert!((clamped.frequency - 20_000.0).abs() < 1.0e-9);
        assert!((clamped.gain_db - 18.0).abs() < 1.0e-9);
        assert!((clamped.width - 12.0).abs() < 1.0e-9);
        let shelf = EqBand { kind: EqKind::LowShelf, frequency: 5.0, gain_db: -40.0, width: 3.0, enabled: true }.sanitized();
        assert!((shelf.frequency - 20.0).abs() < 1.0e-9);
        assert!((shelf.gain_db + 18.0).abs() < 1.0e-9);
        assert!((shelf.width - 1.0).abs() < 1.0e-9);
    }

    #[test]
    fn eq_bands_roundtrip_through_config() {
        let mut cfg = Config::default();
        let mut bands = DEFAULT_BANDS;
        bands[0].frequency = 120.0;
        bands[0].gain_db = -6.0;
        bands[0].width = 0.5;
        bands[2].frequency = 800.0;
        bands[2].gain_db = 6.0;
        bands[2].width = 2.5;
        bands[4].frequency = 9000.0;
        bands[4].gain_db = 3.0;
        bands[4].width = 0.7;
        bands[4].enabled = false;
        cfg.apply_eq_bands(&bands);
        let back = cfg.eq_bands();
        for i in 0..5 {
            assert!((back[i].frequency - bands[i].frequency).abs() < 1.0e-3);
            assert!((back[i].gain_db - bands[i].gain_db).abs() < 1.0e-3);
            assert!((back[i].width - bands[i].width).abs() < 1.0e-3);
            assert_eq!(back[i].enabled, bands[i].enabled);
        }
    }
}
