use super::{presets_path, Config};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PresetCategory {
    #[default]
    Voice,
    Fun,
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
    let mut studiya = Config::default();
    studiya.hp_freq = 80.0;
    studiya.lowmid_enabled = false;
    studiya.mid_gain_db = 0.5;
    studiya.presence_enabled = true;
    studiya.presence_freq = 3500.0;
    studiya.presence_gain_db = 3.5;
    studiya.presence_q = 1.0;
    studiya.high_shelf_gain_db = 0.0;
    studiya.comp_threshold_db = -20.0;
    studiya.comp_ratio = 2.5;
    studiya.comp_attack_ms = 10.0;
    studiya.comp_release_ms = 160.0;
    studiya.comp_makeup_db = 1.0;
    let mut podcast = Config::default();
    podcast.hp_freq = 70.0;
    podcast.low_shelf_enabled = true;
    podcast.low_shelf_freq = 110.0;
    podcast.low_shelf_gain_db = 4.0;
    podcast.low_shelf_s = 1.0;
    podcast.lowmid_enabled = true;
    podcast.lowmid_freq = 380.0;
    podcast.lowmid_gain_db = -3.5;
    podcast.lowmid_q = 1.0;
    podcast.mid_gain_db = 1.0;
    podcast.presence_enabled = true;
    podcast.presence_freq = 3500.0;
    podcast.presence_gain_db = 1.0;
    podcast.high_shelf_gain_db = 0.5;
    podcast.agc_target_db = -13.0;
    podcast.comp_threshold_db = -16.0;
    podcast.comp_ratio = 4.0;
    podcast.comp_attack_ms = 8.0;
    podcast.comp_release_ms = 180.0;
    podcast.comp_makeup_db = 2.0;
    let mut streamer = Config::default();
    streamer.hp_freq = 80.0;
    streamer.low_shelf_gain_db = -0.5;
    streamer.mid_gain_db = 1.5;
    streamer.presence_enabled = true;
    streamer.presence_freq = 3500.0;
    streamer.presence_gain_db = 2.0;
    streamer.high_shelf_enabled = true;
    streamer.high_shelf_freq = 8000.0;
    streamer.high_shelf_gain_db = 4.5;
    streamer.high_shelf_s = 1.0;
    streamer.gate_threshold_db = -48.0;
    streamer.gate_attack_ms = 2.0;
    streamer.gate_release_ms = 120.0;
    streamer.comp_threshold_db = -19.0;
    streamer.comp_ratio = 3.0;
    streamer.comp_attack_ms = 6.0;
    streamer.comp_release_ms = 140.0;
    streamer.comp_makeup_db = 1.5;
    let mut myagkiy = Config::default();
    myagkiy.hp_freq = 75.0;
    myagkiy.low_shelf_freq = 90.0;
    myagkiy.low_shelf_gain_db = 1.5;
    myagkiy.mid_gain_db = 0.5;
    myagkiy.presence_enabled = true;
    myagkiy.presence_freq = 6500.0;
    myagkiy.presence_gain_db = -3.5;
    myagkiy.presence_q = 1.2;
    myagkiy.high_shelf_gain_db = -1.5;
    myagkiy.agc_target_db = -15.0;
    myagkiy.comp_threshold_db = -22.0;
    myagkiy.comp_ratio = 2.0;
    myagkiy.comp_attack_ms = 15.0;
    myagkiy.comp_release_ms = 200.0;
    myagkiy.comp_makeup_db = 0.5;
    let mut geliy = Config::default();
    geliy.pitch_enabled = true;
    geliy.pitch_semitones = 5.5;
    geliy.pitch_mix = 1.0;
    geliy.hp_freq = 180.0;
    geliy.low_shelf_enabled = true;
    geliy.low_shelf_freq = 160.0;
    geliy.low_shelf_gain_db = -2.0;
    geliy.lowmid_enabled = false;
    geliy.mid_gain_db = 0.0;
    geliy.presence_enabled = false;
    geliy.high_shelf_gain_db = -2.0;
    geliy.comp_threshold_db = -20.0;
    geliy.comp_ratio = 2.5;
    geliy.comp_makeup_db = 1.0;
    let mut demon = Config::default();
    demon.pitch_enabled = true;
    demon.pitch_semitones = -5.0;
    demon.pitch_mix = 1.0;
    demon.hp_freq = 90.0;
    demon.low_shelf_freq = 90.0;
    demon.low_shelf_gain_db = 2.0;
    demon.lowmid_enabled = false;
    demon.mid_gain_db = 0.0;
    demon.presence_enabled = false;
    demon.distortion_enabled = true;
    demon.distortion_mode = 1.0;
    demon.distortion_drive = 0.30;
    demon.distortion_mix = 0.55;
    demon.reverb_enabled = true;
    demon.reverb_room_size = 0.45;
    demon.reverb_damping = 0.75;
    demon.reverb_mix = 0.25;
    demon.comp_ratio = 3.0;
    demon.comp_makeup_db = 1.0;
    demon.output_gain_db = -1.0;
    let mut radiya = Config::default();
    radiya.agc_enabled = false;
    radiya.hp_freq = 160.0;
    radiya.low_shelf_enabled = true;
    radiya.low_shelf_freq = 450.0;
    radiya.low_shelf_gain_db = -14.0;
    radiya.low_shelf_s = 1.0;
    radiya.lowmid_enabled = false;
    radiya.mid_enabled = true;
    radiya.mid_freq = 1500.0;
    radiya.mid_gain_db = 5.0;
    radiya.mid_q = 1.1;
    radiya.presence_enabled = true;
    radiya.presence_freq = 3500.0;
    radiya.presence_gain_db = -4.0;
    radiya.high_shelf_enabled = true;
    radiya.high_shelf_freq = 2700.0;
    radiya.high_shelf_gain_db = -14.0;
    radiya.high_shelf_s = 1.0;
    radiya.distortion_enabled = true;
    radiya.distortion_mode = 2.0;
    radiya.distortion_drive = 0.25;
    radiya.distortion_mix = 0.70;
    radiya.bitcrush_enabled = true;
    radiya.bitcrush_bits = 10.0;
    radiya.bitcrush_downsample = 2.0;
    radiya.comp_threshold_db = -16.0;
    radiya.comp_ratio = 4.0;
    radiya.comp_attack_ms = 5.0;
    radiya.comp_release_ms = 140.0;
    radiya.comp_makeup_db = 1.0;
    radiya.output_gain_db = -2.0;
    let mut kiborg = Config::default();
    kiborg.agc_enabled = false;
    kiborg.pitch_enabled = true;
    kiborg.pitch_semitones = -1.0;
    kiborg.pitch_mix = 0.9;
    kiborg.hp_freq = 100.0;
    kiborg.low_shelf_gain_db = -2.0;
    kiborg.ringmod_enabled = true;
    kiborg.ringmod_freq = 55.0;
    kiborg.ringmod_mix = 0.40;
    kiborg.reverb_enabled = true;
    kiborg.reverb_room_size = 0.15;
    kiborg.reverb_damping = 0.15;
    kiborg.reverb_mix = 0.30;
    kiborg.comp_ratio = 3.0;
    kiborg.comp_makeup_db = 1.0;
    kiborg.output_gain_db = -1.0;
    let mut stadion = Config::default();
    stadion.hp_freq = 240.0;
    stadion.low_shelf_enabled = true;
    stadion.low_shelf_freq = 200.0;
    stadion.low_shelf_gain_db = -4.0;
    stadion.lowmid_enabled = false;
    stadion.presence_enabled = false;
    stadion.reverb_enabled = true;
    stadion.reverb_room_size = 0.85;
    stadion.reverb_damping = 0.45;
    stadion.reverb_mix = 0.42;
    stadion.comp_ratio = 2.5;
    stadion.comp_makeup_db = 1.0;
    let mut eightbit = Config::default();
    eightbit.synth_enabled = true;
    eightbit.synth_mode = 2.0;
    eightbit.synth_timbre = 3.0;
    eightbit.synth_mix = 1.0;
    eightbit.bitcrush_enabled = true;
    eightbit.bitcrush_bits = 5.0;
    eightbit.bitcrush_downsample = 4.0;
    eightbit.comp_threshold_db = -20.0;
    eightbit.comp_ratio = 2.0;
    eightbit.comp_makeup_db = 0.0;
    eightbit.output_gain_db = -1.0;
    let mut autotune_lead = Config::default();
    autotune_lead.synth_enabled = true;
    autotune_lead.synth_mode = 2.0;
    autotune_lead.synth_timbre = 0.0;
    autotune_lead.synth_mix = 0.45;
    autotune_lead.comp_threshold_db = -19.0;
    autotune_lead.comp_ratio = 3.0;
    autotune_lead.comp_makeup_db = 1.0;
    autotune_lead.output_gain_db = -1.0;
    let mut hell_synth = Config::default();
    hell_synth.agc_enabled = false;
    hell_synth.hp_freq = 90.0;
    hell_synth.pitch_enabled = true;
    hell_synth.pitch_semitones = -4.0;
    hell_synth.pitch_mix = 0.9;
    hell_synth.synth_enabled = true;
    hell_synth.synth_mode = 2.0;
    hell_synth.synth_timbre = 2.0;
    hell_synth.synth_mix = 0.50;
    hell_synth.distortion_enabled = true;
    hell_synth.distortion_mode = 3.0;
    hell_synth.distortion_drive = 0.25;
    hell_synth.distortion_mix = 0.65;
    hell_synth.comp_threshold_db = -18.0;
    hell_synth.comp_ratio = 4.0;
    hell_synth.comp_attack_ms = 8.0;
    hell_synth.comp_release_ms = 160.0;
    hell_synth.comp_makeup_db = 0.0;
    hell_synth.output_gain_db = -3.0;
    let mut presets = vec![
        ("Студия", studiya, PresetCategory::Voice),
        ("Подкаст", podcast, PresetCategory::Voice),
        ("Стример", streamer, PresetCategory::Voice),
        ("Мягкий", myagkiy, PresetCategory::Voice),
        ("Гелий", geliy, PresetCategory::Fun),
        ("Демон", demon, PresetCategory::Fun),
        ("Рация", radiya, PresetCategory::Fun),
        ("Киборг", kiborg, PresetCategory::Fun),
        ("Стадион", stadion, PresetCategory::Fun),
        ("8-Bit", eightbit, PresetCategory::Fun),
        ("Auto-Tune Lead", autotune_lead, PresetCategory::Fun),
        ("Hell Synth", hell_synth, PresetCategory::Fun),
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
        if !cfg.distortion_enabled {
            cfg.distortion_mode = 0.0; cfg.distortion_drive = 0.0; cfg.distortion_mix = 0.0;
        }
        if !cfg.bitcrush_enabled {
            cfg.bitcrush_bits = 16.0; cfg.bitcrush_downsample = 1.0;
        }
        if !cfg.ringmod_enabled {
            cfg.ringmod_mix = 0.0;
        }
        if !cfg.synth_enabled {
            cfg.synth_mode = 0.0;
            cfg.synth_mix = 1.0;
        }
    }
    presets
}
