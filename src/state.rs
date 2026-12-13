use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const SAMPLE_RATE: u32 = 48000;

pub fn db_to_linear(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}

pub fn linear_to_db(lin: f32) -> f32 {
    20.0 * lin.max(1.0e-6).log10()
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
    pub low_shelf_enabled: bool,
    pub low_shelf_gain_db: f32,
    pub mid_enabled: bool,
    pub mid_freq: f32,
    pub mid_gain_db: f32,
    pub mid_q: f32,
    pub high_shelf_enabled: bool,
    pub high_shelf_gain_db: f32,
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
            noise_mix: 1.0,
            hp_enabled: true,
            hp_freq: 80.0,
            low_shelf_enabled: true,
            low_shelf_gain_db: 0.0,
            mid_enabled: true,
            mid_freq: 1000.0,
            mid_gain_db: 0.0,
            mid_q: 1.0,
            high_shelf_enabled: true,
            high_shelf_gain_db: 0.0,
            gate_enabled: true,
            gate_threshold_db: -45.0,
            gate_attack_ms: 10.0,
            gate_release_ms: 150.0,
            comp_enabled: true,
            comp_threshold_db: -18.0,
            comp_ratio: 4.0,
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
        }
    }
}

fn clamp_f(v: f32, lo: f32, hi: f32, def: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { def }
}

