use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const SAMPLE_RATE: u32 = 48000;

fn default_agc_target_db() -> f32 {
    -14.0
}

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
    #[serde(default)]
    pub agc_enabled: bool,
    #[serde(default = "default_agc_target_db")]
    pub agc_target_db: f32,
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
    #[serde(default)]
    pub output_gain_db: f32,
    #[serde(default)]
    pub monitor_gain_db: f32,
    #[serde(default)]
    pub voice_muted: bool,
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
            noise_mix: 0.9,
            hp_enabled: true,
            hp_freq: 85.0,
            agc_enabled: true,
            agc_target_db: -14.0,
            low_shelf_enabled: true,
            low_shelf_gain_db: 0.0,
            mid_enabled: true,
            mid_freq: 4500.0,
            mid_gain_db: 2.5,
            mid_q: 1.0,
            high_shelf_enabled: true,
            high_shelf_gain_db: 0.0,
            gate_enabled: true,
            gate_threshold_db: -45.0,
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
        }
    }
}

fn clamp_f(v: f32, lo: f32, hi: f32, def: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { def }
}

impl Config {
    pub fn sanitized(mut self) -> Self {
        self.input_gain_db = clamp_f(self.input_gain_db, -12.0, 36.0, 0.0);
        self.noise_mix = clamp_f(self.noise_mix, 0.0, 1.0, 1.0);
        self.hp_freq = clamp_f(self.hp_freq, 40.0, 160.0, 80.0);
        self.agc_target_db = clamp_f(self.agc_target_db, -24.0, -6.0, -14.0);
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
        self.output_gain_db = clamp_f(self.output_gain_db, -30.0, 12.0, 0.0);
        self.monitor_gain_db = clamp_f(self.monitor_gain_db, -30.0, 12.0, 0.0);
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
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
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
    pub agc_enabled: bool,
    pub agc_target_db: f32,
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
    pub agc_enabled: AtomicBool,
    pub agc_target_db: AtomicU32,
    pub pitch_semitones: AtomicU32,
    pub pitch_mix: AtomicU32,
    pub saturation_drive: AtomicU32,
    pub saturation_mix: AtomicU32,
    pub radio_drive: AtomicU32,
    pub radio_mix: AtomicU32,
    pub reverb_room_size: AtomicU32,
    pub reverb_damping: AtomicU32,
    pub reverb_mix: AtomicU32,
    pub voice_muted: AtomicBool,
    pub output_gain_db: AtomicU32,
    pub monitor_gain_db: AtomicU32,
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
            agc_enabled: AtomicBool::new(false),
            agc_target_db: AtomicU32::new(0),
            pitch_semitones: AtomicU32::new(0),
            pitch_mix: AtomicU32::new(0),
            saturation_drive: AtomicU32::new(0),
            saturation_mix: AtomicU32::new(0),
            radio_drive: AtomicU32::new(0),
            radio_mix: AtomicU32::new(0),
            reverb_room_size: AtomicU32::new(0),
            reverb_damping: AtomicU32::new(0),
            reverb_mix: AtomicU32::new(0),
            voice_muted: AtomicBool::new(false),
            output_gain_db: AtomicU32::new(0),
            monitor_gain_db: AtomicU32::new(0),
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
        self.agc_enabled.store(c.agc_enabled, Ordering::Relaxed);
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
        store_f32(&self.agc_target_db, c.agc_target_db);
        store_f32(&self.pitch_semitones, c.pitch_semitones);
        store_f32(&self.pitch_mix, c.pitch_mix);
        store_f32(&self.saturation_drive, c.saturation_drive);
        store_f32(&self.saturation_mix, c.saturation_mix);
        store_f32(&self.radio_drive, c.radio_drive);
        store_f32(&self.radio_mix, c.radio_mix);
        store_f32(&self.reverb_room_size, c.reverb_room_size);
        store_f32(&self.reverb_damping, c.reverb_damping);
        store_f32(&self.reverb_mix, c.reverb_mix);
        self.voice_muted.store(c.voice_muted, Ordering::Relaxed);
        store_f32(&self.output_gain_db, c.output_gain_db);
        store_f32(&self.monitor_gain_db, c.monitor_gain_db);
    }

    pub fn voice_muted(&self) -> bool {
        self.voice_muted.load(Ordering::Relaxed)
    }

    pub fn output_gain_db(&self) -> f32 {
        load_f32(&self.output_gain_db)
    }

