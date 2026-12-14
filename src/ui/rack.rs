use super::viz::draw_silk_spectrum;
use super::theme::*;
use super::*;

fn eq_x(rect: egui::Rect, freq: f64) -> f32 {
    let f = freq.clamp(20.0, 20_000.0);
    let t = ((f / 20.0).ln() / 1000.0_f64.ln()) as f32;
    rect.left() + t * rect.width()
}

fn eq_y(rect: egui::Rect, gain: f64) -> f32 {
    let t = ((18.0 - gain) / 36.0).clamp(0.0, 1.0) as f32;
    rect.top() + t * rect.height()
}

fn eq_freq_at_x(rect: egui::Rect, x: f32) -> f64 {
    let t = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
    20.0 * 1000.0_f64.powf(t)
}

fn eq_gain_at_y(rect: egui::Rect, y: f32) -> f64 {
    let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0) as f64;
    18.0 * (1.0 - 2.0 * t)
}

fn eq_curve(ui: &mut egui::Ui, rect: egui::Rect, cfg: &mut Config) -> bool {
    let mut changed = false;
    let painter = ui.painter();
    painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 14)), egui::StrokeKind::Inside);
    let zero_y = eq_y(rect, 0.0);
    for gf in [100.0f64, 1000.0, 10000.0] {
        let x = eq_x(rect, gf);
        painter.line_segment([egui::pos2(x, rect.top() + 6.0), egui::pos2(x, rect.bottom() - 14.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 16)));
        let label = match gf {
            100.0 => "100",
            1000.0 => "1k",
            _ => "10k",
        };
        painter.text(egui::pos2(x, rect.bottom() - 3.0), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(9.0), C_MUTED);
    }
    for (gg, txt) in [(12.0f64, "+12"), (0.0, "0"), (-12.0, "-12")] {
        let y = eq_y(rect, gg);
        let alpha = if gg == 0.0 { 46 } else { 22 };
        painter.line_segment([egui::pos2(rect.left() + 28.0, y), egui::pos2(rect.right() - 6.0, y)], egui::Stroke::new(1.0, rgba(255, 255, 255, alpha)));
        painter.text(egui::pos2(rect.left() + 2.0, y), egui::Align2::LEFT_CENTER, txt, egui::FontId::monospace(9.0), C_MUTED);
    }
    let bands = cfg.eq_bands();
    let coefficients = eq_coefficients(&bands);
    let pixels_per_point = ui.ctx().pixels_per_point();
    let steps = ((rect.width() * pixels_per_point * 4.0).ceil() as usize).max(512);
    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let freq = 20.0 * 1000.0_f64.powf(t);
        let gain = cascade_db(&coefficients, freq);
        pts.push(egui::pos2(rect.left() + rect.width() * t as f32, eq_y(rect, gain)));
    }
    let mut x = rect.left();
    while x < rect.right() - 2.0 {
        let tt = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let idx = (tt * steps as f32) as usize;
        let y = pts[idx.min(steps)].y;
        let top = y.min(zero_y);
        let h = (y - zero_y).abs().max(1.0);
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, top), egui::vec2(2.5, h)), 1.0, rgba(255, 255, 255, 42));
        x += 2.5;
    }
    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(5.0, rgba(94, 158, 255, 55))));
    painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0, rgba(255, 255, 255, 235))));
    let mut bands = cfg.eq_bands();
    let anchors: [(f64, f64, f64, bool, &str, u8); 5] = [
        (bands[0].frequency, bands[0].gain_db, bands[0].width, bands[0].enabled, "Low", 0),
        (bands[1].frequency, bands[1].gain_db, bands[1].width, bands[1].enabled, "Low-Mid", 1),
        (bands[2].frequency, bands[2].gain_db, bands[2].width, bands[2].enabled, "Mid", 2),
        (bands[3].frequency, bands[3].gain_db, bands[3].width, bands[3].enabled, "Presence", 3),
        (bands[4].frequency, bands[4].gain_db, bands[4].width, bands[4].enabled, "Air", 4),
    ];
    for (freq, gain, width_val, on, kind_label, band) in anchors {
        let center = egui::pos2(eq_x(rect, freq), eq_y(rect, gain));
        let hit = egui::Rect::from_center_size(center, egui::vec2(34.0, 34.0));
        let resp = ui.interact(hit, ui.scope_id().with(("eq_anchor", band)), egui::Sense::click_and_drag());
        let p = ui.painter();
        if resp.hovered() || resp.dragged() {
            p.circle_stroke(center, 11.0, egui::Stroke::new(1.5, rgba(255, 255, 255, 160)));
        }
        p.circle_filled(center, 8.0, if on { C_WHITE } else { rgba(148, 160, 184, 200) });
        p.circle_filled(center, 3.2, rgba(9, 11, 18, 230));
        if resp.double_clicked() {
            bands[band as usize].gain_db = 0.0;
            changed = true;
        } else if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let f_new = eq_freq_at_x(rect, pos.x);
                let g_new = eq_gain_at_y(rect, pos.y).clamp(-18.0, 18.0);
                let b = &mut bands[band as usize];
                b.enabled = true;
                b.frequency = f_new;
                b.gain_db = g_new;
                changed = true;
            }
        }
        if resp.hovered() {
            if ui.ctx().input(|i| i.modifiers.ctrl) {
                let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.001 {
                    let dir = if scroll_y < 0.0 { 1.0f32 } else { -1.0f32 };
                    let step = 1.08f32.powf(dir) as f64;
                    let b = &mut bands[band as usize];
                    b.width = match b.kind {
                        crate::state::EqKind::Peak => (b.width * step).clamp(0.15, 12.0),
                        _ => (b.width * step).clamp(0.1, 1.0),
                    };
                    changed = true;
                    ui.ctx().input_mut(|i| { i.smooth_scroll_delta = egui::Vec2::ZERO; i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. })); });
                }
            }
            let param = if band == 0 || band == 4 { "S" } else { "Q" };
            resp.clone().on_hover_text(format!("{kind_label}: {freq:.0} Hz {gain:+.1} dB {param} {width_val:.2}"));
        }
    }
    if changed {
        cfg.apply_eq_bands(&bands);
    }
    changed
}