impl Config {
    pub fn sanitized(mut self) -> Self {
        self.input_gain_db = clamp_f(self.input_gain_db, -12.0, 24.0, 0.0);
        self.noise_mix = clamp_f(self.noise_mix, 0.0, 1.0, 1.0);
        self.hp_freq = clamp_f(self.hp_freq, 40.0, 160.0, 80.0);
        self.low_shelf_gain_db = clamp_f(self.low_shelf_gain_db, -15.0, 15.0, 0.0);
        self.mid_freq = clamp_f(self.mid_freq, 400.0, 2500.0, 1000.0);
        self.mid_gain_db = clamp_f(self.mid_gain_db, -15.0, 15.0, 0.0);
        self.mid_q = clamp_f(self.mid_q, 0.5, 4.0, 1.0);
        self.high_shelf_gain_db = clamp_f(self.high_shelf_gain_db, -15.0, 15.0, 0.0);
        self.gate_threshold_db = clamp_f(self.gate_threshold_db, -70.0, -10.0, -45.0);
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
        self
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
    std::fs::write(&path, text)
}

#[derive(Clone, Copy, Debug)]
pub struct DspParams {
    pub bypass: bool,
    pub input_gain_db: f32,
    pub noise_enabled: bool,
    pub noise_mix: f32,
    pub hp_enabled: bool,
    pub hp_freq: f32,
    pub low_shelf_enabled: bool,
    pub low_shelf_gain_db: f32,
    pub mid_enabled: bool,
    pub mid_freq: f32,
    pub mid_gain_db: f32,
    pub mid_q: f32,
    pub high_shelf_enabled: bool,
    pub high_shelf_gain_db: f32,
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
    pub pitch_enabled: bool,
    pub pitch_semitones: f32,
    pub pitch_mix: f32,
    pub saturation_enabled: bool,
    pub saturation_drive: f32,
    pub saturation_mix: f32,
    pub radio_enabled: bool,
    pub radio_drive: f32,
    pub radio_mix: f32,
    pub radio_noise: bool,
    pub radio_roger: bool,
    pub reverb_enabled: bool,
    pub reverb_room_size: f32,
    pub reverb_damping: f32,
    pub reverb_mix: f32,
}

fn store_f32(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

pub struct SharedParams {
    pub bypass: AtomicBool,
    pub monitor_enabled: AtomicBool,
    pub noise_enabled: AtomicBool,
    pub hp_enabled: AtomicBool,
    pub low_shelf_enabled: AtomicBool,
    pub mid_enabled: AtomicBool,
    pub high_shelf_enabled: AtomicBool,
    pub gate_enabled: AtomicBool,
    pub comp_enabled: AtomicBool,
    pub pitch_enabled: AtomicBool,
    pub saturation_enabled: AtomicBool,
    pub radio_enabled: AtomicBool,
    pub radio_noise: AtomicBool,
    pub radio_roger: AtomicBool,
    pub reverb_enabled: AtomicBool,
    pub input_gain_db: AtomicU32,
    pub noise_mix: AtomicU32,
    pub hp_freq: AtomicU32,
    pub low_shelf_gain_db: AtomicU32,
    pub mid_freq: AtomicU32,
    pub mid_gain_db: AtomicU32,
    pub mid_q: AtomicU32,
    pub high_shelf_gain_db: AtomicU32,
    pub gate_threshold_db: AtomicU32,
    pub gate_attack_ms: AtomicU32,
    pub gate_release_ms: AtomicU32,
    pub comp_threshold_db: AtomicU32,
    pub comp_ratio: AtomicU32,
    pub comp_attack_ms: AtomicU32,
    pub comp_release_ms: AtomicU32,
    pub comp_makeup_db: AtomicU32,
    pub pitch_semitones: AtomicU32,
    pub pitch_mix: AtomicU32,
    pub saturation_drive: AtomicU32,
    pub saturation_mix: AtomicU32,
    pub radio_drive: AtomicU32,
    pub radio_mix: AtomicU32,
    pub reverb_room_size: AtomicU32,
    pub reverb_damping: AtomicU32,
    pub reverb_mix: AtomicU32,
}

impl SharedParams {
    pub fn new(config: &Config) -> Self {
        let shared = Self {
            bypass: AtomicBool::new(false),
            monitor_enabled: AtomicBool::new(false),
            noise_enabled: AtomicBool::new(false),
            hp_enabled: AtomicBool::new(false),
            low_shelf_enabled: AtomicBool::new(false),
            mid_enabled: AtomicBool::new(false),
            high_shelf_enabled: AtomicBool::new(false),
            gate_enabled: AtomicBool::new(false),
            comp_enabled: AtomicBool::new(false),
            pitch_enabled: AtomicBool::new(false),
            saturation_enabled: AtomicBool::new(false),
            radio_enabled: AtomicBool::new(false),
            radio_noise: AtomicBool::new(false),
            radio_roger: AtomicBool::new(false),
            reverb_enabled: AtomicBool::new(false),
            input_gain_db: AtomicU32::new(0),
            noise_mix: AtomicU32::new(0),
            hp_freq: AtomicU32::new(0),
            low_shelf_gain_db: AtomicU32::new(0),
            mid_freq: AtomicU32::new(0),
            mid_gain_db: AtomicU32::new(0),
            mid_q: AtomicU32::new(0),
            high_shelf_gain_db: AtomicU32::new(0),
            gate_threshold_db: AtomicU32::new(0),
            gate_attack_ms: AtomicU32::new(0),
            gate_release_ms: AtomicU32::new(0),
            comp_threshold_db: AtomicU32::new(0),
            comp_ratio: AtomicU32::new(0),
            comp_attack_ms: AtomicU32::new(0),
            comp_release_ms: AtomicU32::new(0),
            comp_makeup_db: AtomicU32::new(0),
            pitch_semitones: AtomicU32::new(0),
            pitch_mix: AtomicU32::new(0),
            saturation_drive: AtomicU32::new(0),
            saturation_mix: AtomicU32::new(0),
            radio_drive: AtomicU32::new(0),
            radio_mix: AtomicU32::new(0),
            reverb_room_size: AtomicU32::new(0),
            reverb_damping: AtomicU32::new(0),
            reverb_mix: AtomicU32::new(0),
        };
        shared.apply(config);
        shared
    }

    pub fn apply(&self, c: &Config) {
        self.bypass.store(c.bypass, Ordering::Relaxed);
        self.monitor_enabled.store(c.monitor_enabled, Ordering::Relaxed);
        self.noise_enabled.store(c.noise_enabled, Ordering::Relaxed);
        self.hp_enabled.store(c.hp_enabled, Ordering::Relaxed);
        self.low_shelf_enabled.store(c.low_shelf_enabled, Ordering::Relaxed);
        self.mid_enabled.store(c.mid_enabled, Ordering::Relaxed);
        self.high_shelf_enabled.store(c.high_shelf_enabled, Ordering::Relaxed);
        self.gate_enabled.store(c.gate_enabled, Ordering::Relaxed);
        self.comp_enabled.store(c.comp_enabled, Ordering::Relaxed);
        self.pitch_enabled.store(c.pitch_enabled, Ordering::Relaxed);
        self.saturation_enabled.store(c.saturation_enabled, Ordering::Relaxed);
        self.radio_enabled.store(c.radio_enabled, Ordering::Relaxed);
        self.radio_noise.store(c.radio_noise, Ordering::Relaxed);
        self.radio_roger.store(c.radio_roger, Ordering::Relaxed);
        self.reverb_enabled.store(c.reverb_enabled, Ordering::Relaxed);
        store_f32(&self.input_gain_db, c.input_gain_db);
        store_f32(&self.noise_mix, c.noise_mix);
        store_f32(&self.hp_freq, c.hp_freq);
        store_f32(&self.low_shelf_gain_db, c.low_shelf_gain_db);
        store_f32(&self.mid_freq, c.mid_freq);
        store_f32(&self.mid_gain_db, c.mid_gain_db);
        store_f32(&self.mid_q, c.mid_q);
        store_f32(&self.high_shelf_gain_db, c.high_shelf_gain_db);
        store_f32(&self.gate_threshold_db, c.gate_threshold_db);
        store_f32(&self.gate_attack_ms, c.gate_attack_ms);
        store_f32(&self.gate_release_ms, c.gate_release_ms);
        store_f32(&self.comp_threshold_db, c.comp_threshold_db);
        store_f32(&self.comp_ratio, c.comp_ratio);
        store_f32(&self.comp_attack_ms, c.comp_attack_ms);
        store_f32(&self.comp_release_ms, c.comp_release_ms);
        store_f32(&self.comp_makeup_db, c.comp_makeup_db);
        store_f32(&self.pitch_semitones, c.pitch_semitones);
        store_f32(&self.pitch_mix, c.pitch_mix);
        store_f32(&self.saturation_drive, c.saturation_drive);
        store_f32(&self.saturation_mix, c.saturation_mix);
        store_f32(&self.radio_drive, c.radio_drive);
        store_f32(&self.radio_mix, c.radio_mix);
        store_f32(&self.reverb_room_size, c.reverb_room_size);
        store_f32(&self.reverb_damping, c.reverb_damping);
        store_f32(&self.reverb_mix, c.reverb_mix);
    }

    pub fn snapshot(&self) -> DspParams {
        DspParams {
            bypass: self.bypass.load(Ordering::Relaxed),
            input_gain_db: load_f32(&self.input_gain_db),
            noise_enabled: self.noise_enabled.load(Ordering::Relaxed),
            noise_mix: load_f32(&self.noise_mix),
            hp_enabled: self.hp_enabled.load(Ordering::Relaxed),
            hp_freq: load_f32(&self.hp_freq),
            low_shelf_enabled: self.low_shelf_enabled.load(Ordering::Relaxed),
            low_shelf_gain_db: load_f32(&self.low_shelf_gain_db),
            mid_enabled: self.mid_enabled.load(Ordering::Relaxed),
            mid_freq: load_f32(&self.mid_freq),
            mid_gain_db: load_f32(&self.mid_gain_db),
            mid_q: load_f32(&self.mid_q),
            high_shelf_enabled: self.high_shelf_enabled.load(Ordering::Relaxed),
            high_shelf_gain_db: load_f32(&self.high_shelf_gain_db),
            gate_enabled: self.gate_enabled.load(Ordering::Relaxed),
            gate_threshold_db: load_f32(&self.gate_threshold_db),
            gate_attack_ms: load_f32(&self.gate_attack_ms),
            gate_release_ms: load_f32(&self.gate_release_ms),
            comp_enabled: self.comp_enabled.load(Ordering::Relaxed),
            comp_threshold_db: load_f32(&self.comp_threshold_db),
            comp_ratio: load_f32(&self.comp_ratio),
            comp_attack_ms: load_f32(&self.comp_attack_ms),
            comp_release_ms: load_f32(&self.comp_release_ms),
            comp_makeup_db: load_f32(&self.comp_makeup_db),
            pitch_enabled: self.pitch_enabled.load(Ordering::Relaxed),
            pitch_semitones: load_f32(&self.pitch_semitones),
            pitch_mix: load_f32(&self.pitch_mix),
            saturation_enabled: self.saturation_enabled.load(Ordering::Relaxed),
            saturation_drive: load_f32(&self.saturation_drive),
            saturation_mix: load_f32(&self.saturation_mix),
            radio_enabled: self.radio_enabled.load(Ordering::Relaxed),
            radio_drive: load_f32(&self.radio_drive),
            radio_mix: load_f32(&self.radio_mix),
            radio_noise: self.radio_noise.load(Ordering::Relaxed),
            radio_roger: self.radio_roger.load(Ordering::Relaxed),
            reverb_enabled: self.reverb_enabled.load(Ordering::Relaxed),
            reverb_room_size: load_f32(&self.reverb_room_size),
            reverb_damping: load_f32(&self.reverb_damping),
            reverb_mix: load_f32(&self.reverb_mix),
        }
    }
}

pub struct Meters {
    pub input_peak: AtomicU32,
    pub output_peak: AtomicU32,
    pub gain_reduction_db: AtomicU32,
    pub noise_vad: AtomicU32,
    pub gate_open: AtomicBool,
}

impl Meters {
    pub fn new() -> Self {
        Self {
            input_peak: AtomicU32::new(0),
            output_peak: AtomicU32::new(0),
            gain_reduction_db: AtomicU32::new(0),
            noise_vad: AtomicU32::new(0),
            gate_open: AtomicBool::new(false),
        }
    }

    pub fn input_peak(&self) -> f32 {
        load_f32(&self.input_peak)
    }

    pub fn output_peak(&self) -> f32 {
        load_f32(&self.output_peak)
    }

    pub fn gain_reduction_db(&self) -> f32 {
        load_f32(&self.gain_reduction_db)
    }

    pub fn noise_vad(&self) -> f32 {
        load_f32(&self.noise_vad)
    }
}

impl Default for Meters {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    pub config: Config,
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

pub fn factory_presets() -> Vec<(&'static str, Config)> {
    let mut discord = Config::default();
    discord.noise_enabled = true;
    discord.noise_mix = 1.0;
    discord.hp_enabled = true;
    discord.hp_freq = 80.0;
    discord.comp_enabled = true;
    discord.comp_threshold_db = -18.0;
    discord.comp_ratio = 3.0;
    discord.comp_attack_ms = 10.0;
    discord.comp_release_ms = 150.0;
    discord.comp_makeup_db = 0.0;
    let mut podcast = Config::default();
    podcast.noise_enabled = true;
    podcast.noise_mix = 0.9;
    podcast.hp_enabled = true;
    podcast.hp_freq = 60.0;
    podcast.low_shelf_gain_db = 4.0;
    podcast.mid_freq = 2400.0;
    podcast.mid_gain_db = 3.0;
    podcast.high_shelf_gain_db = 3.0;
    podcast.saturation_enabled = true;
    podcast.saturation_drive = 0.35;
    podcast.saturation_mix = 0.6;
    podcast.comp_threshold_db = -20.0;
    podcast.comp_ratio = 5.0;
    podcast.comp_attack_ms = 5.0;
    podcast.comp_release_ms = 180.0;
    podcast.comp_makeup_db = 4.0;
    podcast.gate_threshold_db = -48.0;
    let mut warm_bass = Config::default();
    warm_bass.noise_enabled = true;
    warm_bass.noise_mix = 0.9;
    warm_bass.hp_enabled = true;
    warm_bass.hp_freq = 50.0;
    warm_bass.low_shelf_gain_db = 6.0;
    warm_bass.mid_freq = 400.0;
    warm_bass.mid_gain_db = -2.0;
    warm_bass.high_shelf_gain_db = -2.0;
    warm_bass.pitch_enabled = true;
    warm_bass.pitch_semitones = -1.5;
    warm_bass.pitch_mix = 0.35;
    warm_bass.saturation_enabled = true;
    warm_bass.saturation_drive = 0.45;
    warm_bass.saturation_mix = 0.7;
    warm_bass.comp_threshold_db = -16.0;
    warm_bass.comp_ratio = 3.0;
    warm_bass.comp_makeup_db = 3.0;
    let mut radio = Config::default();
    radio.noise_enabled = true;
    radio.noise_mix = 0.85;
    radio.hp_enabled = true;
    radio.hp_freq = 100.0;
    radio.gate_threshold_db = -42.0;
    radio.gate_attack_ms = 5.0;
    radio.gate_release_ms = 200.0;
    radio.radio_enabled = true;
    radio.radio_drive = 0.7;
    radio.radio_mix = 0.85;
    radio.radio_noise = true;
    radio.radio_roger = true;
    radio.saturation_enabled = false;
    radio.comp_threshold_db = -14.0;
    radio.comp_ratio = 6.0;
    radio.comp_attack_ms = 3.0;
    radio.comp_release_ms = 120.0;
    radio.comp_makeup_db = 6.0;
    let mut demon = Config::default();
    demon.noise_enabled = true;
    demon.noise_mix = 0.9;
    demon.hp_enabled = true;
    demon.hp_freq = 70.0;
    demon.low_shelf_gain_db = 3.0;
    demon.high_shelf_gain_db = -4.0;
    demon.pitch_enabled = true;
    demon.pitch_semitones = -4.5;
    demon.pitch_mix = 1.0;
    demon.saturation_enabled = true;
    demon.saturation_drive = 0.55;
    demon.saturation_mix = 0.8;
    demon.reverb_enabled = true;
    demon.reverb_room_size = 0.65;
    demon.reverb_damping = 0.6;
    demon.reverb_mix = 0.18;
    demon.comp_threshold_db = -18.0;
    demon.comp_ratio = 4.0;
    demon.comp_makeup_db = 2.0;
    let mut anime = Config::default();
    anime.noise_enabled = true;
    anime.noise_mix = 0.9;
    anime.hp_enabled = true;
    anime.hp_freq = 90.0;
    anime.high_shelf_gain_db = 5.0;
    anime.pitch_enabled = true;
    anime.pitch_semitones = 5.0;
    anime.pitch_mix = 1.0;
    anime.comp_threshold_db = -20.0;
    anime.comp_ratio = 2.5;
    anime.comp_makeup_db = 2.0;
    let mut presets = vec![
        ("Чистый Discord", discord),
        ("Подкаст / Диктор", podcast),
        ("Тёплый бас", warm_bass),
        ("Рация / Тактический", radio),
        ("Демон / Низкий голос", demon),
        ("Аниме / Гелий", anime),
    ];
    for (_, cfg) in &mut presets {
        if !cfg.pitch_enabled {
            cfg.pitch_semitones = 0.0;
            cfg.pitch_mix = 0.0;
        }
        if !cfg.saturation_enabled {
            cfg.saturation_drive = 0.0;
            cfg.saturation_mix = 0.0;
        }
        if !cfg.radio_enabled {
            cfg.radio_drive = 0.0;
            cfg.radio_mix = 0.0;
            cfg.radio_noise = false;
            cfg.radio_roger = false;
        }
        if !cfg.reverb_enabled {
            cfg.reverb_room_size = 0.0;
            cfg.reverb_damping = 0.0;
            cfg.reverb_mix = 0.0;
        }
    }
    presets
}
