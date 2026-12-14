use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

mod config;
mod eq;
mod presets;

pub use config::Config;
pub use eq::{eq_coefficients, cascade_db, Biquad, EqBand, EqKind, DEFAULT_BANDS};
pub use presets::{factory_presets, load_user_presets, save_user_presets, PresetCategory, UserPreset};

pub const SAMPLE_RATE: u32 = 48000;

pub fn db_to_linear(db: f32) -> f32 { 10.0f32.powf(db / 20.0) }

pub fn linear_to_db(lin: f32) -> f32 { 20.0 * lin.max(1.0e-6).log10() }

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
    bools: [bypass, noise_enabled, hp_enabled, low_shelf_enabled, mid_enabled, high_shelf_enabled, gate_enabled, comp_enabled, agc_enabled, pitch_enabled, saturation_enabled, radio_enabled, radio_noise, radio_roger, reverb_enabled, lowmid_enabled, presence_enabled, distortion_enabled, bitcrush_enabled, ringmod_enabled, synth_enabled],
    floats: [input_gain_db, noise_mix, hp_freq, low_shelf_gain_db, low_shelf_freq, low_shelf_s, mid_freq, mid_gain_db, mid_q, high_shelf_gain_db, high_shelf_freq, high_shelf_s, gate_threshold_db, gate_attack_ms, gate_release_ms, comp_threshold_db, comp_ratio, comp_attack_ms, comp_release_ms, comp_makeup_db, agc_target_db, pitch_semitones, pitch_mix, saturation_drive, saturation_mix, radio_drive, radio_mix, reverb_room_size, reverb_damping, reverb_mix, lowmid_freq, lowmid_gain_db, lowmid_q, presence_freq, presence_gain_db, presence_q, distortion_mode, distortion_drive, distortion_mix, bitcrush_bits, bitcrush_downsample, ringmod_freq, ringmod_mix, synth_mode, synth_root, synth_timbre, synth_mix],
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
    pub synth_freq: AtomicU32,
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
            synth_freq: AtomicU32::new(0),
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
    pub fn synth_freq(&self) -> f32 { load_f32(&self.synth_freq) }

}


#[cfg(test)]
mod tests {
    use super::*;
    use super::eq::FS;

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