    pub fn monitor_gain_db(&self) -> f32 {
        load_f32(&self.monitor_gain_db)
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
            agc_enabled: self.agc_enabled.load(Ordering::Relaxed),
            agc_target_db: load_f32(&self.agc_target_db),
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
    pub agc_gain_db: AtomicU32,
    pub noise_vad: AtomicU32,
    pub gate_open: AtomicBool,
    pub dropped_main_blocks: AtomicU32,
    pub dropped_monitor_blocks: AtomicU32,
    pub voice_zero_samples: AtomicU32,
    pub dsp_load_permille: AtomicU32,
    pub in_fill_samples: AtomicU32,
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

    pub fn agc_gain_db(&self) -> f32 {
        load_f32(&self.agc_gain_db)
    }

    pub fn noise_vad(&self) -> f32 {
        load_f32(&self.noise_vad)
    }

    pub fn dropped_main_blocks(&self) -> u32 {
        self.dropped_main_blocks.load(Ordering::Relaxed)
    }

    pub fn dropped_monitor_blocks(&self) -> u32 {
        self.dropped_monitor_blocks.load(Ordering::Relaxed)
    }

    pub fn dsp_load_percent(&self) -> f32 {
        self.dsp_load_permille.load(Ordering::Relaxed) as f32 / 10.0
    }

    pub fn in_fill_samples(&self) -> u32 {
        self.in_fill_samples.load(Ordering::Relaxed)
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
    let mut far_mic = Config::default();
    far_mic.noise_mix = 0.9;
    far_mic.hp_freq = 85.0;
    far_mic.agc_enabled = true;
    far_mic.agc_target_db = -14.0;
    far_mic.mid_freq = 4500.0;
    far_mic.mid_gain_db = 2.5;
    far_mic.comp_threshold_db = -18.0;
    far_mic.comp_ratio = 3.0;
    far_mic.comp_attack_ms = 10.0;
    far_mic.comp_release_ms = 150.0;
    far_mic.comp_makeup_db = 0.0;
    let mut discord = Config::default();
    discord.noise_mix = 0.85;
    discord.hp_freq = 80.0;
    discord.agc_enabled = false;
    discord.mid_freq = 1000.0;
    discord.mid_gain_db = 0.0;
    discord.comp_ratio = 2.5;
    let mut announcer = Config::default();
    announcer.noise_mix = 0.8;
    announcer.hp_freq = 75.0;
    announcer.agc_enabled = false;
    announcer.low_shelf_gain_db = 3.5;
    announcer.mid_freq = 3200.0;
    announcer.mid_gain_db = 3.0;
    announcer.high_shelf_gain_db = 2.0;
    announcer.saturation_enabled = true;
    announcer.saturation_drive = 0.2;
    announcer.saturation_mix = 0.25;
    announcer.comp_threshold_db = -18.0;
    announcer.comp_ratio = 4.0;
    announcer.comp_attack_ms = 8.0;
    announcer.comp_release_ms = 180.0;
    announcer.comp_makeup_db = 3.0;
    let mut whisper = Config::default();
    whisper.input_gain_db = 12.0;
    whisper.noise_mix = 0.95;
    whisper.hp_freq = 80.0;
    whisper.agc_enabled = true;
    whisper.agc_target_db = -12.0;
    whisper.mid_freq = 1000.0;
    whisper.mid_gain_db = 0.0;
    whisper.gate_threshold_db = -55.0;
    whisper.comp_threshold_db = -22.0;
    whisper.comp_ratio = 5.0;
    whisper.comp_attack_ms = 10.0;
    whisper.comp_release_ms = 200.0;
    whisper.comp_makeup_db = 0.0;
    let mut gaming = Config::default();
    gaming.noise_mix = 0.85;
    gaming.hp_freq = 80.0;
    gaming.agc_enabled = true;
    gaming.agc_target_db = -15.0;
    gaming.mid_freq = 1000.0;
    gaming.mid_gain_db = 0.0;
    gaming.comp_threshold_db = -16.0;
    gaming.comp_ratio = 8.0;
    gaming.comp_attack_ms = 2.0;
    gaming.comp_release_ms = 120.0;
    gaming.comp_makeup_db = 2.0;
    let mut baritone = Config::default();
    baritone.noise_mix = 0.85;
    baritone.hp_freq = 70.0;
    baritone.agc_enabled = false;
    baritone.pitch_enabled = true;
    baritone.pitch_semitones = -1.8;
    baritone.pitch_mix = 0.45;
    baritone.low_shelf_gain_db = 4.5;
    baritone.mid_freq = 1000.0;
    baritone.mid_gain_db = 0.0;
    baritone.saturation_enabled = true;
    baritone.saturation_drive = 0.3;
    baritone.saturation_mix = 0.5;
    baritone.comp_threshold_db = -18.0;
    baritone.comp_ratio = 4.0;
    baritone.comp_attack_ms = 8.0;
    baritone.comp_release_ms = 180.0;
    baritone.comp_makeup_db = 2.0;
    let mut radio_tac = Config::default();
    radio_tac.noise_mix = 0.85;
    radio_tac.hp_freq = 100.0;
    radio_tac.agc_enabled = false;
    radio_tac.mid_freq = 1000.0;
    radio_tac.mid_gain_db = 0.0;
    radio_tac.gate_threshold_db = -42.0;
    radio_tac.gate_attack_ms = 5.0;
    radio_tac.gate_release_ms = 200.0;
    radio_tac.radio_enabled = true;
    radio_tac.radio_drive = 0.65;
    radio_tac.radio_mix = 0.9;
    radio_tac.radio_noise = true;
    radio_tac.radio_roger = true;
    radio_tac.comp_threshold_db = -14.0;
    radio_tac.comp_ratio = 6.0;
    radio_tac.comp_attack_ms = 3.0;
    radio_tac.comp_release_ms = 120.0;
    radio_tac.comp_makeup_db = 6.0;
    let mut megaphone = Config::default();
    megaphone.noise_mix = 0.85;
    megaphone.hp_freq = 160.0;
    megaphone.agc_enabled = false;
    megaphone.mid_freq = 1000.0;
    megaphone.mid_gain_db = 0.0;
    megaphone.radio_enabled = true;
    megaphone.radio_drive = 0.4;
    megaphone.radio_mix = 1.0;
    megaphone.radio_noise = false;
    megaphone.radio_roger = false;
    megaphone.comp_threshold_db = -16.0;
    megaphone.comp_ratio = 5.0;
    megaphone.comp_attack_ms = 5.0;
    megaphone.comp_release_ms = 150.0;
    megaphone.comp_makeup_db = 3.0;
    let mut demon = Config::default();
    demon.noise_mix = 0.9;
    demon.hp_freq = 70.0;
    demon.agc_enabled = false;
    demon.pitch_enabled = true;
    demon.pitch_semitones = -5.0;
    demon.pitch_mix = 1.0;
    demon.low_shelf_gain_db = 3.0;
    demon.mid_freq = 1000.0;
    demon.mid_gain_db = 0.0;
    demon.high_shelf_gain_db = -4.0;
    demon.saturation_enabled = true;
    demon.saturation_drive = 0.45;
    demon.saturation_mix = 0.7;
    demon.reverb_enabled = true;
    demon.reverb_room_size = 0.55;
    demon.reverb_damping = 0.6;
    demon.reverb_mix = 0.25;
    demon.comp_threshold_db = -18.0;
    demon.comp_ratio = 4.0;
    demon.comp_attack_ms = 10.0;
    demon.comp_release_ms = 150.0;
    demon.comp_makeup_db = 2.0;
    let mut helium = Config::default();
    helium.noise_mix = 0.9;
    helium.hp_freq = 90.0;
    helium.agc_enabled = false;
    helium.pitch_enabled = true;
    helium.pitch_semitones = 5.5;
    helium.pitch_mix = 1.0;
    helium.low_shelf_gain_db = 0.0;
    helium.mid_freq = 1000.0;
    helium.mid_gain_db = 0.0;
    helium.high_shelf_gain_db = 4.0;
    helium.comp_threshold_db = -20.0;
    helium.comp_ratio = 2.5;
    helium.comp_attack_ms = 10.0;
    helium.comp_release_ms = 150.0;
    helium.comp_makeup_db = 2.0;
    let mut presets = vec![
        ("Дальний микрофон (Auto)", far_mic),
        ("Чистый Discord", discord),
        ("Студийный диктор", announcer),
        ("Ночной шёпот", whisper),
        ("Без перегрузов (Гейминг)", gaming),
        ("Радиоведущий / Баритон", baritone),
        ("Тактическая рация", radio_tac),
        ("Мегафон / Телефон", megaphone),
        ("Демон / Босс", demon),
        ("Гелий / Высокий голос", helium),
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
