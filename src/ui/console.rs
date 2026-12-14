use super::theme::*;
use super::*;

use super::viz::{draw_studio_spectrum, mixer_strip};

impl VoiceApp {
    pub(super) fn preset_match(&self, cfg: &Config) -> bool {
        let mut exp = cfg.clone();
        if self.config.mic_profile.calibrated && self.config.mic_profile.lock_to_presets {
            let p = &self.config.mic_profile;
            exp.input_gain_db = p.input_gain_db;
            exp.gate_threshold_db = p.gate_open_db;
            exp.noise_mix = p.rnnoise_mix;
            exp.hp_freq = exp.hp_freq.clamp(20.0, 500.0).max(p.high_pass_hz);
        }
        let cfg = &exp;
        let c = &self.config;
        !cfg.monitor_enabled && c.bypass == cfg.bypass && (c.input_gain_db - cfg.input_gain_db.clamp(-24.0, 36.0)).abs() <= 0.05 && c.noise_enabled == cfg.noise_enabled &&
            (c.noise_mix - cfg.noise_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.hp_enabled == cfg.hp_enabled && (c.hp_freq - cfg.hp_freq.clamp(20.0, 500.0)).abs() <= 0.05 &&
            c.agc_enabled == cfg.agc_enabled && (c.agc_target_db - cfg.agc_target_db.clamp(-24.0, -6.0)).abs() <= 0.05 && c.low_shelf_enabled == cfg.low_shelf_enabled &&
            (c.low_shelf_gain_db - cfg.low_shelf_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && c.mid_enabled == cfg.mid_enabled &&
            (c.mid_freq - cfg.mid_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.mid_gain_db - cfg.mid_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 &&
            (c.mid_q - cfg.mid_q.clamp(0.15, 12.0)).abs() <= 0.05 && c.high_shelf_enabled == cfg.high_shelf_enabled &&
            (c.high_shelf_gain_db - cfg.high_shelf_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && c.gate_enabled == cfg.gate_enabled &&
            (c.gate_threshold_db - cfg.gate_threshold_db.clamp(-70.0, -10.0)).abs() <= 0.05 && (c.gate_attack_ms - cfg.gate_attack_ms.clamp(0.1, 100.0)).abs() <= 0.05 &&
            (c.gate_release_ms - cfg.gate_release_ms.clamp(10.0, 1000.0)).abs() <= 0.05 && c.comp_enabled == cfg.comp_enabled &&
            (c.comp_threshold_db - cfg.comp_threshold_db.clamp(-36.0, 0.0)).abs() <= 0.05 && (c.comp_ratio - cfg.comp_ratio.clamp(1.0, 20.0)).abs() <= 0.05 &&
            (c.comp_attack_ms - cfg.comp_attack_ms.clamp(0.1, 100.0)).abs() <= 0.05 && (c.comp_release_ms - cfg.comp_release_ms.clamp(10.0, 1000.0)).abs() <= 0.05 &&
            (c.comp_makeup_db - cfg.comp_makeup_db.clamp(0.0, 24.0)).abs() <= 0.05 && c.pitch_enabled == cfg.pitch_enabled &&
            (c.pitch_semitones - cfg.pitch_semitones.clamp(-12.0, 12.0)).abs() <= 0.05 && (c.pitch_mix - cfg.pitch_mix.clamp(0.0, 1.0)).abs() <= 0.01 &&
            c.saturation_enabled == cfg.saturation_enabled && (c.saturation_drive - cfg.saturation_drive.clamp(0.0, 1.0)).abs() <= 0.01 &&
            (c.saturation_mix - cfg.saturation_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.radio_enabled == cfg.radio_enabled && (c.radio_drive - cfg.radio_drive.clamp(0.0, 1.0)).abs() <= 0.01 &&
            (c.radio_mix - cfg.radio_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.radio_noise == cfg.radio_noise && c.radio_roger == cfg.radio_roger && c.reverb_enabled == cfg.reverb_enabled &&
            (c.reverb_room_size - cfg.reverb_room_size.clamp(0.0, 1.0)).abs() <= 0.01 && (c.reverb_damping - cfg.reverb_damping.clamp(0.0, 1.0)).abs() <= 0.01 &&
            (c.reverb_mix - cfg.reverb_mix.clamp(0.0, 1.0)).abs() <= 0.01 && (c.output_gain_db - cfg.output_gain_db.clamp(-30.0, 12.0)).abs() <= 0.05 &&
            (c.monitor_gain_db - cfg.monitor_gain_db.clamp(-30.0, 12.0)).abs() <= 0.05 && c.voice_muted == cfg.voice_muted && c.pad_muted == cfg.pad_muted && c.lowmid_enabled == cfg.lowmid_enabled && c.presence_enabled == cfg.presence_enabled && (c.lowmid_freq - cfg.lowmid_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.lowmid_gain_db - cfg.lowmid_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && (c.lowmid_q - cfg.lowmid_q.clamp(0.15, 12.0)).abs() <= 0.05 && (c.presence_freq - cfg.presence_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.presence_gain_db - cfg.presence_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && (c.presence_q - cfg.presence_q.clamp(0.15, 12.0)).abs() <= 0.05 && (c.low_shelf_freq - cfg.low_shelf_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.low_shelf_s - cfg.low_shelf_s.clamp(0.1, 1.0)).abs() <= 0.05 && (c.high_shelf_freq - cfg.high_shelf_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.high_shelf_s - cfg.high_shelf_s.clamp(0.1, 1.0)).abs() <= 0.05 && c.distortion_enabled == cfg.distortion_enabled && (c.distortion_mode - cfg.distortion_mode.clamp(0.0, 4.0)).abs() <= 0.01 && (c.distortion_drive - cfg.distortion_drive.clamp(0.0, 1.0)).abs() <= 0.01 && (c.distortion_mix - cfg.distortion_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.bitcrush_enabled == cfg.bitcrush_enabled && (c.bitcrush_bits - cfg.bitcrush_bits.clamp(2.0, 16.0)).abs() <= 0.01 && (c.bitcrush_downsample - cfg.bitcrush_downsample.clamp(1.0, 24.0)).abs() <= 0.01 && c.ringmod_enabled == cfg.ringmod_enabled && (c.ringmod_freq - cfg.ringmod_freq.clamp(20.0, 1200.0)).abs() <= 0.01 && (c.ringmod_mix - cfg.ringmod_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.synth_enabled == cfg.synth_enabled && (c.synth_mode - cfg.synth_mode.clamp(0.0, 4.0)).abs() <= 0.01 && (c.synth_root - cfg.synth_root.clamp(0.0, 11.0)).abs() <= 0.01 && (c.synth_timbre - cfg.synth_timbre.clamp(0.0, 3.0)).abs() <= 0.01 && (c.synth_mix - cfg.synth_mix.clamp(0.0, 1.0)).abs() <= 0.01
    }

    pub(super) fn active_preset_name(&self) -> Option<String> {
        if let Some((is_factory, idx)) = self.preset_sel {
            let found = if is_factory {
                self.factory.get(idx).map(|(n, c, _)| (*n, c))
            } else {
                self.user_presets.get(idx).map(|p| (p.name.as_str(), &p.config))
            };
            if let Some((name, cfg)) = found {
                if self.preset_match(cfg) {
                    return Some(name.to_string());
                }
            }
        }
        for (name, cfg, _) in &self.factory {
            if self.preset_match(cfg) {
                return Some((*name).to_string());
            }
        }
        for p in &self.user_presets {
            if self.preset_match(&p.config) {
                return Some(p.name.clone());
            }
        }
        None
    }


    pub(super) fn find_preset_by_name(&self, name: &str) -> Option<(String, bool, usize, Config, PresetCategory)> {
        for (i, (n, cfg, cat)) in self.factory.iter().enumerate() {
            if *n == name {
                return Some((String::from(*n), true, i, cfg.clone(), *cat));
            }
        }
        for (i, p) in self.user_presets.iter().enumerate() {
            if p.name == name {
                return Some((p.name.clone(), false, i, p.config.clone(), p.category));
            }
        }
        None
    }

    pub(super) fn preset_category_of(&self, is_factory: bool, idx: usize) -> Option<PresetCategory> {
        if is_factory {
            self.factory.get(idx).map(|(_, _, cat)| *cat)
        } else {
            self.user_presets.get(idx).map(|p| p.category)
        }
    }

    pub(super) fn sync_preset_hotkeys(&mut self) {
        if let Err(e) = self.soundpad.register_preset_hotkeys(&self.config.preset_hotkeys) {
            self.preset_message = e;
            self.preset_msg_at = Instant::now();
        }
    }

    pub(super) fn apply_default_voice_preset(&mut self) {
        let base_name = self.config.default_voice_preset.clone().unwrap_or_else(|| String::from("Студия"));
        let found = self.find_preset_by_name(&base_name).or_else(|| self.find_preset_by_name("Студия"));
        if let Some((name, is_factory, idx, cfg, _category)) = found {
            self.apply_preset(&cfg, &name);
            self.preset_sel = Some((is_factory, idx));
        }
    }

    pub(super) fn activate_preset(&mut self, is_factory: bool, idx: usize, cfg: &Config, name: &str, category: PresetCategory) {
        let is_active = self.preset_sel == Some((is_factory, idx)) || self.preset_match(cfg);
        if category == PresetCategory::Fun && is_active {
            self.apply_default_voice_preset();
            return;
        }
        self.apply_preset(cfg, name);
        self.preset_sel = Some((is_factory, idx));
        if category == PresetCategory::Voice {
            self.config.default_voice_preset = Some(name.to_string());
            self.touch();
        }
    }

    pub(super) fn activate_preset_by_name(&mut self, name: &str) {
        if let Some((preset_name, is_factory, idx, cfg, category)) = self.find_preset_by_name(name) {
            self.activate_preset(is_factory, idx, &cfg, &preset_name, category);
        }
    }

    pub(super) fn apply_preset(&mut self, cfg: &Config, name: &str) {
        let input_device = self.config.input_device.take();
        let output_device = self.config.output_device.take();
        let monitor_device = self.config.monitor_device.take();
        let monitor_enabled = self.config.monitor_enabled;
        let mic_profile = self.config.mic_profile.clone();
        let saved_window_pos = self.config.window_pos;
        let saved_rack_open = self.config.rack_open;
        let saved_start_in_tray = self.config.start_in_tray;
        let saved_default_voice = self.config.default_voice_preset.clone();
        let saved_preset_hotkeys = self.config.preset_hotkeys.clone();
        self.config = cfg.clone().sanitized();
        self.config.input_device = input_device;
        self.config.output_device = output_device;
        self.config.monitor_device = monitor_device;
        self.config.monitor_enabled = monitor_enabled;
        self.config.mic_profile = mic_profile.clone();
        self.config.window_pos = saved_window_pos;
        self.config.rack_open = saved_rack_open;
        self.config.start_in_tray = saved_start_in_tray;
        self.config.default_voice_preset = saved_default_voice;
        self.config.preset_hotkeys = saved_preset_hotkeys;
        self.sync_soundpad_to_config();
        if mic_profile.calibrated && mic_profile.lock_to_presets {
            self.config.input_gain_db = mic_profile.input_gain_db.clamp(-24.0, 36.0);
            self.config.gate_threshold_db = mic_profile.gate_open_db.clamp(-70.0, -10.0);
            self.config.noise_mix = mic_profile.rnnoise_mix.clamp(0.0, 1.0);
            self.config.hp_freq = self.config.hp_freq.max(mic_profile.high_pass_hz.clamp(20.0, 500.0));
            self.config.denoiser = mic_profile.denoiser;
        }
        self.shared.apply(&self.config);
        self.dirty = true;
        self.preset_message = format!("\u{0417}\u{0430}\u{0433}\u{0440}\u{0443}\u{0436}\u{0435}\u{043D} \u{043F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442}: {name}");
        self.preset_msg_at = Instant::now();
        self.instant_save = true;
    }

    pub(super) fn stripped_preset_config(&self) -> Config {
        let mut cfg = self.config.clone();
        cfg.input_device = None;
        cfg.output_device = None;
        cfg.monitor_device = None;
        cfg.monitor_enabled = false;
        cfg.mic_profile = MicProfile::default();
        cfg.window_pos = None;
        cfg.rack_open = false;
        cfg.start_in_tray = false;
        cfg.preset_hotkeys.clear();
        cfg.soundpad_pads = (0..PAD_COUNT).map(crate::soundpad::default_pad).collect();
        cfg.soundpad_master_gain_db = 0.0;
        cfg.soundpad_pad_monitor = false;
        cfg.soundpad_stop_hotkey = None;
        cfg.default_voice_preset = None;
        cfg
    }

    pub(super) fn overwrite_preset(&mut self, is_factory: bool, idx: usize, name: &str) {
        let cfg = self.stripped_preset_config();
        if is_factory {
            if let Some(slot) = self.factory.get_mut(idx) {
                slot.1 = cfg;
            }
        } else if let Some(p) = self.user_presets.get_mut(idx) {
            p.config = cfg;
        }
        let _ = save_user_presets(&self.user_presets);
        self.preset_message = format!("Пресет перезаписан: {name}");
        self.preset_msg_at = Instant::now();
        self.dirty = true;
    }

    pub(super) fn rename_preset(&mut self, is_factory: bool, idx: usize, old_name: &str, new_name: &str) {
        if is_factory {
            let leaked: &'static str = Box::leak(new_name.to_string().into_boxed_str());
            if let Some(slot) = self.factory.get_mut(idx) {
                slot.0 = leaked;
            }
        } else {
            if let Some(p) = self.user_presets.get_mut(idx) {
                p.name = new_name.to_string();
            }
            let _ = save_user_presets(&self.user_presets);
        }
        if let Some(hk) = self.config.preset_hotkeys.remove(old_name) {
            self.config.preset_hotkeys.insert(new_name.to_string(), hk);
            self.sync_preset_hotkeys();
        }
        if self.config.default_voice_preset.as_deref() == Some(old_name) {
            self.config.default_voice_preset = Some(new_name.to_string());
        }
        self.preset_message = format!("Пресет переименован: {new_name}");
        self.preset_msg_at = Instant::now();
        self.touch();
    }

    pub(super) fn delete_preset(&mut self, is_factory: bool, idx: usize, name: &str) {
        if is_factory {
            if idx < self.factory.len() {
                self.factory.remove(idx);
            }
        } else {
            if idx < self.user_presets.len() {
                self.user_presets.remove(idx);
            }
            let _ = save_user_presets(&self.user_presets);
        }
        self.config.preset_hotkeys.remove(name);
        self.sync_preset_hotkeys();
        if self.config.default_voice_preset.as_deref() == Some(name) {
            self.config.default_voice_preset = Some(String::from("Студия"));
        }
        match self.preset_sel {
            Some((f, i)) if f == is_factory && i == idx => {
                self.preset_sel = None;
            }
            Some((f, i)) if f == is_factory && i > idx => {
                self.preset_sel = Some((f, i - 1));
            }
            _ => {}
        }
        self.preset_message = format!("Пресет удалён: {name}");
        self.preset_msg_at = Instant::now();
        self.touch();
    }

    pub(super) fn save_current_preset(&mut self) {
        let name = self.preset_name.trim().to_string();
        if name.is_empty() {
            self.preset_message = String::from("\u{0412}\u{0432}\u{0435}\u{0434}\u{0438}\u{0442}\u{0435} \u{0438}\u{043C}\u{044F} \u{043F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442}\u{0430}");
            self.preset_msg_at = Instant::now();
            return;
        }
        let cfg = self.stripped_preset_config();
        let mut message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{0441}\u{043E}\u{0445}\u{0440}\u{0430}\u{043D}\u{0451}\u{043D}: {name}");
        if let Some(existing) = self.user_presets.iter_mut().find(|p| p.name == name) {
            existing.config = cfg;
            existing.category = self.preset_tab;
            message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{043E}\u{0431}\u{043D}\u{043E}\u{0432}\u{043B}\u{0451}\u{043D}: {name}");
        } else {
            self.user_presets.push(UserPreset { name: name.clone(), config: cfg, category: self.preset_tab });
        }
        let _ = save_user_presets(&self.user_presets);
        self.preset_message = message;
        self.preset_msg_at = Instant::now();
        self.preset_name.clear();
        self.dirty = true;
    }


    pub(super) fn desk_page(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        col.spacing_mut().item_spacing.y = 0.0;
        let ui = &mut col;
        let hero_h = (rect.height() * 0.15).clamp(72.0, 104.0);
        let (hero, _hero_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), hero_h), egui::Sense::hover());
        {
            let (_body, _ch) = begin_card(ui, hero, "Спектр", C_CYAN, true, None, None);
        }
        let hero_body = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(hero.left() + 12.0, hero.top() + 38.0), egui::pos2(hero.right() - 12.0, hero.bottom() - 12.0))).layout(egui::Layout::top_down(egui::Align::Min)));
        {
            let bp = ui.painter();
            let active_gr = self.gr_display_db < -0.4;
            let brect = egui::Rect::from_min_size(egui::pos2(hero.right() - 108.0, hero.top() + 12.0), egui::vec2(96.0, 20.0));
            let (bfill, bstroke, btext) = if active_gr {
                (rgba(255, 59, 48, 52), rgba(255, 59, 48, 120), egui::Color32::from_rgb(255, 176, 120))
            } else {
                (rgba(255, 255, 255, 10), rgba(255, 255, 255, 18), C_MUTED)
            };
            bp.rect_filled(brect, 8.0, bfill);
            bp.rect_stroke(brect, 8.0, egui::Stroke::new(1.0, bstroke), egui::StrokeKind::Inside);
            bp.text(brect.center(), egui::Align2::CENTER_CENTER, format!("GR {:.1} dB", self.gr_display_db), egui::FontId::monospace(10.5), btext);
        }
        let dim = if self.config.gate_enabled && !self.gate_lamp && self.vad_level < 0.3 { 0.45 } else { 1.0 };
        draw_studio_spectrum(hero_body.painter(), hero_body.max_rect(), &self.fft.levels, self.fft.peaks_levels(), dim);
        ui.add_space(12.0);
        {
            let (lrect, _lrect_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 24.0), egui::Sense::hover());
            ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "ПРЕСЕТЫ", egui::FontId::proportional(10.5), C_MUTED);
            let tab_w = 58.0;
            let tab_x = lrect.left() + 56.0;
            for (tab, tab_name) in [(PresetCategory::Voice, "Голос"), (PresetCategory::Fun, "Рофл")] {
                let tab_offset = if tab == PresetCategory::Voice { 0.0 } else { tab_w + 6.0 };
                let trect = egui::Rect::from_min_size(egui::pos2(tab_x + tab_offset, lrect.top() + 1.0), egui::vec2(tab_w, 22.0));
                let tresp = ui.interact(trect, ui.scope_id().with(("preset_tab", tab_name)), egui::Sense::click());
                let tp = ui.painter();
                let is_on = self.preset_tab == tab;
                let tab_fill = if is_on {
                    egui::Color32::from_rgb(58, 18, 22)
                } else if tresp.hovered() {
                    egui::Color32::from_rgb(34, 34, 42)
                } else {
                    egui::Color32::from_rgb(26, 26, 32)
                };
                if is_on {
                    tp.rect_filled(trect.expand(1.5), 8.0, rgba(255, 59, 48, 26));
                }
                tp.rect_filled(trect, 7.0, tab_fill);
                let tab_stroke = if is_on {
                    egui::Color32::from_rgb(229, 57, 53)
                } else if tresp.hovered() {
                    egui::Color32::from_rgb(69, 69, 82)
                } else {
                    egui::Color32::from_rgb(44, 44, 53)
                };
                tp.rect_stroke(trect, 7.0, egui::Stroke::new(1.0, tab_stroke), egui::StrokeKind::Inside);
                tp.text(trect.center(), egui::Align2::CENTER_CENTER, tab_name, egui::FontId::proportional(11.0), if is_on { C_WHITE } else { C_WHITE });
                if tresp.clicked() {
                    self.preset_tab = tab;
                }
            }
            let fresh = !self.preset_message.is_empty() && self.preset_msg_at.elapsed() < Duration::from_secs(6);
            if fresh {
                ui.painter().with_clip_rect(lrect).text(lrect.right_center(), egui::Align2::RIGHT_CENTER, truncate_chars(&self.preset_message, 34), egui::FontId::proportional(10.5), C_MUTED);
            } else {
                self.preset_message.clear();
                if let Some(active_name) = self.active_preset_name() {
                    ui.painter().with_clip_rect(lrect).text(lrect.right_center(), egui::Align2::RIGHT_CENTER, truncate_chars(&active_name, 30), egui::FontId::proportional(10.5), C_MUTED);
                }
            }
        }
        ui.add_space(6.0);
        let mut pending_f: Option<usize> = None;
        let mut pending_u: Option<usize> = None;
        let mut pending_ctx: Option<(bool, usize, egui::Pos2)> = None;
        let mut plus_clicked = false;
        let mut plus_rect: Option<egui::Rect> = None;
        {
            let active_fun = match self.preset_sel {
                Some((f, i)) => self.preset_category_of(f, i) == Some(PresetCategory::Fun),
                None => match self.active_preset_name() {
                    Some(n) => self.find_preset_by_name(&n).map(|(_, _, _, _, c)| c) == Some(PresetCategory::Fun),
                    None => false,
                },
            };
            let mut items: Vec<(std::borrow::Cow<'static, str>, bool, usize, f32, bool)> = Vec::new();
            for (i, (name, cfg, cat)) in self.factory.iter().enumerate() {
                if *cat != self.preset_tab {
                    continue;
                }
                let mut label = truncate_chars(name, 14);
                if let Some(hk) = self.config.preset_hotkeys.get(*name) {
                    let key_name = hk.rsplit('+').next().unwrap_or(hk).to_uppercase();
                    label = format!("{label} · {key_name}");
                }
                if *cat == PresetCategory::Voice && active_fun && self.config.default_voice_preset.as_deref() == Some(*name) {
                    label = format!("{label} •");
                }
                let cw = ((label.chars().count() as f32) * 6.4 + 14.0).clamp(44.0, 150.0);
                items.push((std::borrow::Cow::Owned(label), true, i, cw, self.preset_sel == Some((true, i)) || (self.preset_sel.is_none() && self.preset_match(cfg))));
            }
            for (i, p) in self.user_presets.iter().enumerate() {
                if p.category != self.preset_tab {
                    continue;
                }
                let mut label = truncate_chars(&p.name, 16);
                if let Some(hk) = self.config.preset_hotkeys.get(&p.name) {
                    let key_name = hk.rsplit('+').next().unwrap_or(hk).to_uppercase();
                    label = format!("{label} · {key_name}");
                }
                if p.category == PresetCategory::Voice && active_fun && self.config.default_voice_preset.as_deref() == Some(p.name.as_str()) {
                    label = format!("{label} •");
                }
                let cw = ((label.chars().count() as f32) * 6.4 + 14.0).clamp(44.0, 150.0);
                items.push((std::borrow::Cow::Owned(label), false, i, cw, self.preset_sel == Some((false, i)) || (self.preset_sel.is_none() && self.preset_match(&p.config))));
            }
            ui.spacing_mut().button_padding.x = 7.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                ui.spacing_mut().button_padding.x = 7.0;
                for (label, is_factory, idx, cw, active) in &items {
                    let (crect, cresp) = ui.allocate_exact_size(egui::vec2(*cw, 26.0), egui::Sense::click());
                    let cp = ui.painter();
                    let fill = if *active {
                        egui::Color32::from_rgb(58, 18, 22)
                    } else if cresp.hovered() {
                        egui::Color32::from_rgb(34, 34, 42)
                    } else {
                        egui::Color32::from_rgb(26, 26, 32)
                    };
                    if *active {
                        cp.rect_filled(crect.expand(1.5), 9.0, rgba(255, 59, 48, 26));
                    }
                    cp.rect_filled(crect, 8.0, fill);
                    let chip_stroke = if *active {
                        egui::Color32::from_rgb(229, 57, 53)
                    } else if cresp.hovered() {
                        egui::Color32::from_rgb(69, 69, 82)
                    } else {
                        egui::Color32::from_rgb(44, 44, 53)
                    };
                    cp.rect_stroke(crect, 8.0, egui::Stroke::new(1.0, chip_stroke), egui::StrokeKind::Inside);
                    cp.with_clip_rect(crect.shrink(4.0)).text(crect.center(), egui::Align2::CENTER_CENTER, &**label, egui::FontId::proportional(11.5), C_WHITE);
                    if cresp.hovered() { cresp.clone().on_hover_text(&**label); }
                    if cresp.clicked() {
                        if *is_factory {
                            pending_f = Some(*idx);
                        } else {
                            pending_u = Some(*idx);
                        }
                    }
                    if cresp.secondary_clicked() {
                        pending_ctx = Some((*is_factory, *idx, egui::pos2(crect.left(), crect.bottom() + 4.0)));
                    }
                }
                let (prect, presp) = ui.allocate_exact_size(egui::vec2(38.0, 26.0), egui::Sense::click());
                let pp = ui.painter();
                pp.rect_filled(prect, 8.0, if presp.hovered() { rgba(255, 255, 255, 28) } else { rgba(255, 255, 255, 18) });
                pp.text(prect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(14.0), C_WHITE);
                if presp.hovered() { presp.clone().on_hover_text("Сохранить текущий набор как пользовательский пресет"); }
                if presp.clicked() {
                    plus_clicked = true;
                }
                plus_rect = Some(prect);
            });
        }
        if let Some(i) = pending_f {
            if let Some((name, cfg, cat)) = self.factory.get(i).cloned() {
                self.activate_preset(true, i, &cfg, name, cat);
            }
        }
        if let Some(i) = pending_u {
            if let Some(p) = self.user_presets.get(i).cloned() {
                self.activate_preset(false, i, &p.config, &p.name.clone(), p.category);
            }
        }
        if let Some((ctx_factory, ctx_idx, ctx_pos)) = pending_ctx {
            self.preset_rename = false;
            self.preset_ctx = Some((ctx_factory, ctx_idx));
            self.preset_ctx_pos = ctx_pos;
        }
        if plus_clicked {
            self.preset_add_open = !self.preset_add_open;
        }
        if let Some((ctx_factory, ctx_idx)) = self.preset_ctx {
            let ctx_info = if ctx_factory {
                self.factory.get(ctx_idx).map(|(n, _, c)| (String::from(*n), *c))
            } else {
                self.user_presets.get(ctx_idx).map(|p| (p.name.clone(), p.category))
            };
            if let Some((ctx_name, ctx_cat)) = ctx_info {
                if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) && self.preset_capture.is_none() {
                    self.preset_rename = false;
                    self.preset_ctx = None;
                } else {
                    let mut rename_open_req = false;
                    let mut rename_save_req = false;
                    let mut rename_cancel_req = false;
                    let mut overwrite_req = false;
                    let mut delete_req = false;
                    let mut assign_req = false;
                    let mut clear_req = false;
                    let mut base_req = false;
                    let mut close_req = false;
                    let capturing = self.preset_capture.as_deref() == Some(ctx_name.as_str());
                    egui::Area::new(egui::Id::NULL.with("preset_ctx_menu"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(self.preset_ctx_pos)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::new()
                                .fill(rgba(24, 24, 28, 250))
                                .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 20)))
                                .corner_radius(12.0)
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(196.0);
                                    ui.label(egui::RichText::new(&ctx_name).size(12.0).strong().color(C_WHITE));
                                    ui.add_space(8.0);
                                    if capturing {
                                        ui.label(egui::RichText::new("Нажмите комбинацию (Esc — отмена)…").size(11.0).color(C_AMBER));
                                    } else if self.preset_rename {
                                        let rresp = ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text("Новое название").desired_width(196.0));
                                        if rresp.has_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                                            rename_save_req = true;
                                        }
                                        ui.add_space(8.0);
                                        ui.horizontal(|ui| {
                                            if glass_btn(ui, "Сохранить", egui::vec2(92.0, 26.0), 1, true).clicked() {
                                                rename_save_req = true;
                                            }
                                            if glass_btn(ui, "Отмена", egui::vec2(92.0, 26.0), 0, true).clicked() {
                                                rename_cancel_req = true;
                                            }
                                        });
                                    } else {
                                        if glass_btn(ui, "Переименовать", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                            rename_open_req = true;
                                        }
                                        ui.add_space(6.0);
                                        if glass_btn(ui, "Перезаписать текущими", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                            overwrite_req = true;
                                        }
                                        ui.add_space(6.0);
                                        if glass_btn(ui, "Удалить", egui::vec2(196.0, 26.0), 2, true).clicked() {
                                            delete_req = true;
                                        }
                                        ui.add_space(6.0);
                                        if glass_btn(ui, "Назначить хоткей", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                            assign_req = true;
                                        }
                                        ui.add_space(6.0);
                                        if glass_btn(ui, "Сбросить хоткей", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                            clear_req = true;
                                        }
                                        if ctx_cat == PresetCategory::Voice {
                                            ui.add_space(6.0);
                                            if glass_btn(ui, "Сделать базовым", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                                base_req = true;
                                            }
                                        }
                                    }
                                    ui.add_space(8.0);
                                    if glass_btn(ui, "Закрыть", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                        close_req = true;
                                    }
                                });
                        });
                    if rename_open_req {
                        self.preset_rename = true;
                        self.preset_name = ctx_name.clone();
                    }
                    if rename_save_req {
                        let new_name = self.preset_name.trim().to_string();
                        if new_name.is_empty() {
                            self.preset_message = String::from("Введите название пресета");
                            self.preset_msg_at = Instant::now();
                        } else {
                            self.rename_preset(ctx_factory, ctx_idx, &ctx_name, &new_name);
                            self.preset_ctx = None;
                        }
                        self.preset_rename = false;
                    }
                    if rename_cancel_req {
                        self.preset_rename = false;
                    }
                    if overwrite_req {
                        self.overwrite_preset(ctx_factory, ctx_idx, &ctx_name);
                        self.preset_ctx = None;
                        self.preset_rename = false;
                    }
                    if delete_req {
                        self.delete_preset(ctx_factory, ctx_idx, &ctx_name);
                        self.preset_ctx = None;
                        self.preset_rename = false;
                    }
                    if assign_req {
                        self.preset_capture = Some(ctx_name.clone());
                    }
                    if clear_req {
                        self.config.preset_hotkeys.remove(&ctx_name);
                        self.sync_preset_hotkeys();
                        self.touch();
                        self.preset_ctx = None;
                    }
                    if base_req {
                        self.config.default_voice_preset = Some(ctx_name.clone());
                        self.touch();
                        self.preset_ctx = None;
                    }
                    if close_req {
                        self.preset_ctx = None;
                    }
                }
            } else {
                self.preset_ctx = None;
            }
        }
        if self.preset_add_open {
            if let Some(anchor) = plus_rect {
                let mut save_req = false;
                let mut cancel_req = false;
                let px = (anchor.right() - 256.0).max(8.0);
                let py = anchor.bottom() + 8.0;
                egui::Area::new(egui::Id::NULL.with("preset_popup"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(px, py))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::new()
                            .fill(rgba(24, 24, 28, 250))
                            .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 20)))
                            .corner_radius(14.0)
                            .inner_margin(egui::Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(232.0);
                                ui.label(egui::RichText::new("Новый пресет").size(13.0).strong().color(C_WHITE));
                                ui.add_space(8.0);
                                let resp = ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text("Название пресета").desired_width(232.0));
                                if resp.has_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                                    save_req = true;
                                }
                                if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                                    cancel_req = true;
                                }
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if glass_btn(ui, "Сохранить", egui::vec2(92.0, 28.0), 1, true).clicked() {
                                        save_req = true;
                                    }
                                    if glass_btn(ui, "Отмена", egui::vec2(80.0, 28.0), 0, true).clicked() {
                                        cancel_req = true;
                                    }
                                });
                            });
                    });
                if save_req {
                    self.save_current_preset();
                    self.preset_add_open = false;
                }
                if cancel_req {
                    self.preset_add_open = false;
                    self.preset_name.clear();
                }
            }
        }
        ui.add_space(12.0);
        {
            let (card_rect, _card_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 144.0), egui::Sense::hover());
            let cp = ui.painter();
            cp.rect_filled(card_rect, 8.0, c_card());
            cp.rect_stroke(card_rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(38, 38, 47)), egui::StrokeKind::Inside);
            cp.line_segment([egui::pos2(card_rect.left() + 10.0, card_rect.top() + 0.5), egui::pos2(card_rect.right() - 10.0, card_rect.top() + 0.5)], egui::Stroke::new(1.0, rgba(255, 255, 255, 14)));
            let inner_left = card_rect.left() + 8.0;
            let inner_w = (card_rect.width() - 16.0).max(40.0);
            let voice_rect = egui::Rect::from_min_size(egui::pos2(inner_left, card_rect.top() + 8.0), egui::vec2(inner_w, 30.0));
            let mut og = self.config.output_gain_db;
            let (ch, left) = mixer_strip(ui, voice_rect, "mix_voice", "Голос (Out)", &mut og, -30.0, 12.0, 0.0, 0, self.config.voice_muted);
            if ch {
                self.config.output_gain_db = og;
                self.dirty = true;
            }
            if left {
                self.config.voice_muted = !self.config.voice_muted;
                self.touch();
            }
            let crow = egui::Rect::from_min_size(egui::pos2(inner_left, card_rect.top() + 44.0), egui::vec2(inner_w, 22.0));
            let mut mchild = ui.new_child(egui::UiBuilder::new().max_rect(crow).layout(egui::Layout::left_to_right(egui::Align::Center)));
            mchild.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            mchild.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let (icon_rect, _icon_resp) = mchild.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            let mp = mchild.painter();
            line_icon(&mp, icon_rect.center(), 0, C_MUTED);
            let combo_w = mchild.available_width().min(320.0).max(40.0);
            if device_combo(&mut mchild, "mix_monitor_dev", &mut self.config.monitor_device, &self.output_devices, "Наушники", "Прослушка: ", combo_w) {
                self.needs_restart = true;
                self.touch();
            }
            let strip_rect = egui::Rect::from_min_size(egui::pos2(inner_left, card_rect.top() + 72.0), egui::vec2(inner_w, 28.0));
            let mut mg = self.config.monitor_gain_db;
            let (ch, left) = mixer_strip(ui, strip_rect, "mix_monitor", "Прослушка", &mut mg, -30.0, 12.0, 0.0, 1, self.config.monitor_enabled);
            if ch {
                self.config.monitor_gain_db = mg;
                self.dirty = true;
            }
            if left {
                self.config.monitor_enabled = !self.config.monitor_enabled;
                self.engine.set_monitor_enabled(self.config.monitor_enabled);
                if self.config.monitor_enabled && !self.engine.mon_ok {
                    self.needs_restart = true;
                }
                self.touch();
            }
            let pad_rect = egui::Rect::from_min_size(egui::pos2(inner_left, card_rect.top() + 106.0), egui::vec2(inner_w, 30.0));
            let mut pg = self.soundpad.master_gain_db();
            let pads_active = self.soundpad.total_active_voices() > 0;
            let (ch, left) = mixer_strip(ui, pad_rect, "mix_pad", "Саундпад", &mut pg, -30.0, 18.0, 0.0, 2, pads_active);
            if ch {
                self.soundpad.set_master_gain_db(pg);
            }
            if left {
                self.soundpad.stop_all();
            }
        }
        self.soundpad_section(ui, rect);
    }
}
