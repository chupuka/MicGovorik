use super::viz::{peak_update, vu_update};
use super::theme::*;
use super::*;

fn open_vbcable_download() {
    let _ = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", "https://vb-audio.com/Cable/"])
        .spawn();
}

impl VoiceApp {
    pub(super) fn poll(&mut self, focused: bool) {
        let now = Instant::now();
        let dt = self.last_poll.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.1);
        self.last_poll = Some(now);
        self.engine.drain_waveforms(&mut self.wave_in, &mut self.wave_out);
        let in_db = linear_to_db(self.meters.input_peak());
        let out_db = linear_to_db(self.meters.output_peak());
        self.vu_in_db = vu_update(self.vu_in_db, in_db, dt);
        self.vu_out_db = vu_update(self.vu_out_db, out_db, dt);
        self.vu_in_peak = peak_update(self.vu_in_peak, in_db, &mut self.vu_in_peak_timer, dt);
        self.vu_out_peak = peak_update(self.vu_out_peak, out_db, &mut self.vu_out_peak_timer, dt);
        self.gr_display_db = self.meters.gain_reduction_db();
        self.agc_display_db = self.meters.agc_gain_db();
        self.gate_lamp = self.meters.gate_open.load(Ordering::Relaxed);
        self.vad_level = self.meters.noise_vad();
        self.engine.drain_sink();
        self.fft_accum += dt;
        if self.fft_accum >= 0.025 {
            let fft_dt = self.fft_accum;
            self.fft_accum = 0.0;
            self.fft.process_with_scratch(&self.wave_out, 48000, fft_dt);
            let in_rate = self.engine.ui_input_rate;
            self.fft_in.process_with_scratch(&self.wave_in, in_rate, fft_dt);
        }
        let creative = self.config.saturation_enabled || self.config.radio_enabled || self.config.pitch_enabled || self.soundpad.any_active();
        let target_warm = if creative { 1.0 } else { 0.0 };
        let warm_rate = (dt * 2.5).clamp(0.0, 1.0);
        self.aurora_warm += (target_warm - self.aurora_warm) * warm_rate;
        if focused {
            let energy = ((self.vu_in_db + 55.0) / 35.0).clamp(0.0, 1.0);
            self.aurora_phase += f64::from(dt) * (0.25 + 0.45 * f64::from(energy));
        }
        self.engine.poll_probe();
        if self.probe_auto && !self.probe_auto_started && self.engine.main_ok {
            self.engine.start_probe();
            self.probe_auto_started = true;
        }
        let calib_status = self.meters.calib_status();
        if calib_status == 3 && self.calib_prev_status != 3 {
            self.config.input_gain_db = self.meters.calib_input_gain_db().clamp(-24.0, 36.0);
            self.config.gate_threshold_db = self.meters.calib_gate_open_db().clamp(-70.0, -10.0);
            self.config.noise_mix = self.meters.calib_noise_mix().clamp(0.0, 1.0);
            self.config.agc_target_db = self.meters.calib_agc_target_db().clamp(-24.0, -6.0);
            self.config.agc_enabled = true;
            self.config.hp_freq = self.meters.calib_high_pass_hz().clamp(20.0, 500.0);
            let calib_gain_db = self.config.input_gain_db;
            let calib_gate_open_db = self.config.gate_threshold_db;
            let calib_mix = self.config.noise_mix;
            let calib_hp_hz = self.config.hp_freq;
            let calib_lock = self.config.mic_profile.lock_to_presets;
            let calib_denoiser = self.config.denoiser;
            let calib_device = self.config.input_device.clone().unwrap_or_default();
            self.config.mic_profile = MicProfile {
                calibrated: true,
                device_name: calib_device,
                input_gain_db: calib_gain_db,
                gate_open_db: calib_gate_open_db,
                gate_close_db: self.meters.calib_gate_close_db().clamp(-76.0, -10.0),
                rnnoise_mix: calib_mix,
                high_pass_hz: calib_hp_hz,
                lock_to_presets: calib_lock,
                denoiser: calib_denoiser,
            };
            self.calib_info_text = format!(
                "SNR {:.1} dB · шум {:.1} dB · гейт {:.1}/{:.1} dB",
                self.meters.calib_snr_db(),
                self.meters.calib_noise_p90(),
                self.meters.calib_gate_open_db(),
                self.meters.calib_gate_close_db()
            );
            self.calib_error_text.clear();
            self.touch();
        }
        if calib_status == 4 && self.calib_prev_status != 4 {
            self.calib_error_text = crate::calibration::CalibrationError::from_code(self.meters.calib_error()).to_string();
        }
        self.calib_prev_status = calib_status;
        self.sync_tray_mode();
    }

    pub(super) fn update_featured(&mut self) {
        let active = self.soundpad.active_mask();
        let mut newly: Vec<usize> = Vec::new();
        for pad in 0..PAD_COUNT {
            if active[pad] && !self.sp_prev_active[pad] { newly.push(pad); }
        }
        if newly.len() == 1 { self.sp_featured = Some(newly[0]); }
        if let Some(f) = self.sp_featured {
            if !active[f] { self.sp_featured = newly.first().copied().or_else(|| active.iter().position(|&a| a)); }
        }
        self.sp_prev_active = active;
    }

    pub(super) fn tray_mode(&self) -> u8 {
        if self.config.bypass || self.config.voice_muted {
            1
        } else if self.config.radio_enabled || (self.config.pitch_enabled && self.config.pitch_semitones.abs() >= 3.0) {
            2
        } else {
            0
        }
    }

    pub(super) fn sync_tray_mode(&mut self) {
        let mode = self.tray_mode();
        if mode != self.last_tray_mode || self.config.bypass != self.last_tray_bypass {
            self.last_tray_mode = mode;
            self.last_tray_bypass = self.config.bypass;
            if let Some(tray) = &mut self.tray {
                tray.set_mode(mode);
            }
        }
    }

    pub(super) fn sync_soundpad_to_config(&mut self) {
        let snap = self.soundpad.config_snapshot();
        self.config.soundpad_pads = snap.pads;
        self.config.soundpad_master_gain_db = snap.master_gain_db;
        self.config.soundpad_pad_monitor = snap.pad_monitor;
        self.config.soundpad_stop_hotkey = snap.stop_hotkey;
    }

    pub(super) fn persist_now(&mut self) {
        self.sync_soundpad_to_config();
        let _ = save_config(&self.config);
        let _ = self.save_tx.send(self.config.clone());
        self.saved_config = self.config.clone();
        self.prev_config = self.config.clone();
        self.dirty = false;
        self.instant_save = false;
        self.last_save = Instant::now();
    }

    pub(super) fn capture_window_pos(&mut self, ctx: &egui::Context) {
        if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
            let p = [rect.min.x, rect.min.y];
            if p[0].is_finite() && p[1].is_finite() {
                self.config.window_pos = Some(p);
                self.last_window_pos = Some(p);
            }
        }
        self.config.rack_open = self.rack_open;
    }

    pub(super) fn track_window_pos(&mut self, ctx: &egui::Context) {
        if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
            let p = [rect.min.x, rect.min.y];
            if p[0].is_finite() && p[1].is_finite() && self.last_window_pos != Some(p) {
                self.last_window_pos = Some(p);
                self.window_pos_at = Some(Instant::now());
            }
        }
        if let Some(at) = self.window_pos_at {
            if at.elapsed() >= Duration::from_millis(500) {
                self.window_pos_at = None;
                if self.config.window_pos != self.last_window_pos {
                    self.config.window_pos = self.last_window_pos;
                    self.dirty = true;
                    self.instant_save = true;
                }
            }
        }
    }

    pub(super) fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.capture_window_pos(ctx);
        self.persist_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        self.tray_hidden = true;
    }

    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.tray_hidden = false;
        self.last_poll = None;
        ctx.request_repaint();
    }

    pub(super) fn handle_tray_actions(&mut self, actions: Vec<TrayAction>, ctx: &egui::Context) {
        for action in actions {
            match action {
                TrayAction::Show => {
                    self.show_window(ctx);
                }
                TrayAction::ToggleMute => {
                    self.config.voice_muted = !self.config.voice_muted;
                    self.shared.apply(&self.config);
                    self.persist_now();
                }
                TrayAction::ToggleMonitor => {
                    self.config.monitor_enabled = !self.config.monitor_enabled;
                    self.engine.set_monitor_enabled(self.config.monitor_enabled);
                    if self.config.monitor_enabled && !self.engine.mon_ok {
                        self.needs_restart = true;
                    }
                    self.shared.apply(&self.config);
                    self.persist_now();
                }
                TrayAction::StopSoundpad => {
                    self.soundpad.stop_all();
                }
                TrayAction::Exit => {
                    self.capture_window_pos(ctx);
                    self.tray = None;
                    self.persist_now();
                    self.soundpad.flush_save();
                    self.exit_requested = true;
                    self.exit_deadline = Some(Instant::now() + Duration::from_millis(200));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.sync_tray_mode();
    }

    pub(super) fn poll_tray(&mut self, ctx: &egui::Context) {
        let mut actions: Vec<TrayAction> = Vec::new();
        loop {
            match self.tray_command.swap(0, Ordering::SeqCst) {
                0 => break,
                1 => actions.push(TrayAction::Show),
                2 => actions.push(TrayAction::ToggleMute),
                3 => actions.push(TrayAction::ToggleMonitor),
                4 => actions.push(TrayAction::StopSoundpad),
                5 => actions.push(TrayAction::Exit),
                _ => {}
            }
        }
        if !actions.is_empty() {
            self.handle_tray_actions(actions, ctx);
            return;
        }
        self.sync_tray_mode();
    }

    pub(super) fn draw_resize_handles(&self, ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let thickness = 5.0f32;
        let top_inset = 112.0f32;
        let handle = |id: &str, pos: egui::Pos2, size: egui::Vec2, dir: egui::ResizeDirection, cursor: egui::CursorIcon| {
            egui::Area::new(egui::Id::NULL.with(id)).fixed_pos(pos).movable(false).show(ctx, |ui| {
                let (_r, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
                if resp.hovered() {
                    ctx.set_cursor_icon(cursor);
                }
                if resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                }
            });
        };
        handle("rsz_left", egui::pos2(rect.left(), rect.top() + top_inset), egui::vec2(thickness, (rect.height() - top_inset).max(10.0)), egui::ResizeDirection::West, egui::CursorIcon::ResizeHorizontal);
        handle("rsz_right", egui::pos2(rect.right() - thickness, rect.top() + top_inset), egui::vec2(thickness, (rect.height() - top_inset).max(10.0)), egui::ResizeDirection::East, egui::CursorIcon::ResizeHorizontal);
        handle("rsz_bottom", egui::pos2(rect.left(), rect.bottom() - thickness), egui::vec2(rect.width(), thickness), egui::ResizeDirection::South, egui::CursorIcon::ResizeVertical);
    }

    pub(super) fn header_bar(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(w, 36.0), egui::Sense::hover());
        let ctx = ui.ctx().clone();
        let drag_resp = ui.interact(rect, ui.scope_id().with("win_drag"), egui::Sense::click_and_drag());
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgba_unmultiplied(18, 20, 26, 120));
        painter.line_segment([egui::pos2(rect.left() + 10.0, rect.bottom() - 0.5), egui::pos2(rect.right() - 10.0, rect.bottom() - 0.5)], egui::Stroke::new(1.0, rgba(255, 255, 255, 12)));
        let inner = rect.shrink2(egui::vec2(10.0, 4.0));
        let width = inner.width();
        let scale = (width / 460.0).min(1.0);
        let gap = (4.0 * scale).max(6.0);
        let button_widths = [34.0 * scale, 34.0 * scale, 52.0 * scale, 34.0 * scale, 34.0 * scale];
        let buttons_total: f32 = button_widths.iter().sum();
        let selector_width = ((width - buttons_total - 5.0 * gap) * 0.5).max(0.0);
        let mut dev_changed = false;
        let mut out_was_vban = false;
        let mut mon_clicked = false;
        let mut gear_clicked = false;
        let mut rack_clicked = false;
        let mut tray_clicked = false;
        let mut close_clicked = false;
        let mon_now = self.config.monitor_enabled;
        let rack_now = self.rack_open;
        let needs_restart = self.needs_restart;
        let mut x = inner.left();
        let top_y = inner.top();
        let row_h = inner.height();
        let input_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(selector_width, row_h));
        x += selector_width + gap;
        let output_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(selector_width, row_h));
        x += selector_width + gap;
        let phones_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[0], row_h));
        x += button_widths[0] + gap;
        let gear_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[1], row_h));
        x += button_widths[1] + gap;
        let rack_btn_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[2], row_h));
        x += button_widths[2] + gap;
        let tray_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[3], row_h));
        x += button_widths[3] + gap;
        let close_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[4], row_h));
        clipped_cell(ui, input_rect, "header_input", |child| {
            child.spacing_mut().item_spacing = egui::vec2(7.0, 0.0);
            let (lrect, lr) = child.allocate_exact_size(egui::vec2(15.0, 15.0), egui::Sense::hover());
            let pulse = 0.65 + 0.35 * ((self.aurora_phase as f32) * 4.0).sin();
            let live_col = if self.engine.main_ok {
                egui::Color32::from_rgb(74, 222, 128)
            } else {
                egui::Color32::from_rgb(248, 113, 113)
            };
            let lp = child.painter();
            lp.circle_filled(lrect.center(), 6.5, with_alpha(live_col, (110.0 * pulse) as u8));
            lp.circle_filled(lrect.center(), 3.0, live_col);
            if lr.hovered() {
                let mut tip = self.status_message.clone();
                if !self.engine.last_error.is_empty() {
                    tip.push_str("\nОшибка: ");
                    tip.push_str(&self.engine.last_error);
                }
                tip.push_str(&format!("\nDSP {}% · очередь {} мс", self.meters.dsp_load_percent() as u32, self.meters.in_fill_samples() / 48));
                tip.push_str(&format!("\nRaw вход: пик {:.1} dB · RMS {:.1} dB", linear_to_db(self.meters.raw_input_peak().max(1.0e-6)), self.meters.raw_input_rms_db()));
                if self.engine.main_output_mode != "—" {
                    tip.push_str(&format!("\nВыход в Discord: {}", self.engine.main_output_mode));
                }
                let dropped = self.meters.dropped_main_blocks() + self.meters.dropped_monitor_blocks();
                if dropped > 0 {
                    tip.push_str(&format!("\nПропущено блоков: {dropped}"));
                }
                if self.needs_restart {
                    tip.push_str("\nУстройства применятся после перезапуска ядра сверху в рэке справа.");
                }
                lr.on_hover_text(tip);
            }
            let combo_w = (selector_width - 22.0).max(1.0);
            if device_combo(child, "hdr_in_dev", &mut self.config.input_device, &self.input_devices, "Микрофон", "Вход: ", combo_w) {
                dev_changed = true;
            }
        });
        clipped_cell(ui, output_rect, "header_output", |child| {
            child.spacing_mut().button_padding = egui::vec2(3.0 * scale, 2.0);
            out_was_vban = self.config.output_device.as_deref() == Some(crate::audio::VBAN_CONFIG_KEY);
            let mut out_list: Vec<String> = self.output_devices.clone();
            out_list.insert(0, crate::audio::VBAN_DISPLAY_NAME.to_string());
            let mut out_display = if self.config.output_device.as_deref() == Some(crate::audio::VBAN_CONFIG_KEY) {
                Some(crate::audio::VBAN_DISPLAY_NAME.to_string())
            } else {
                self.config.output_device.clone()
            };
            let badge_w = 36.0;
            let combo_w = (selector_width - badge_w - 6.0).max(24.0);
            let out_changed = device_combo(child, "hdr_out_dev", &mut out_display, &out_list, "VB-CABLE", "Выход: ", combo_w);
            let (badge_rect, _badge_resp) = child.allocate_exact_size(egui::vec2(badge_w, 20.0), egui::Sense::hover());
            let (badge_text, badge_fill, badge_fg): (&str, egui::Color32, egui::Color32) = if self.engine.main_output_mode.starts_with("Exclusive") {
                ("EXC", rgba(74, 222, 128, 52), egui::Color32::from_rgb(74, 222, 128))
            } else if self.engine.main_output_mode.starts_with("VBAN ->") {
                ("VBAN", rgba(56, 189, 248, 52), egui::Color32::from_rgb(56, 189, 248))
            } else if self.engine.main_output_mode == "Shared" {
                ("SHR", rgba(255, 255, 255, 16), C_MUTED)
            } else {
                ("—", rgba(255, 255, 255, 10), C_MUTED)
            };
            let bp = child.painter();
            bp.rect_filled(badge_rect, 6.0, badge_fill);
            bp.rect_stroke(badge_rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 22)), egui::StrokeKind::Inside);
            bp.text(badge_rect.center(), egui::Align2::CENTER_CENTER, badge_text, egui::FontId::monospace(10.0), badge_fg);
            if out_changed {
                if out_display.as_deref() == Some(crate::audio::VBAN_DISPLAY_NAME) {
                    self.config.output_device = Some(crate::audio::VBAN_CONFIG_KEY.to_string());
                } else {
                    self.config.output_device = out_display;
                }
                dev_changed = true;
            }
        });
        if clipped_cell(ui, phones_rect, "header_headphones", |child| {
            let (rect, resp) = child.allocate_exact_size(phones_rect.size(), egui::Sense::click());
            let painter = child.painter();
            let fill = if mon_now {
                egui::Color32::from_rgb(58, 18, 22)
            } else if resp.hovered() {
                rgba(255, 255, 255, 26)
            } else {
                rgba(255, 255, 255, 13)
            };
            painter.rect_filled(rect, 8.0, fill);
            let stroke_col = if mon_now { egui::Color32::from_rgb(229, 57, 53) } else { rgba(255, 255, 255, 30) };
            painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
            let icon_col = if mon_now { C_WHITE } else { C_SOFT };
            line_icon(&painter, rect.center(), 0, icon_col);
            resp.clone().on_hover_text("Прослушка в наушниках");
            resp.clicked()
        }) {
            mon_clicked = true;
        }
        if clipped_cell(ui, gear_rect, "header_gear", |child| {
            let (rect, resp) = child.allocate_exact_size(gear_rect.size(), egui::Sense::click());
            let painter = child.painter();
            let open_now = self.settings_open;
            let fill = if open_now {
                egui::Color32::from_rgb(58, 18, 22)
            } else if resp.hovered() {
                rgba(255, 255, 255, 26)
            } else {
                rgba(255, 255, 255, 13)
            };
            painter.rect_filled(rect, 8.0, fill);
            let stroke_col = if open_now { egui::Color32::from_rgb(229, 57, 53) } else { rgba(255, 255, 255, 30) };
            painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
            let icon_col = if open_now { C_WHITE } else { C_SOFT };
            line_icon(&painter, rect.center(), 6, icon_col);
            if !self.vbcable_available() {
                let bp = egui::pos2(rect.right() - 5.0, rect.top() + 5.0);
                painter.circle_filled(bp, 3.2, egui::Color32::from_rgb(24, 24, 30));
                painter.circle_filled(bp, 2.4, egui::Color32::from_rgb(229, 57, 53));
            }
            resp.clone().on_hover_text("Настройки");
            resp.clicked()
        }) {
            gear_clicked = true;
        }
        if clipped_cell(ui, rack_btn_rect, "header_rack", |child| {
            let clicked = glass_btn(child, "Рэк", rack_btn_rect.size(), if rack_now { 1 } else { 0 }, true)
                .on_hover_text(if rack_now { "Свернуть DSP-рэк (компактный пульт)" } else { "Раскрыть DSP-рэк справа" })
                .clicked();
            if needs_restart {
                let dp = egui::pos2(rack_btn_rect.right() - 8.0, rack_btn_rect.top() + 8.0);
                child.painter().circle_filled(dp, 3.0, C_AMBER);
            }
            clicked
        }) {
            rack_clicked = true;
        }
        if clipped_cell(ui, tray_rect, "header_tray", |child| {
            glass_btn(child, "Трей", tray_rect.size(), 0, true)
                .on_hover_text("Спрятать в системный трей")
                .clicked()
        }) {
            tray_clicked = true;
        }
        if clipped_cell(ui, close_rect, "header_close", |child| {
            let (rect, resp) = child.allocate_exact_size(close_rect.size(), egui::Sense::click());
            let painter = child.painter();
            let fill = if resp.hovered() { rgba(255, 90, 90, 60) } else { rgba(255, 255, 255, 13) };
            painter.rect_filled(rect, 8.0, fill);
            painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
            let center = rect.center();
            let half = 4.5;
            let stroke = egui::Stroke::new(1.5, C_WHITE);
            painter.line_segment(
                [egui::pos2(center.x - half, center.y - half), egui::pos2(center.x + half, center.y + half)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(center.x - half, center.y + half), egui::pos2(center.x + half, center.y - half)],
                stroke,
            );
            resp.clone().on_hover_text("Закрыть приложение");
            resp.clicked()
        }) {
            close_clicked = true;
        }
        if dev_changed {
            let out_now_vban = self.config.output_device.as_deref() == Some(crate::audio::VBAN_CONFIG_KEY);
            if out_was_vban || out_now_vban {
                self.restart_engine();
            } else {
                self.needs_restart = true;
            }
            self.touch();
        }
        if gear_clicked {
            self.settings_open = !self.settings_open;
        }
        if mon_clicked {
            self.config.monitor_enabled = !self.config.monitor_enabled;
            self.engine.set_monitor_enabled(self.config.monitor_enabled);
            if self.config.monitor_enabled && !self.engine.mon_ok {
                self.needs_restart = true;
            }
            self.touch();
        }
        if rack_clicked {
            self.rack_open = !self.rack_open;
            self.config.rack_open = self.rack_open;
            self.dirty = true;
            let sz = if self.rack_open { egui::vec2(940.0, 700.0) } else { egui::vec2(460.0, 640.0) };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(sz));
        }
        if tray_clicked {
            self.hide_to_tray(&ctx);
        }
        if close_clicked {
            self.capture_window_pos(&ctx);
            self.sync_soundpad_to_config();
            let _ = save_config(&self.config);
            self.soundpad.flush_save();
            self.exit_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.settings_open && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            self.settings_open = false;
        }
        if self.settings_open {
            let mut autostart = self.autostart_tray;
            let probe_active = self.engine.probe_active();
            let probe_done_now = self.engine.probe_done() && !probe_active;
            let probe_text = if probe_done_now {
                format!(
                    "Raw {} кадров · пустых {} · модуляция 2 Гц {:.2} дБ{}",
                    self.engine.probe_total_frames(),
                    self.engine.probe_empty_frames(),
                    self.engine.probe_modulation_db(),
                    if self.engine.probe_error() { " · ошибка записи" } else { "" }
                )
            } else {
                String::new()
            };
            let probe_label = if probe_active { "Запись raw-пробы…" } else { "Записать raw-пробу (5 сек)" };
            let mut probe_req = false;
            let mut close_req = false;
            let mut download_req = false;
            let mut refresh_req = false;
            let vbcable_ok = self.vbcable_available();
            let pop_x = (gear_rect.right() - 268.0).max(8.0);
            egui::Area::new(egui::Id::NULL.with("header_settings"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(pop_x, gear_rect.bottom() + 6.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(rgba(21, 24, 33, 252))
                        .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 15)))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(244.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                let (trect, _tr) = ui.allocate_exact_size(egui::vec2(212.0, 24.0), egui::Sense::hover());
                                ui.painter().with_clip_rect(trect).text(trect.left_center(), egui::Align2::LEFT_CENTER, "Настройки", egui::FontId::proportional(13.0), C_WHITE);
                                if glass_btn(ui, "×", egui::vec2(24.0, 24.0), 0, true).on_hover_text("Закрыть").clicked() {
                                    close_req = true;
                                }
                            });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                module_switch(ui, &mut autostart);
                                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(196.0, 21.0), egui::Sense::hover());
                                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Запускать с Windows (в трей)", egui::FontId::proportional(12.0), C_WHITE);
                            });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                let (srect, _sr) = ui.allocate_exact_size(egui::vec2(244.0, 20.0), egui::Sense::hover());
                                let p = ui.painter();
                                let dot_col = if vbcable_ok { egui::Color32::from_rgb(74, 222, 128) } else { egui::Color32::from_rgb(229, 57, 53) };
                                p.circle_filled(egui::pos2(srect.left() + 5.0, srect.center().y), 3.5, dot_col);
                                p.with_clip_rect(srect).text(egui::pos2(srect.left() + 15.0, srect.center().y), egui::Align2::LEFT_CENTER, if vbcable_ok { "VB-CABLE установлен" } else { "VB-CABLE не найден" }, egui::FontId::proportional(12.0), C_WHITE);
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                if glass_btn(ui, "Скачать", egui::vec2(84.0, 26.0), 1, true).on_hover_text("Открыть https://vb-audio.com/Cable/").clicked() {
                                    download_req = true;
                                }
                                if glass_btn(ui, "Обновить устройства", egui::vec2(152.0, 26.0), 0, true).on_hover_text("Пересканировать аудиоустройства").clicked() {
                                    refresh_req = true;
                                }
                            });
                            ui.add_space(12.0);
                            if glass_btn(ui, probe_label, egui::vec2(244.0, 30.0), 0, !probe_active).clicked() {
                                probe_req = true;
                            }
                            if probe_done_now {
                                ui.add_space(6.0);
                                let (prect, _pr) = ui.allocate_exact_size(egui::vec2(244.0, 30.0), egui::Sense::hover());
                                ui.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&probe_text, 52), egui::FontId::proportional(10.5), C_MUTED);
                            }
                            ui.add_space(10.0);
                            if glass_btn(ui, "Закрыть", egui::vec2(244.0, 26.0), 0, true).clicked() {
                                close_req = true;
                            }
                        });
                });
            if autostart != self.autostart_tray {
                if set_autostart_in_tray(autostart) {
                    self.autostart_tray = autostart;
                    self.config.start_in_tray = autostart;
                    self.touch();
                } else {
                    self.status_message = String::from("Не удалось изменить автозапуск Windows");
                }
            }
            if download_req {
                open_vbcable_download();
            }
            if refresh_req {
                self.refresh_audio_devices();
            }
            if probe_req {
                self.engine.start_probe();
            }
            if close_req {
                self.settings_open = false;
            }
        }
        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }
}
