use super::rack::eq_curve;
use super::theme::*;
use super::*;

fn switch_row(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        if module_switch(ui, value) {
            changed = true;
        }
        let label_w = (label.chars().count() as f32 * 6.4 + 12.0).clamp(60.0, 230.0);
        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(label_w, 21.0), egui::Sense::hover());
        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.5), C_WHITE);
    });
    changed
}

fn pct_slider(ui: &mut egui::Ui, dirty: &mut bool, id: &str, value: &mut f32, default_pct: f32, label: &str, width: f32, slot: f32) {
    let mut pct = (*value * 100.0).clamp(0.0, 100.0);
    if neon_slider(ui, id, &mut pct, 0.0..=100.0, default_pct, label, "%", width, slot) {
        *value = (pct / 100.0).clamp(0.0, 1.0);
        *dirty = true;
    }
}

fn inline_pct_slider(ui: &mut egui::Ui, dirty: &mut bool, id: &str, value: &mut f32, default_pct: f32, label: &str, width: f32, slot: f32) {
    let mut pct = (*value * 100.0).clamp(0.0, 100.0);
    if inline_slider(ui, id, &mut pct, 0.0..=100.0, default_pct, label, "%", width, slot) {
        *value = (pct / 100.0).clamp(0.0, 1.0);
        *dirty = true;
    }
}

fn inline_cfg_slider(ui: &mut egui::Ui, dirty: &mut bool, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot: f32) {
    if inline_slider(ui, id, value, range, default, label, suffix, width, slot) {
        *dirty = true;
    }
}

fn dist_shaped(x: f32, mode: i32, drive: f32) -> f32 {
    let g = 1.0 + drive.clamp(0.0, 1.0) * 24.0;
    match mode {
        1 => (g * x).tanh() * 0.85,
        2 => (g * x * 0.6).clamp(-1.0, 1.0),
        3 => {
            let t = (g * x * 0.5).rem_euclid(4.0) - 2.0;
            let a = t.abs();
            let folded = if a <= 1.0 { t } else if t >= 0.0 { 2.0 - a } else { a - 2.0 };
            folded * 0.8
        }
        4 => (g * x).abs().min(1.0) * 0.8,
        _ => x,
    }
}

fn draw_curve_graph(ui: &mut egui::Ui, rect: egui::Rect, pts: &[egui::Pos2]) {
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, rgba(255, 255, 255, 6));
    painter.rect_stroke(rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 15)), egui::StrokeKind::Inside);
    let mid_y = rect.center().y;
    let mid_x = rect.center().x;
    painter.line_segment([egui::pos2(rect.left() + 4.0, mid_y), egui::pos2(rect.right() - 4.0, mid_y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 30)));
    painter.line_segment([egui::pos2(mid_x, rect.top() + 3.0), egui::pos2(mid_x, rect.bottom() - 3.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 22)));
    if pts.len() >= 2 {
        for i in 0..pts.len() - 1 {
            let p0 = pts[i];
            let p1 = pts[i + 1];
            let cy = (p0.y + p1.y) * 0.5;
            let top = cy.min(mid_y);
            let h = (cy - mid_y).abs().max(1.0);
            let segs = 3usize;
            let seg_h = h / (segs as f32);
            for s in 0..segs {
                let dist_from_curve = if cy <= mid_y { s as f32 / (segs as f32) } else { (segs - 1 - s) as f32 / (segs as f32) };
                let alpha = (96.0 * (1.0 - dist_from_curve * 0.8)) as u8;
                painter.rect_filled(egui::Rect::from_min_size(egui::pos2(p0.x, top + seg_h * (s as f32)), egui::vec2((p1.x - p0.x) + 0.7, seg_h + 0.6)), 0.5, rgba(229, 57, 53, alpha));
            }
        }
        painter.add(egui::Shape::line(pts.to_vec(), egui::Stroke::new(4.0, rgba(255, 59, 48, 60))));
        painter.add(egui::Shape::line(pts.to_vec(), egui::Stroke::new(1.8, egui::Color32::from_rgb(242, 242, 245))));
    }
}

