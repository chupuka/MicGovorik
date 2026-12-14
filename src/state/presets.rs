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
    let mut autotune_lead = Config::default();
    autotune_lead.synth_enabled = true;
    autotune_lead.synth_mode = 1.0;
    autotune_lead.distortion_enabled = true;
    autotune_lead.distortion_mode = 1.0;
    autotune_lead.distortion_drive = 0.3;
    autotune_lead.distortion_mix = 0.25;
    autotune_lead.comp_ratio = 3.0;
    autotune_lead.comp_makeup_db = 2.0;
    let mut eightbit_synth = Config::default();
    eightbit_synth.synth_enabled = true;
    eightbit_synth.synth_mode = 3.0;
    eightbit_synth.bitcrush_enabled = true;
    eightbit_synth.bitcrush_bits = 8.0;
    eightbit_synth.bitcrush_downsample = 4.0;
    eightbit_synth.distortion_enabled = true;
    eightbit_synth.distortion_mode = 2.0;
    eightbit_synth.distortion_drive = 0.5;
    eightbit_synth.distortion_mix = 0.3;
    eightbit_synth.reverb_enabled = true;
    eightbit_synth.reverb_room_size = 0.3;
    eightbit_synth.reverb_damping = 0.5;
    eightbit_synth.reverb_mix = 0.15;
    let mut hell_foldback = Config::default();
    hell_foldback.distortion_enabled = true;
    hell_foldback.distortion_mode = 3.0;
    hell_foldback.distortion_drive = 0.9;
    hell_foldback.distortion_mix = 1.0;
    hell_foldback.bitcrush_enabled = true;
    hell_foldback.bitcrush_bits = 6.0;
    hell_foldback.bitcrush_downsample = 2.0;
    hell_foldback.saturation_enabled = true;
    hell_foldback.saturation_drive = 0.7;
    hell_foldback.saturation_mix = 0.7;
    hell_foldback.ringmod_enabled = true;
    hell_foldback.ringmod_freq = 110.0;
    hell_foldback.ringmod_mix = 0.35;
    hell_foldback.comp_ratio = 6.0;
    hell_foldback.comp_makeup_db = 4.0;
    hell_foldback.agc_enabled = false;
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
        ("Auto-Tune Lead", autotune_lead, PresetCategory::Fun),
        ("8-Bit Synth", eightbit_synth, PresetCategory::Fun),
        ("Hell Foldback", hell_foldback, PresetCategory::Fun),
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
        }
    }
    presets
}