impl VoiceApp {
    pub(super) fn rack_page(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut scroll_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        egui::ScrollArea::vertical().id_salt("dsp_rack_scroll").auto_shrink([false, false]).max_height(scroll_ui.available_height().max(0.0)).show(&mut scroll_ui, |ui| {
            ui.set_width(rect.width() - 4.0);
            if self.needs_restart {
                if glass_btn(ui, "Перезапустить ядро", egui::vec2(ui.available_width(), 32.0), 1, true).clicked() {
                    let (ins, outs) = enumerate_devices();
                    self.input_devices = ins;
                    self.output_devices = outs;
                    self.restart_engine();
                }
                ui.add_space(10.0);
            }
            let w = ui.available_width();
            {
                let (r, _r1) = ui.allocate_exact_size(egui::vec2(w, 424.0), egui::Sense::hover());
                let noise_on = self.config.noise_enabled;
                let (mut body, ch) = begin_card(ui, r, "Очистка", C_CYAN, noise_on, Some(&mut self.config.noise_enabled), None);
                if ch {
                    self.touch();
                }
                let bw = (r.width() - 24.0).max(120.0);
                let slot = 40.0;
                let prev_profile_gain = self.config.input_gain_db;
                let prev_profile_mix = self.config.noise_mix;
                let prev_profile_hp = self.config.hp_freq;
                let prev_profile_gate = self.config.gate_threshold_db;
                cfg_slider(&mut body, &mut self.dirty, "rk_input_gain", &mut self.config.input_gain_db, -24.0..=36.0, 0.0, "Input Gain", "dB", bw, slot);
                let mut mix_pct = self.config.noise_mix * 100.0;
                if neon_slider(&mut body, "rk_noise_mix", &mut mix_pct, 0.0..=100.0, 65.0, "RNNoise", "%", bw, slot) {
                    self.config.noise_mix = (mix_pct / 100.0).clamp(0.0, 1.0);
                    self.dirty = true;
                }
                if high_pass_slider(&mut body, &mut self.config.hp_freq, bw, slot) {
                    self.dirty = true;
                }
                {
                    let mut on = self.config.gate_enabled;
                    let lamp_on = self.gate_lamp;
                    body.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                        module_switch(ui, &mut on);
                        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(110.0, 21.0), egui::Sense::hover());
                        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Noise Gate", egui::FontId::proportional(12.5), C_WHITE);
                        let aw = ui.available_width();
                        let (brect, _br) = ui.allocate_exact_size(egui::vec2(aw.max(40.0), 21.0), egui::Sense::hover());
                        let p = ui.painter();
                        let dc = if lamp_on { C_MINT } else { rgba(255, 255, 255, 90) };
                        if lamp_on {
                            p.circle_filled(egui::pos2(brect.right() - 52.0, brect.center().y), 8.0, with_alpha(dc, 70));
                        }
                        p.circle_filled(egui::pos2(brect.right() - 52.0, brect.center().y), 4.0, dc);
                        p.text(egui::pos2(brect.right() - 40.0, brect.center().y), egui::Align2::LEFT_CENTER, if lamp_on { "OPEN" } else { "SHUT" }, egui::FontId::monospace(10.0), dc);
                    });
                    if on != self.config.gate_enabled {
                        self.config.gate_enabled = on;
                        self.touch();
                    }
                }
                cfg_slider(&mut body, &mut self.dirty, "rk_gate_thr", &mut self.config.gate_threshold_db, -70.0..=-10.0, -42.0, "Порог гейта", "dB", bw, slot);
                if self.config.mic_profile.calibrated && self.config.mic_profile.lock_to_presets {
                    if self.config.input_gain_db != prev_profile_gain {
                        self.config.mic_profile.input_gain_db = self.config.input_gain_db;
                    }
                    if self.config.noise_mix != prev_profile_mix {
                        self.config.mic_profile.rnnoise_mix = self.config.noise_mix;
                    }
                    if self.config.hp_freq != prev_profile_hp {
                        self.config.mic_profile.high_pass_hz = self.config.hp_freq;
                    }
                    if self.config.gate_threshold_db != prev_profile_gate {
                        self.config.mic_profile.gate_open_db = self.config.gate_threshold_db;
                        self.config.mic_profile.gate_close_db = self.config.gate_threshold_db - 6.0;
                    }
                }
                let (mrect, _mr) = body.allocate_exact_size(egui::vec2(bw, 24.0), egui::Sense::hover());
                let mp = body.painter();
                mp.text(egui::pos2(mrect.left(), mrect.center().y), egui::Align2::LEFT_CENTER, "Вход", egui::FontId::proportional(11.0), C_MUTED);
                let track = egui::Rect::from_min_size(egui::pos2(mrect.left() + 40.0, mrect.center().y - 3.0), egui::vec2((bw - 110.0).max(40.0), 6.0));
                mp.rect_filled(track, 3.0, rgba(255, 255, 255, 14));
                let frac = ((self.vu_in_db + 70.0) / 70.0).clamp(0.0, 1.0);
                if frac > 0.01 {
                    mp.rect_filled(egui::Rect::from_min_size(track.min, egui::vec2(track.width() * frac, 6.0)), 3.0, egui::Color32::WHITE);
                }
                let tfrac = ((self.config.gate_threshold_db + 70.0) / 70.0).clamp(0.0, 1.0);
                let tx = track.left() + track.width() * tfrac;
                mp.rect_filled(egui::Rect::from_min_size(egui::pos2(tx - 1.0, track.top() - 3.0), egui::vec2(2.0, 12.0)), 1.0, egui::Color32::from_rgb(255, 176, 120));
                mp.text(egui::pos2(mrect.right(), mrect.center().y), egui::Align2::RIGHT_CENTER, format!("{:.1} dB", self.vu_in_db), egui::FontId::monospace(11.0), C_WHITE);
                body.add_space(8.0);
                let calib_status = self.meters.calib_status();
                let calib_label = match calib_status {
                    1 => "Тишина… не говорите (клик — отмена)",
                    2 => "Говорите обычную фразу… (клик — отмена)",
                    3 => "Готово! Настроено под ваш голос (повторить)",
                    4 => "Калибровка не удалась (повторить)",
                    _ => "Калибровать микрофон",
                };
                if glass_btn(&mut body, calib_label, egui::vec2(bw, 34.0), if calib_status == 3 { 1 } else { 0 }, true).clicked() {
                    if calib_status == 1 || calib_status == 2 {
                        self.meters.calib_command.store(2, Ordering::Relaxed);
                    } else {
                        self.meters.calib_command.store(1, Ordering::Relaxed);
                    }
                }
                {
                    let mut lock = self.config.mic_profile.lock_to_presets;
                    body.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                        module_switch(ui, &mut lock);
                        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(220.0, 21.0), egui::Sense::hover());
                        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Держать для всех пресетов", egui::FontId::proportional(12.5), C_WHITE);
                    });
                    if lock != self.config.mic_profile.lock_to_presets {
                        self.config.mic_profile.lock_to_presets = lock;
                        if lock && self.config.mic_profile.calibrated {
                            let prof = self.config.mic_profile.clone();
                            self.config.input_gain_db = prof.input_gain_db.clamp(-24.0, 36.0);
                            self.config.gate_threshold_db = prof.gate_open_db.clamp(-70.0, -10.0);
                            self.config.noise_mix = prof.rnnoise_mix.clamp(0.0, 1.0);
                            self.config.hp_freq = self.config.hp_freq.max(prof.high_pass_hz.clamp(20.0, 500.0));
                        }
                        self.touch();
                    }
                }
                if calib_status == 4 {
                    let (erect, _er) = body.allocate_exact_size(egui::vec2(bw, 18.0), egui::Sense::hover());
                    body.painter().with_clip_rect(erect).text(erect.left_center(), egui::Align2::LEFT_CENTER, &self.calib_error_text, egui::FontId::proportional(10.5), C_RED);
                }
                if calib_status == 3 && !self.calib_info_text.is_empty() {
                    let (irec, _ir) = body.allocate_exact_size(egui::vec2(bw, 18.0), egui::Sense::hover());
                    body.painter().with_clip_rect(irec).text(irec.left_center(), egui::Align2::LEFT_CENTER, &self.calib_info_text, egui::FontId::proportional(10.5), C_MUTED);
                }
                let probe_active = self.engine.probe_active();
                let probe_label = if probe_active { "Запись raw-пробы…" } else { "Записать raw-пробу (5 сек)" };
                if glass_btn(&mut body, probe_label, egui::vec2(bw, 30.0), 0, !probe_active).clicked() {
                    self.engine.start_probe();
                }
                if self.engine.probe_done() && !probe_active {
                    let mod_db = self.engine.probe_modulation_db();
                    let probe_text = format!(
                        "Raw {} кадров · пустых {} · модуляция 2 Гц {:.2} dB{}",
                        self.engine.probe_total_frames(),
                        self.engine.probe_empty_frames(),
                        mod_db,
                        if self.engine.probe_error() { " · ошибка записи" } else { "" }
                    );
                    let (prect, _pr) = body.allocate_exact_size(egui::vec2(bw, 18.0), egui::Sense::hover());
                    body.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, &probe_text, egui::FontId::proportional(10.5), C_MUTED);
                }

            }
            ui.add_space(12.0);
            {
                let (r, _r2) = ui.allocate_exact_size(egui::vec2(w, 336.0), egui::Sense::hover());
                let comp_on = self.config.comp_enabled;
                let (mut body, ch) = begin_card(ui, r, "Динамика", C_INDIGO, comp_on, Some(&mut self.config.comp_enabled), None);
                if ch {
                    self.touch();
                }
                let bw = (r.width() - 24.0).max(120.0);
                let slot = 38.0;
                {
                    let mut on = self.config.agc_enabled;
                    let agc_db = self.agc_display_db;
                    body.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                        module_switch(ui, &mut on);
                        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(170.0, 21.0), egui::Sense::hover());
                        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "AGC (автоусиление)", egui::FontId::proportional(12.5), C_WHITE);
                        let aw = ui.available_width();
                        let (brect, _br) = ui.allocate_exact_size(egui::vec2(aw.max(40.0), 21.0), egui::Sense::hover());
                        let bcol = if agc_db >= 0.0 { C_MINT } else { C_MUTED };
                        ui.painter().with_clip_rect(brect).text(brect.right_center(), egui::Align2::RIGHT_CENTER, format!("{agc_db:+.1} дБ"), egui::FontId::monospace(12.0), bcol);
                    });
                    if on != self.config.agc_enabled {
                        self.config.agc_enabled = on;
                        self.touch();
                    }
                }
                cfg_slider(&mut body, &mut self.dirty, "rk_agc_target", &mut self.config.agc_target_db, -24.0..=-6.0, -14.0, "Целевой уровень", "dBFS", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_comp_thr", &mut self.config.comp_threshold_db, -36.0..=0.0, -18.0, "Порог", "dB", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_comp_ratio", &mut self.config.comp_ratio, 1.0..=20.0, 4.0, "Ratio", ":1", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_comp_attack", &mut self.config.comp_attack_ms, 0.1..=100.0, 10.0, "Attack", "ms", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_comp_release", &mut self.config.comp_release_ms, 10.0..=1000.0, 150.0, "Release", "ms", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_comp_makeup", &mut self.config.comp_makeup_db, 0.0..=24.0, 0.0, "Makeup", "dB", bw, slot);
                body.add_space(2.0);
                let gr = self.gr_display_db;
                gr_bar(&mut body, gr);
            }
            ui.add_space(12.0);
            {
                let (r, _r3) = ui.allocate_exact_size(egui::vec2(w, 438.0), egui::Sense::hover());
                let mut eq_on = self.config.low_shelf_enabled || self.config.lowmid_enabled || self.config.mid_enabled || self.config.presence_enabled || self.config.high_shelf_enabled;
                let eq_led = eq_on;
                let (mut body, ch2) = begin_card(ui, r, "Тембр", C_PINK, eq_led, Some(&mut eq_on), None);
                if ch2 {
                    self.config.low_shelf_enabled = eq_on;
                    self.config.mid_enabled = eq_on;
                    self.config.lowmid_enabled = eq_on;
                    self.config.presence_enabled = eq_on;
                    self.config.high_shelf_enabled = eq_on;
                    self.touch();
                }
                let bw = (r.width() - 24.0).max(120.0);
                let (crect, _cr) = body.allocate_exact_size(egui::vec2(bw, 160.0), egui::Sense::hover());
                draw_silk_spectrum(body.painter(), crect, &self.fft.levels, &self.fft_in.levels, 1.0, 0.0, 0.4);
                if eq_curve(&mut body, crect, &mut self.config) {
                    self.dirty = true;
                }
                body.add_space(8.0);
                let slot = 36.0;
                cfg_slider(&mut body, &mut self.dirty, "rk_eq_low", &mut self.config.low_shelf_gain_db, -18.0..=18.0, 0.0, "Low", "dB", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_eq_lowmid", &mut self.config.lowmid_gain_db, -18.0..=18.0, 0.0, "Low-Mid", "dB", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_eq_mid", &mut self.config.mid_gain_db, -18.0..=18.0, 0.0, "Mid", "dB", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_eq_pres", &mut self.config.presence_gain_db, -18.0..=18.0, 0.0, "Presence", "dB", bw, slot);
                cfg_slider(&mut body, &mut self.dirty, "rk_eq_air", &mut self.config.high_shelf_gain_db, -18.0..=18.0, 0.0, "Air", "dB", bw, slot);
                body.add_space(8.0);
                let mut eqm: Option<u8> = None;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    let mw = ((bw - 24.0) / 4.0).max(60.0);
                    if glass_btn(ui, "Плоский", egui::vec2(mw, 26.0), 0, true).clicked() { eqm = Some(0); }
                    if glass_btn(ui, "Радиоведущий", egui::vec2(mw, 26.0), 0, true).clicked() { eqm = Some(1); }
                    if glass_btn(ui, "Убрать бубнёж", egui::vec2(mw, 26.0), 0, true).clicked() { eqm = Some(2); }
                    if glass_btn(ui, "Чёткий Discord", egui::vec2(mw, 26.0), 0, true).clicked() { eqm = Some(3); }
                });
                if let Some(w) = eqm {
                    self.eq_macro(w);
                }
            }
            ui.add_space(12.0);
            {
                let fx_defs: [(u8, &str, bool, f32); 4] = [
                    (0, "Pitch Shifter", self.config.pitch_enabled, 84.0),
                    (1, "Saturation", self.config.saturation_enabled, 84.0),
                    (2, "Рация / Radio", self.config.radio_enabled, 112.0),
                    (3, "Reverb", self.config.reverb_enabled, 120.0),
                ];
                let mut card_h = 52.0 + 16.0 + 34.0 * 4.0;
                let mut anims = [0.0f32; 4];
                for (i, (_k, _t, on, full)) in fx_defs.iter().enumerate() {
                    let a = ui.ctx().animate_bool(ui.scope_id().with(("fx_acc", i as u32)), *on);
                    anims[i] = a;
                    card_h += full * a;
                }
                let (r, _r4) = ui.allocate_exact_size(egui::vec2(w, card_h), egui::Sense::hover());
                let any_on = fx_defs.iter().any(|d| d.2);
                let (mut body, _ch) = begin_card(ui, r, "Эффекты", C_PITCH, any_on, None, None);
                let bw = (r.width() - 24.0).max(120.0);
                for (i, (_k, title, on0, full)) in fx_defs.iter().enumerate() {
                    let mut on = *on0;
                    body.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                        module_switch(ui, &mut on);
                        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(150.0, 21.0), egui::Sense::hover());
                        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, *title, egui::FontId::proportional(12.5), C_WHITE);
                    });
                    match i {
                        0 => {
                            self.config.pitch_enabled = on;
                        }
                        1 => {
                            self.config.saturation_enabled = on;
                        }
                        2 => {
                            self.config.radio_enabled = on;
                        }
                        _ => {
                            self.config.reverb_enabled = on;
                        }
                    }
                    if on != *on0 {
                        self.touch();
                    }
                    let anim = anims[i];
                    if anim > 0.02 {
                        let ah = (full * anim).max(4.0);
                        let (arect, _ar) = body.allocate_exact_size(egui::vec2(bw, ah), egui::Sense::hover());
                        let mut fxui = body.new_child(egui::UiBuilder::new().max_rect(arect).layout(egui::Layout::top_down(egui::Align::Min)));
                        fxui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        match i {
                            0 => {
                                cfg_slider(&mut fxui, &mut self.dirty, "rk_pitch_shift", &mut self.config.pitch_semitones, -12.0..=12.0, 0.0, "Сдвиг", "ст.", bw, 38.0);
                                let mut pct = self.config.pitch_mix * 100.0;
                                if neon_slider(&mut fxui, "rk_pitch_mix", &mut pct, 0.0..=100.0, 100.0, "Mix", "%", bw, 38.0) {
                                    self.config.pitch_mix = (pct / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                            }
                            1 => {
                                let mut pct = self.config.saturation_drive * 100.0;
                                if neon_slider(&mut fxui, "rk_sat_drive", &mut pct, 0.0..=100.0, 35.0, "Drive", "%", bw, 38.0) {
                                    self.config.saturation_drive = (pct / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                                let mut pct2 = self.config.saturation_mix * 100.0;
                                if neon_slider(&mut fxui, "rk_sat_mix", &mut pct2, 0.0..=100.0, 60.0, "Mix", "%", bw, 38.0) {
                                    self.config.saturation_mix = (pct2 / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                            }
                            2 => {
                                let mut pct = self.config.radio_drive * 100.0;
                                if neon_slider(&mut fxui, "rk_radio_drive", &mut pct, 0.0..=100.0, 60.0, "Drive", "%", bw, 38.0) {
                                    self.config.radio_drive = (pct / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                                let mut pct2 = self.config.radio_mix * 100.0;
                                if neon_slider(&mut fxui, "rk_radio_mix", &mut pct2, 0.0..=100.0, 80.0, "Mix", "%", bw, 38.0) {
                                    self.config.radio_mix = (pct2 / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                                let mut noise_on = self.config.radio_noise;
                                let mut roger_on = self.config.radio_roger;
                                fxui.add_space(4.0);
                                fxui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    if glass_btn(ui, "Шум", egui::vec2(86.0, 26.0), if noise_on { 1 } else { 0 }, true).clicked() {
                                        noise_on = !noise_on;
                                    }
                                    if glass_btn(ui, "Roger Beep", egui::vec2(110.0, 26.0), if roger_on { 1 } else { 0 }, true).clicked() {
                                        roger_on = !roger_on;
                                    }
                                });
                                if noise_on != self.config.radio_noise {
                                    self.config.radio_noise = noise_on;
                                    self.touch();
                                }
                                if roger_on != self.config.radio_roger {
                                    self.config.radio_roger = roger_on;
                                    self.touch();
                                }
                            }
                            _ => {
                                let mut pct = self.config.reverb_room_size * 100.0;
                                if neon_slider(&mut fxui, "rk_reverb_room", &mut pct, 0.0..=100.0, 50.0, "Room Size", "%", bw, 38.0) {
                                    self.config.reverb_room_size = (pct / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                                let mut pct2 = self.config.reverb_damping * 100.0;
                                if neon_slider(&mut fxui, "rk_reverb_damp", &mut pct2, 0.0..=100.0, 50.0, "Damping", "%", bw, 38.0) {
                                    self.config.reverb_damping = (pct2 / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                                let mut pct3 = self.config.reverb_mix * 100.0;
                                if neon_slider(&mut fxui, "rk_reverb_mix", &mut pct3, 0.0..=100.0, 25.0, "Mix", "%", bw, 38.0) {
                                    self.config.reverb_mix = (pct3 / 100.0).clamp(0.0, 1.0);
                                    self.dirty = true;
                                }
                            }
                        }
                    }
                    body.add_space(6.0);
                }
            }
            ui.add_space(10.0);
            {
                let (r, _r1) = ui.allocate_exact_size(egui::vec2(w, 478.0), egui::Sense::hover());
                let fl_on = self.config.distortion_enabled || self.config.bitcrush_enabled || self.config.ringmod_enabled || self.config.synth_enabled;
                let (mut body, _ch) = begin_card(ui, r, "FL · Искажения и синтез", C_PITCH, fl_on, None, None);
                let bw = (r.width() - 24.0).max(120.0);
                let mut dist_on = self.config.distortion_enabled;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut dist_on);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(150.0, 21.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Distortion", egui::FontId::proportional(12.5), C_WHITE);
                });
                if dist_on != self.config.distortion_enabled {
                    self.config.distortion_enabled = dist_on;
                    self.touch();
                }
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                    let mw = (bw - 24.0) / 5.0;
                    for (label, mode_v) in [("Off", 0.0f32), ("Soft", 1.0), ("Hard", 2.0), ("Fold", 3.0), ("Rect", 4.0)] {
                        let active = (self.config.distortion_mode.round() as i32) == (mode_v as i32);
                        if glass_btn(ui, label, egui::vec2(mw, 24.0), if active { 1 } else { 0 }, true).clicked() {
                            self.config.distortion_mode = mode_v;
                            self.touch();
                        }
                    }
                });
                let mut pct = self.config.distortion_drive * 100.0;
                if neon_slider(&mut body, "rk_dist_drive", &mut pct, 0.0..=100.0, 50.0, "Drive", "%", bw, 38.0) {
                    self.config.distortion_drive = (pct / 100.0).clamp(0.0, 1.0);
                    self.dirty = true;
                }
                let mut pct2 = self.config.distortion_mix * 100.0;
                if neon_slider(&mut body, "rk_dist_mix", &mut pct2, 0.0..=100.0, 80.0, "Mix", "%", bw, 38.0) {
                    self.config.distortion_mix = (pct2 / 100.0).clamp(0.0, 1.0);
                    self.dirty = true;
                }
                body.add_space(8.0);
                let mut crush_on = self.config.bitcrush_enabled;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut crush_on);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(150.0, 21.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Bitcrusher", egui::FontId::proportional(12.5), C_WHITE);
                });
                if crush_on != self.config.bitcrush_enabled {
                    self.config.bitcrush_enabled = crush_on;
                    self.touch();
                }
                let mut bits_v = self.config.bitcrush_bits;
                if neon_slider(&mut body, "rk_crush_bits", &mut bits_v, 2.0..=16.0, 16.0, "Bits", " бит", bw, 38.0) {
                    self.config.bitcrush_bits = bits_v.round();
                    self.dirty = true;
                }
                let mut ds_v = self.config.bitcrush_downsample;
                if neon_slider(&mut body, "rk_crush_down", &mut ds_v, 1.0..=24.0, 1.0, "Downsample", "x", bw, 38.0) {
                    self.config.bitcrush_downsample = ds_v.round();
                    self.dirty = true;
                }
                body.add_space(8.0);
                let mut ring_on = self.config.ringmod_enabled;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut ring_on);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(150.0, 21.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Ring Modulator", egui::FontId::proportional(12.5), C_WHITE);
                });
                if ring_on != self.config.ringmod_enabled {
                    self.config.ringmod_enabled = ring_on;
                    self.touch();
                }
                let mut freq_v = self.config.ringmod_freq;
                if neon_slider(&mut body, "rk_ring_freq", &mut freq_v, 20.0..=1200.0, 220.0, "Freq", " Гц", bw, 38.0) {
                    self.config.ringmod_freq = freq_v;
                    self.dirty = true;
                }
                let mut pct3 = self.config.ringmod_mix * 100.0;
                if neon_slider(&mut body, "rk_ring_mix", &mut pct3, 0.0..=100.0, 50.0, "Mix", "%", bw, 38.0) {
                    self.config.ringmod_mix = (pct3 / 100.0).clamp(0.0, 1.0);
                    self.dirty = true;
                }
                body.add_space(8.0);
                let mut synth_on = self.config.synth_enabled;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut synth_on);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(150.0, 21.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Voice-to-Synth", egui::FontId::proportional(12.5), C_WHITE);
                });
                if synth_on != self.config.synth_enabled {
                    self.config.synth_enabled = synth_on;
                    self.touch();
                }
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                    let mw = (bw - 24.0) / 5.0;
                    for (label, mode_v) in [("Off", 0.0f32), ("Hard", 1.0), ("Saw", 2.0), ("Square", 3.0), ("Chord", 4.0)] {
                        let active = (self.config.synth_mode.round() as i32) == (mode_v as i32);
                        if glass_btn(ui, label, egui::vec2(mw, 24.0), if active { 1 } else { 0 }, true).clicked() {
                            self.config.synth_mode = mode_v;
                            self.touch();
                        }
                    }
                });
                let (nrect, _nr) = body.allocate_exact_size(egui::vec2(bw, 18.0), egui::Sense::hover());
                let shownote = crate::dsp::note_name(self.meters.synth_freq());
                body.painter().with_clip_rect(nrect).text(nrect.left_center(), egui::Align2::LEFT_CENTER, format!("Нота голоса: {}", shownote), egui::FontId::proportional(12.0), C_WHITE);
                let key_names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                let cell_w = bw / 12.0;
                let mut root_req: Option<f32> = None;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                    for semi in 0..12i32 {
                        let (krect, kresp) = ui.allocate_exact_size(egui::vec2(cell_w - 2.0, 30.0), egui::Sense::click());
                        let is_black = [1, 3, 6, 8, 10].contains(&semi);
                        let is_root = (self.config.synth_root.round() as i32) == semi;
                        let fill = if is_root { rgba(167, 139, 250, 120) } else if is_black { rgba(12, 12, 16, 230) } else { rgba(255, 255, 255, 22) };
                        let kp = ui.painter();
                        kp.rect_filled(krect, 4.0, fill);
                        kp.rect_stroke(krect, 4.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 26)), egui::StrokeKind::Inside);
                        kp.text(krect.center(), egui::Align2::CENTER_CENTER, key_names[semi as usize], egui::FontId::proportional(9.0), C_WHITE);
                        if kresp.clicked() {
                            root_req = Some(semi as f32);
                        }
                    }
                });
                if let Some(root_v) = root_req {
                    self.config.synth_root = root_v;
                    self.touch();
                }
            }        });
    }
}