impl VoiceApp {
    pub(super) fn rack_page(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        col.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let w = rect.width();
        if self.needs_restart {
            if glass_btn(&mut col, "Перезапустить ядро", egui::vec2(w, 28.0), 1, true).clicked() {
                let (ins, outs) = enumerate_devices();
                self.input_devices = ins;
                self.output_devices = outs;
                self.restart_engine();
            }
            col.add_space(6.0);
        }
        let (tabs_rect, _tr) = col.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::hover());
        let labels = ["Тракт и динамика", "Тембр (EQ)", "Эффекты и синтез"];
        let seg_w = ((w - 12.0) / 3.0).max(80.0);
        for i in 0..3usize {
            let srect = egui::Rect::from_min_size(egui::pos2(tabs_rect.left() + (i as f32) * (seg_w + 6.0), tabs_rect.top()), egui::vec2(seg_w, 28.0));
            let resp = col.interact(srect, col.scope_id().with(("rack_tab", i as u32)), egui::Sense::click());
            let active = (self.rack_tab as usize) == i;
            let tp = col.painter();
            let fill = if active {
                egui::Color32::from_rgb(58, 18, 22)
            } else if resp.hovered() {
                egui::Color32::from_rgb(34, 34, 42)
            } else {
                egui::Color32::from_rgb(26, 26, 32)
            };
            if active {
                tp.rect_filled(srect.expand(1.5), 9.0, rgba(255, 59, 48, 26));
            }
            tp.rect_filled(srect, 8.0, fill);
            let seg_stroke = if active {
                egui::Color32::from_rgb(229, 57, 53)
            } else if resp.hovered() {
                egui::Color32::from_rgb(69, 69, 82)
            } else {
                egui::Color32::from_rgb(44, 44, 53)
            };
            tp.rect_stroke(srect, 8.0, egui::Stroke::new(1.0, seg_stroke), egui::StrokeKind::Inside);
            tp.with_clip_rect(srect.shrink(4.0)).text(srect.center(), egui::Align2::CENTER_CENTER, labels[i], egui::FontId::proportional(11.5), C_WHITE);
            if resp.clicked() && !active {
                self.rack_tab = i as u8;
            }
        }
        col.add_space(8.0);
        match self.rack_tab {
            0 => self.rack_tract(&mut col, w),
            1 => self.rack_eq_tab(&mut col, w),
            _ => self.rack_fx_tab(&mut col, w),
        }
    }

    fn rack_tract(&mut self, ui: &mut egui::Ui, w: f32) {
        let slot = 30.0;
        {
            let (r, _r1) = ui.allocate_exact_size(egui::vec2(w, 272.0), egui::Sense::hover());
            let noise_on = self.config.noise_enabled;
            let (mut body, ch) = begin_card(ui, r, "Очистка", C_CYAN, noise_on, Some(&mut self.config.noise_enabled), None);
            if ch {
                self.touch();
            }
            let bw = (r.width() - 20.0).max(120.0);
            let prev_profile_gain = self.config.input_gain_db;
            let prev_profile_mix = self.config.noise_mix;
            let prev_profile_hp = self.config.hp_freq;
            let prev_profile_gate = self.config.gate_threshold_db;
            cfg_slider(&mut body, &mut self.dirty, "rk_input_gain", &mut self.config.input_gain_db, -24.0..=36.0, 0.0, "Input Gain", "dB", bw, slot);
            pct_slider(&mut body, &mut self.dirty, "rk_noise_mix", &mut self.config.noise_mix, 65.0, "RNNoise", bw, slot);
            if high_pass_slider(&mut body, &mut self.config.hp_freq, bw, slot) {
                self.dirty = true;
            }
            {
                let mut on = self.config.gate_enabled;
                let lamp_on = self.gate_lamp;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut on);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(104.0, 21.0), egui::Sense::hover());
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
            let (mrect, _mr) = body.allocate_exact_size(egui::vec2(bw, 20.0), egui::Sense::hover());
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
            mp.text(egui::pos2(mrect.right(), mrect.center().y), egui::Align2::RIGHT_CENTER, format!("{:.1} дБ", self.vu_in_db), egui::FontId::monospace(11.0), C_WHITE);
            body.add_space(4.0);
            let calib_status = self.meters.calib_status();
            let calib_label = match calib_status {
                1 => "Тишина… не говорите (клик — отмена)",
                2 => "Говорите обычную фразу… (клик — отмена)",
                3 => "Готово! Настроено под ваш голос (повторить)",
                4 => "Калибровка не удалась (повторить)",
                _ => "Калибровать микрофон",
            };
            let calib_hover = if calib_status == 4 {
                self.calib_error_text.clone()
            } else if calib_status == 3 {
                self.calib_info_text.clone()
            } else {
                String::new()
            };
            let mut calib_resp = glass_btn(&mut body, calib_label, egui::vec2(bw, 28.0), if calib_status == 3 { 1 } else { 0 }, true);
            if !calib_hover.is_empty() {
                calib_resp = calib_resp.on_hover_text(calib_hover);
            }
            if calib_resp.clicked() {
                if calib_status == 1 || calib_status == 2 {
                    self.meters.calib_command.store(2, Ordering::Relaxed);
                } else {
                    self.meters.calib_command.store(1, Ordering::Relaxed);
                }
            }
            body.add_space(2.0);
            {
                let mut lock = self.config.mic_profile.lock_to_presets;
                if switch_row(&mut body, "Держать для всех пресетов", &mut lock) {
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
        }
        ui.add_space(8.0);
        {
            let (r, _r2) = ui.allocate_exact_size(egui::vec2(w, 219.0), egui::Sense::hover());
            let comp_on = self.config.comp_enabled;
            let (mut body, ch) = begin_card(ui, r, "Динамика", C_INDIGO, comp_on, Some(&mut self.config.comp_enabled), None);
            if ch {
                self.touch();
            }
            let bw = (r.width() - 20.0).max(120.0);
            {
                let mut on = self.config.agc_enabled;
                let agc_db = self.agc_display_db;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut on);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(164.0, 21.0), egui::Sense::hover());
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
            cfg_slider(&mut body, &mut self.dirty, "rk_agc_target", &mut self.config.agc_target_db, -24.0..=-6.0, -14.0, "Целевой уровень", "dB", bw, slot);
            cfg_slider(&mut body, &mut self.dirty, "rk_comp_thr", &mut self.config.comp_threshold_db, -36.0..=0.0, -18.0, "Порог", "dB", bw, slot);
            cfg_slider(&mut body, &mut self.dirty, "rk_comp_ratio", &mut self.config.comp_ratio, 1.0..=20.0, 4.0, "Ratio", ":1", bw, slot);
            cfg_slider(&mut body, &mut self.dirty, "rk_comp_attack", &mut self.config.comp_attack_ms, 0.1..=100.0, 10.0, "Attack", "ms", bw, slot);
            body.add_space(2.0);
            let gr = self.gr_display_db;
            gr_bar(&mut body, gr);
        }
    }

    fn rack_eq_tab(&mut self, ui: &mut egui::Ui, w: f32) {
        let avail = ui.available_height().max(240.0);
        let (r, _r3) = ui.allocate_exact_size(egui::vec2(w, avail), egui::Sense::hover());
        let mut eq_on = self.config.low_shelf_enabled || self.config.lowmid_enabled || self.config.mid_enabled || self.config.presence_enabled || self.config.high_shelf_enabled;
        let eq_led = eq_on;
        let (mut body, ch2) = begin_card(ui, r, "Тембр (EQ)", C_PINK, eq_led, Some(&mut eq_on), None);
        if ch2 {
            self.config.low_shelf_enabled = eq_on;
            self.config.mid_enabled = eq_on;
            self.config.lowmid_enabled = eq_on;
            self.config.presence_enabled = eq_on;
            self.config.high_shelf_enabled = eq_on;
            self.touch();
        }
        let bw = (r.width() - 20.0).max(120.0);
        let body_h = (avail - 54.0).max(160.0);
        let graph_h = (body_h - 5.0 * 32.0 - 26.0 - 16.0).clamp(150.0, 300.0);
        let (crect, _cr) = body.allocate_exact_size(egui::vec2(bw, graph_h), egui::Sense::hover());
        if eq_curve(&mut body, crect, &mut self.config) {
            self.dirty = true;
        }
        body.add_space(8.0);
        let slot = 32.0;
        {
            let eq_ctx = body.ctx().clone();
            if eq_ctx.input(|i| i.modifiers.ctrl) {
                if let Some(ptr) = eq_ctx.input(|i| i.pointer.latest_pos()) {
                    let rows_top = crect.bottom() + 8.0;
                    for band_idx in 0..5usize {
                        let row = egui::Rect::from_min_size(egui::pos2(crect.left(), rows_top + (band_idx as f32) * 32.0), egui::vec2(bw, 32.0));
                        if row.contains(ptr) {
                            let scroll_y = eq_ctx.input(|i| i.smooth_scroll_delta.y);
                            if scroll_y.abs() > 0.001 {
                                let dir = if scroll_y < 0.0 { 1.0f32 } else { -1.0f32 };
                                let step = 1.08f32.powf(dir) as f64;
                                let mut bands = self.config.eq_bands();
                                let b = &mut bands[band_idx];
                                b.width = match b.kind {
                                    crate::state::EqKind::Peak => (b.width * step).clamp(0.3, 6.0),
                                    _ => (b.width * step).clamp(0.1, 1.0),
                                };
                                self.config.apply_eq_bands(&bands);
                                self.dirty = true;
                                eq_ctx.input_mut(|i| { i.smooth_scroll_delta = egui::Vec2::ZERO; i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. })); });
                            }
                            break;
                        }
                    }
                }
            }
        }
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
        if let Some(which) = eqm {
            self.eq_macro(which);
        }
    }

    fn rack_fx_tab(&mut self, ui: &mut egui::Ui, w: f32) {
        let card_w = ((w - 8.0) / 2.0).max(120.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            {
                let (r, _r1) = ui.allocate_exact_size(egui::vec2(card_w, 180.0), egui::Sense::hover());
                let dist_on = self.config.distortion_enabled;
                let mut dist_sw = dist_on;
                let (mut body, ch) = begin_card(ui, r, "Distortion / Waveshaper", C_PITCH, dist_on, Some(&mut dist_sw), None);
                if ch {
                    self.config.distortion_enabled = dist_sw;
                    self.touch();
                }
                let bw = (r.width() - 20.0).max(100.0);
                let mut mode_req: Option<f32> = None;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                    let mw = (bw - 24.0) / 5.0;
                    for (label, mode_v) in [("Off", 0.0f32), ("Soft", 1.0), ("Hard", 2.0), ("Fold", 3.0), ("Rect", 4.0)] {
                        let active = (self.config.distortion_mode.round() as i32) == (mode_v as i32);
                        if glass_btn(ui, label, egui::vec2(mw, 22.0), if active { 1 } else { 0 }, true).clicked() {
                            mode_req = Some(mode_v);
                        }
                    }
                });
                if let Some(mode_v) = mode_req {
                    self.config.distortion_mode = mode_v;
                    self.touch();
                }
                body.add_space(3.0);
                let (grect, _gr) = body.allocate_exact_size(egui::vec2(bw, 38.0), egui::Sense::hover());
                {
                    let mode_i = self.config.distortion_mode.round() as i32;
                    let drive_v = self.config.distortion_drive;
                    let mix_v = self.config.distortion_mix;
                    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(41);
                    for i in 0..=40usize {
                        let xv = -1.0 + 2.0 * (i as f32) / 40.0;
                        let shaped = if mode_i <= 0 { xv } else { dist_shaped(xv, mode_i, drive_v) };
                        let yv = if mode_i <= 0 { xv } else { (xv * (1.0 - mix_v) + shaped * mix_v).clamp(-1.0, 1.0) };
                        pts.push(egui::pos2(grect.left() + 2.0 + (grect.width() - 4.0) * (i as f32) / 40.0, grect.center().y - yv * (grect.height() * 0.5 - 3.0)));
                    }
                    draw_curve_graph(&mut body, grect, &pts);
                }
                inline_pct_slider(&mut body, &mut self.dirty, "rk_dist_drive", &mut self.config.distortion_drive, 50.0, "Drive", bw, 30.0);
                inline_pct_slider(&mut body, &mut self.dirty, "rk_dist_mix", &mut self.config.distortion_mix, 80.0, "Mix", bw, 30.0);
            }
            {
                let (r, _r2) = ui.allocate_exact_size(egui::vec2(card_w, 180.0), egui::Sense::hover());
                let crush_on = self.config.bitcrush_enabled;
                let mut crush_sw = crush_on;
                let (mut body, ch) = begin_card(ui, r, "Bitcrusher", C_PITCH, crush_on, Some(&mut crush_sw), None);
                if ch {
                    self.config.bitcrush_enabled = crush_sw;
                    self.touch();
                }
                let bw = (r.width() - 20.0).max(100.0);
                let mut bits_v = self.config.bitcrush_bits;
                if inline_slider(&mut body, "rk_crush_bits", &mut bits_v, 2.0..=16.0, 16.0, "Bits", " бит", bw, 42.0) {
                    self.config.bitcrush_bits = bits_v.round();
                    self.dirty = true;
                }
                let mut ds_v = self.config.bitcrush_downsample;
                if inline_slider(&mut body, "rk_crush_down", &mut ds_v, 1.0..=24.0, 1.0, "Downsample", "x", bw, 42.0) {
                    self.config.bitcrush_downsample = ds_v.round();
                    self.dirty = true;
                }
                body.add_space(3.0);
                let (grect, _gr) = body.allocate_exact_size(egui::vec2(bw, 38.0), egui::Sense::hover());
                {
                    let bits_i = (self.config.bitcrush_bits.round() as u32).clamp(2, 16);
                    let ds_i = (self.config.bitcrush_downsample.round() as usize).clamp(1, 24);
                    let levels = (1u32 << bits_i) as f32;
                    let step = 2.0 / levels;
                    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(49);
                    for i in 0..48usize {
                        let held = (i / ds_i) * ds_i;
                        let phase = (held as f32) / 48.0 * std::f32::consts::TAU * 2.0;
                        let s = phase.sin();
                        let q = ((s / step).round() * step).clamp(-1.0, 1.0);
                        pts.push(egui::pos2(grect.left() + 2.0 + (grect.width() - 4.0) * (i as f32) / 47.0, grect.center().y - q * (grect.height() * 0.5 - 3.0)));
                    }
                    draw_curve_graph(&mut body, grect, &pts);
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            {
                let (r, _r3) = ui.allocate_exact_size(egui::vec2(card_w, 246.0), egui::Sense::hover());
                let any_on = self.config.pitch_enabled || self.config.ringmod_enabled;
                let (mut body, _ch) = begin_card(ui, r, "Pitch Shifter & Ring Mod", C_PITCH, any_on, None, None);
                let bw = (r.width() - 20.0).max(100.0);
                {
                    let mut on = self.config.pitch_enabled;
                    if switch_row(&mut body, "Pitch Shifter", &mut on) {
                        self.config.pitch_enabled = on;
                        self.touch();
                    }
                }
                body.add_space(2.0);
                inline_cfg_slider(&mut body, &mut self.dirty, "rk_pitch_shift", &mut self.config.pitch_semitones, -12.0..=12.0, 0.0, "Сдвиг", "ст.", bw, 34.0);
                inline_pct_slider(&mut body, &mut self.dirty, "rk_pitch_mix", &mut self.config.pitch_mix, 100.0, "Mix", bw, 34.0);
                {
                    let (drect, _dr) = body.allocate_exact_size(egui::vec2(bw, 10.0), egui::Sense::hover());
                    body.painter().line_segment([egui::pos2(drect.left() + 2.0, drect.center().y), egui::pos2(drect.right() - 2.0, drect.center().y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 16)));
                }
                {
                    let mut on = self.config.ringmod_enabled;
                    if switch_row(&mut body, "Ring Modulator", &mut on) {
                        self.config.ringmod_enabled = on;
                        self.touch();
                    }
                }
                body.add_space(2.0);
                inline_cfg_slider(&mut body, &mut self.dirty, "rk_ring_freq", &mut self.config.ringmod_freq, 20.0..=1200.0, 220.0, "Freq", " Гц", bw, 34.0);
                inline_pct_slider(&mut body, &mut self.dirty, "rk_ring_mix", &mut self.config.ringmod_mix, 50.0, "Mix", bw, 34.0);
            }
            {
                let (r, _r4) = ui.allocate_exact_size(egui::vec2(card_w, 246.0), egui::Sense::hover());
                let rev_on = self.config.reverb_enabled;
                let mut rev_sw = rev_on;
                let (mut body, ch) = begin_card(ui, r, "Пространство / Reverb", C_PITCH, rev_on, Some(&mut rev_sw), None);
                if ch {
                    self.config.reverb_enabled = rev_sw;
                    self.touch();
                }
                let bw = (r.width() - 20.0).max(100.0);
                inline_pct_slider(&mut body, &mut self.dirty, "rk_reverb_room", &mut self.config.reverb_room_size, 50.0, "Room Size", bw, 64.0);
                inline_pct_slider(&mut body, &mut self.dirty, "rk_reverb_damp", &mut self.config.reverb_damping, 50.0, "Damping", bw, 64.0);
                inline_pct_slider(&mut body, &mut self.dirty, "rk_reverb_mix", &mut self.config.reverb_mix, 25.0, "Mix", bw, 64.0);
            }
        });
        ui.add_space(10.0);
        {
            let (r, _r5) = ui.allocate_exact_size(egui::vec2(w, 163.0), egui::Sense::hover());
            let synth_on = self.config.synth_enabled;
            let mut synth_sw = synth_on;
            let (mut body, ch) = begin_card(ui, r, "Voice-to-Synth & Auto-Tune", C_PITCH, synth_on, Some(&mut synth_sw), None);
            if ch {
                self.config.synth_enabled = synth_sw;
                self.touch();
            }
            let bw = (r.width() - 20.0).max(120.0);
            let mut mode_req: Option<f32> = None;
            let mode_btn_w = ((bw - 18.0) / 4.0).max(40.0);
            let mode_btn_h = 20.0f32;
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                for (label, mode_v) in [("Off", 0.0f32), ("Hard Tune", 1.0), ("Synth", 2.0), ("Vocoder", 4.0)] {
                    let active = (self.config.synth_mode.round() as i32) == (mode_v as i32);
                    if glass_btn(ui, label, egui::vec2(mode_btn_w, mode_btn_h), if active { 1 } else { 0 }, true).clicked() {
                        mode_req = Some(mode_v);
                    }
                }
            });
            if let Some(mode_v) = mode_req {
                self.config.synth_mode = mode_v;
                self.touch();
            }
            body.add_space(3.0);
            let mut timbre_req: Option<f32> = None;
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                for (label, timbre_v) in [("3xOsc", 0.0f32), ("Sakura", 1.0), ("Biohazard", 2.0), ("8-Bit", 3.0)] {
                    let active = (self.config.synth_timbre.round() as i32) == (timbre_v as i32);
                    if glass_btn(ui, label, egui::vec2(mode_btn_w, mode_btn_h), if active { 1 } else { 0 }, true).clicked() {
                        timbre_req = Some(timbre_v);
                    }
                }
            });
            if let Some(timbre_v) = timbre_req {
                self.config.synth_timbre = timbre_v;
                self.touch();
            }
            body.add_space(3.0);
            body.add_space(4.0);
            let freq = self.meters.synth_freq();
            let (srect, _sr) = body.allocate_exact_size(egui::vec2(bw, 22.0), egui::Sense::hover());
            {
                let sp = body.painter();
                let pill = egui::Rect::from_min_size(srect.min, egui::vec2(118.0, 22.0));
                sp.rect_filled(pill, 6.0, rgba(255, 255, 255, 7));
                sp.rect_stroke(pill, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 15)), egui::StrokeKind::Inside);
                let note_text = crate::dsp::note_name(freq);
                let note_col = if freq > 20.0 { egui::Color32::WHITE } else { C_MUTED };
                sp.with_clip_rect(pill.shrink(4.0)).text(pill.center(), egui::Align2::CENTER_CENTER, format!("Нота: {note_text}"), egui::FontId::proportional(12.0), note_col);
                let freq_text = if freq > 20.0 { format!("{freq:.0} Гц") } else { String::from("— Гц") };
                sp.with_clip_rect(srect).text(egui::pos2(srect.right(), srect.center().y), egui::Align2::RIGHT_CENTER, freq_text, egui::FontId::monospace(11.0), C_MUTED);
            }
            body.add_space(3.0);
            body.add_space(4.0);
            let (prect, _pr) = body.allocate_exact_size(egui::vec2(bw, 34.0), egui::Sense::hover());
            let detected: i32 = if freq > 20.0 && freq.is_finite() {
                let midi = (69.0 + 12.0 * (freq / 440.0).log2()).round() as i32;
                midi.rem_euclid(12)
            } else {
                -1
            };
            let root_semi = self.config.synth_root.round() as i32;
            let white_semis: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
            let white_names: [&str; 7] = ["C", "D", "E", "F", "G", "A", "B"];
            let black_semis: [i32; 5] = [1, 3, 6, 8, 10];
            let black_names: [&str; 5] = ["C#", "D#", "F#", "G#", "A#"];
            let white_w = bw / 7.0;
            let white_h = 20.0;
            let black_h = 18.0;
            let white_top = prect.top() + (34.0 - white_h);
            let mut white_rects: [(egui::Rect, i32, usize); 7] = [(egui::Rect::NOTHING, 0, 0); 7];
            for i in 0..7usize {
                let semi = white_semis.get(i).copied().unwrap_or(0);
                let krect = egui::Rect::from_min_size(egui::pos2(prect.left() + (i as f32) * white_w, white_top), egui::vec2(white_w.max(10.0), white_h));
                white_rects[i] = (krect, semi, i);
                let fill = if root_semi == semi {
                    rgba(229, 57, 53, 190)
                } else if detected == semi {
                    rgba(242, 242, 245, 150)
                } else {
                    rgba(255, 255, 255, 20)
                };
                let kp = body.painter();
                kp.rect_filled(krect, 4.0, fill);
                kp.rect_stroke(krect, 4.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 18)), egui::StrokeKind::Inside);
                let tcol = if root_semi == semi || detected == semi { egui::Color32::WHITE } else { C_MUTED };
                let wname = white_names.get(i).copied().unwrap_or("");
                kp.with_clip_rect(krect).text(egui::pos2(krect.center().x, krect.bottom() - 3.0), egui::Align2::CENTER_BOTTOM, wname, egui::FontId::proportional(9.0), tcol);
            }
            let black_w = white_w * 0.62;
            let black_center_mult: [f32; 5] = [1.0, 2.0, 4.0, 5.0, 6.0];
            let mut black_rects: [(egui::Rect, i32, usize); 5] = [(egui::Rect::NOTHING, 0, 0); 5];
            for i in 0..5usize {
                let semi = black_semis.get(i).copied().unwrap_or(0);
                let mult = black_center_mult.get(i).copied().unwrap_or(1.0);
                let cx = prect.left() + mult * white_w;
                let krect = egui::Rect::from_min_size(egui::pos2(cx - black_w * 0.5, prect.top()), egui::vec2(black_w.max(8.0), black_h));
                black_rects[i] = (krect, semi, i);
                let fill = if root_semi == semi {
                    rgba(229, 57, 53, 220)
                } else if detected == semi {
                    rgba(242, 242, 245, 180)
                } else {
                    rgba(10, 10, 14, 238)
                };
                let kp = body.painter();
                kp.rect_filled(krect, 4.0, fill);
                kp.rect_stroke(krect, 4.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
                let bname = black_names.get(i).copied().unwrap_or("");
                kp.with_clip_rect(krect).text(egui::pos2(krect.center().x, krect.bottom() - 2.0), egui::Align2::CENTER_BOTTOM, bname, egui::FontId::proportional(8.0), egui::Color32::WHITE);
            }
            let mut root_req: Option<f32> = None;
            for (krect, semi, wi) in white_rects {
                let kresp = body.interact(krect, body.scope_id().with(("synth_white", semi)), egui::Sense::click());
                if kresp.clicked() {
                    root_req = Some(semi as f32);
                }
                if kresp.hovered() {
                    let wname = white_names.get(wi).copied().unwrap_or("");
                    kresp.on_hover_text(wname.to_string());
                }
            }
            for (krect, semi, bi) in black_rects {
                let kresp = body.interact(krect, body.scope_id().with(("synth_black", semi)), egui::Sense::click());
                if kresp.clicked() {
                    root_req = Some(semi as f32);
                }
                if kresp.hovered() {
                    let bname = black_names.get(bi).copied().unwrap_or("");
                    kresp.on_hover_text(bname.to_string());
                }
            }
            if let Some(root_v) = root_req {
                self.config.synth_root = root_v;
                self.touch();
            }
        }
    }
}
