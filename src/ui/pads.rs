use super::theme::*;
use super::*;

pub(super) fn fmt_pad_duration(secs: f32) -> String {
    let t = secs.max(0.0).round() as u32;
    format!("{}:{:02}", t / 60, t % 60)
}

pub(super) fn short_hotkey(hk: &str) -> String {
    hk.replace("ArrowDown", "\u{2193}")
        .replace("ArrowUp", "\u{2191}")
        .replace("ArrowLeft", "\u{2190}")
        .replace("ArrowRight", "\u{2192}")
        .replace("arrowdown", "\u{2193}")
        .replace("arrowup", "\u{2191}")
        .replace("arrowleft", "\u{2190}")
        .replace("arrowright", "\u{2192}")
}

impl VoiceApp {
    pub(super) fn soundpad_section(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        ui.add_space(12.0);
        let control = self.soundpad.clone();
        let selected = self.sp_selected;
        let mut select_action: Option<usize> = None;
        let mut play_action: Option<usize> = None;
        let mut stop_action: Option<usize> = None;
        let mut ctx_open: Option<(usize, egui::Pos2)> = None;
        let mut clear_action: Option<usize> = None;
        let mut open_myinst = false;
        {
            let (title_rect, _title_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 22.0), egui::Sense::hover());
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(title_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            let voices = control.total_active_voices();
            let title_text = if voices > 0 { format!("Саундпад · {voices}") } else { String::from("Саундпад") };
            let (trect, _tr) = child.allocate_exact_size(egui::vec2(128.0, 18.0), egui::Sense::hover());
            child.painter().with_clip_rect(trect).text(trect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&title_text, 22), egui::FontId::proportional(12.5), C_WHITE);
            if glass_btn(&mut child, "+ Найти мем", egui::vec2(118.0, 24.0), 0, true).on_hover_text("Поиск звуков с MyInstants").clicked() {
                open_myinst = true;
            }
            let spacer = (child.available_width() - 332.0).max(0.0);
            child.add_space(spacer);
            let mut pad_mon = control.pad_monitor();
            let pm_before = pad_mon;
            module_switch(&mut child, &mut pad_mon);
            if pad_mon != pm_before {
                control.set_pad_monitor(pad_mon);
            }
            let (mrect, mr) = child.allocate_exact_size(egui::vec2(104.0, 18.0), egui::Sense::hover());
            child.painter().with_clip_rect(mrect).text(mrect.left_center(), egui::Align2::LEFT_CENTER, "в наушниках", egui::FontId::proportional(10.5), C_MUTED);
            mr.on_hover_text("Пэды также звучат в прослушке");
            let last_err = control.last_error();
            if !last_err.is_empty() {
                if glass_btn(&mut child, "×", egui::vec2(24.0, 24.0), 0, true).on_hover_text("Сбросить ошибку саундпада").clicked() {
                    control.clear_last_error();
                }
            }
            let msg_text = if !self.sp_message.is_empty() { self.sp_message.clone() } else { last_err };
            if !msg_text.is_empty() {
                let aw = child.available_width();
                if aw > 30.0 {
                    let (erect, er) = child.allocate_exact_size(egui::vec2(aw, 18.0), egui::Sense::hover());
                    child.painter().with_clip_rect(erect).text(erect.right_center(), egui::Align2::RIGHT_CENTER, truncate_chars(&msg_text, 30), egui::FontId::proportional(10.5), C_RED);
                    if er.hovered() { er.on_hover_text(msg_text.clone()); }
                }
            }
        }

        if open_myinst {
            self.myinst_open = true;
            if self.myinst_results.is_empty() && !self.myinst_loading {
                self.launch_myinst_search();
            }
        }
        ui.add_space(6.0);
        let grid_h = ui.available_height().max(160.0);
        let (grid_rect, _grid_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), grid_h), egui::Sense::hover());
        {
            let gp = ui.painter();
            gp.rect_filled(grid_rect, 8.0, egui::Color32::from_rgb(16, 16, 20));
            gp.rect_stroke(grid_rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(37, 37, 46)), egui::StrokeKind::Inside);
            let (files_hovered, pointer_inside) = ui.ctx().input(|i| (!i.raw.hovered_files.is_empty(), i.pointer.latest_pos().map(|p| grid_rect.contains(p)).unwrap_or(false)));
            if files_hovered && pointer_inside {
                gp.rect_filled(grid_rect.shrink(1.0), 12.0, rgba(255, 255, 255, 10));
            }
        }
        let inner = grid_rect.shrink(8.0);
        let gap = 8.0f32;
        let tile_w = ((inner.width() - 3.0 * gap) / 4.0).max(40.0);
        let tile_h = (((inner.height() - 3.0 * gap) / 4.0)).clamp(26.0, 120.0);
        for idx in 0..PAD_COUNT {
            let row = idx / 4;
            let col = idx % 4;
            let trect = egui::Rect::from_min_size(
                egui::pos2(inner.left() + (col as f32) * (tile_w + gap), inner.top() + (row as f32) * (tile_h + gap)),
                egui::vec2(tile_w, tile_h),
            );
            self.sp_pad_rects[idx] = Some(trect);
            let snap = control.pad_snapshot(idx);
            let is_selected = idx == selected;
            let pointer_hover = ui.ctx().input(|i| i.pointer.latest_pos().map(|p| trect.contains(p)).unwrap_or(false));
            let clear_rect = egui::Rect::from_min_size(egui::pos2(trect.right() - 25.0, trect.top() + 4.0), egui::vec2(20.0, 20.0));
            let tile_resp = ui.interact(trect, ui.scope_id().with(("desk_tile", idx)), egui::Sense::click());
            let mut clear_clicked = false;
            let mut clear_hovered = false;
            if pointer_hover && snap.path.is_some() {
                let cresp = ui.interact(clear_rect, ui.scope_id().with(("pad_clear", idx)), egui::Sense::click());
                clear_clicked = cresp.clicked();
                clear_hovered = cresp.hovered();
                if clear_clicked {
                    clear_action = Some(idx);
                }
            }
            if clear_clicked {
            } else if tile_resp.secondary_clicked() {
                select_action = Some(idx);
                ctx_open = Some((idx, egui::pos2(trect.left(), trect.bottom() + 6.0)));
            } else if tile_resp.clicked() {
                select_action = Some(idx);
                if snap.playing {
                    stop_action = Some(idx);
                } else if matches!(snap.status, PadStatus::Ready) {
                    play_action = Some(idx);
                }
            }
            let accent = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
            let has_color = snap.color != [0, 0, 0];
            let is_empty_pad = snap.path.is_none() && matches!(snap.status, PadStatus::Empty);
            let painter = ui.painter();
            if is_empty_pad {
                painter.rect_filled(trect, 6.0, rgba(255, 255, 255, 5));
                painter.rect_stroke(trect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 12)), egui::StrokeKind::Inside);
            } else {
                if snap.playing {
                    let bloom_col = if has_color { accent } else { egui::Color32::from_rgb(255, 59, 48) };
                    painter.rect_filled(trect.expand(6.0), 12.0, with_alpha(bloom_col, 14));
                    painter.rect_filled(trect.expand(3.0), 10.0, with_alpha(bloom_col, 26));
                }
                painter.rect_filled(trect, 6.0, egui::Color32::from_rgb(24, 24, 32));
                {
                    let t = self.aurora_phase as f32;
                    let playing = snap.playing;
                    let amp: f32 = if playing { 0.16 } else { 0.07 };
                    let base_alpha: u8 = if playing { 242 } else if tile_resp.hovered() { 218 } else if is_selected { 206 } else { 188 };
                    let dark = if has_color { mixc(accent, egui::Color32::BLACK, 0.62) } else { egui::Color32::from_rgb(24, 24, 32) };
                    let mid = if has_color { mixc(accent, egui::Color32::BLACK, 0.28) } else { egui::Color32::from_rgb(61, 17, 22) };
                    let bright = if has_color { accent } else { egui::Color32::from_rgb(229, 57, 53) };
                    let rad = 6.0f32;
                    let n = 6usize;
                    let mut mesh = egui::epaint::Mesh::default();
                    mesh.vertices.reserve(n * n);
                    for iy in 0..n {
                        for ix in 0..n {
                            let u = (ix as f32) / ((n - 1) as f32);
                            let v = (iy as f32) / ((n - 1) as f32);
                            let wu = u + amp * (v * 6.283 + t * 0.6).sin();
                            let wv = v + amp * (u * 6.283 - t * 0.5).cos();
                            let flow = 0.5 + 0.5 * (wu * 7.0 + 1.6 * (wv * 5.0 + t * 0.4).sin()).sin();
                            let mut col = mixc(dark, mid, flow);
                            if playing {
                                col = mixc(col, bright, 0.18 + 0.42 * flow);
                            }
                            col = mixc(col, egui::Color32::from_rgb(24, 24, 32), (1.0 - v) * 0.22);
                            let x = trect.left() + u * trect.width();
                            let y = trect.top() + v * trect.height();
                            let cx = x.clamp(trect.left() + rad, trect.right() - rad);
                            let cyv = y.clamp(trect.top() + rad, trect.bottom() - rad);
                            let dx = x - cx;
                            let dy = y - cyv;
                            let d = (dx * dx + dy * dy).sqrt();
                            let pos = if d > rad && d > 0.001 {
                                egui::pos2(cx + dx / d * rad, cyv + dy / d * rad)
                            } else {
                                egui::pos2(x, y)
                            };
                            mesh.vertices.push(egui::epaint::Vertex { pos, uv: egui::Pos2::ZERO, color: with_alpha(col, base_alpha) });
                        }
                    }
                    mesh.indices.reserve((n - 1) * (n - 1) * 6);
                    for iy in 0..n - 1 {
                        for ix in 0..n - 1 {
                            let a = (iy * n + ix) as u32;
                            let b = a + 1;
                            let c = a + (n as u32);
                            let d = c + 1;
                            mesh.indices.extend_from_slice(&[a, b, c, b, d, c]);
                        }
                    }
                    painter.add(egui::Shape::Mesh(mesh.into()));
                }
                painter.line_segment([egui::pos2(trect.left() + 8.0, trect.top() + 0.5), egui::pos2(trect.right() - 8.0, trect.top() + 0.5)], egui::Stroke::new(1.0, rgba(255, 255, 255, 14)));
                let frame_col = if snap.playing {
                    if has_color { with_alpha(accent, 220) } else { egui::Color32::from_rgb(229, 57, 53) }
                } else if is_selected {
                    rgba(255, 255, 255, 170)
                } else if has_color {
                    with_alpha(accent, 150)
                } else {
                    rgba(255, 255, 255, 16)
                };
                if snap.playing {
                    painter.rect_stroke(trect.shrink(1.0), 5.0, egui::Stroke::new(3.0, with_alpha(frame_col, 60)), egui::StrokeKind::Inside);
                }
                painter.rect_stroke(trect, 6.0, egui::Stroke::new(1.0, frame_col), egui::StrokeKind::Inside);
            }
            let num_rect = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.top() + 4.0), egui::vec2(24.0, 14.0));
            let num_col = if is_empty_pad { rgba(255, 255, 255, 110) } else { rgba(255, 255, 255, 180) };
            painter.with_clip_rect(num_rect).text(num_rect.left_center(), egui::Align2::LEFT_CENTER, format!("{}", snap.index + 1), egui::FontId::monospace(10.5), num_col);
            let hk_opt = control.pad_hotkey(HotkeyTarget::Pad(idx));
            if !(pointer_hover && snap.path.is_some()) {
                let mut badge_text = String::new();
                if snap.choke_group > 0 {
                    badge_text.push_str(&format!("G{}", snap.choke_group));
                }
                if let Some(hk) = &hk_opt {
                    if !badge_text.is_empty() {
                        badge_text.push_str(" \u{00b7} ");
                    }
                    badge_text.push_str(&short_hotkey(hk));
                }
                if !badge_text.is_empty() {
                    let max_w = (tile_w * 0.62).max(24.0);
                    let bw2 = ((badge_text.chars().count() as f32) * 6.0 + 10.0).clamp(18.0, max_w);
                    let badge = egui::Rect::from_min_size(egui::pos2(trect.right() - 8.0 - bw2, trect.top() + 4.0), egui::vec2(bw2, 14.0));
                    painter.rect_filled(badge, 7.0, rgba(10, 12, 18, 105));
                    let fit = (((bw2 - 8.0) / 6.0) as usize).max(1);
                    painter.with_clip_rect(badge.shrink(2.0)).text(badge.center(), egui::Align2::CENTER_CENTER, truncate_chars(&badge_text, fit), egui::FontId::monospace(9.0), C_SOFT);
                }
            }
            let center_y = trect.center().y;
            let center_rect = egui::Rect::from_min_max(egui::pos2(trect.left() + 8.0, center_y - 8.0), egui::pos2(trect.right() - 8.0, center_y + 8.0));
            if is_empty_pad {
                let cp = painter.with_clip_rect(center_rect);
                cp.text(center_rect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(20.0), rgba(255, 255, 255, 36));
            } else {
                let name_text = if snap.icon.is_empty() { snap.name.clone() } else { format!("{} {}", snap.icon, snap.name) };
                let name_col = if snap.playing || is_selected { egui::Color32::WHITE } else { C_TEXT };
                let cp = painter.with_clip_rect(center_rect);
                cp.text(center_rect.center(), egui::Align2::CENTER_CENTER, truncate_chars(&name_text, ((center_rect.width() / 6.4) as usize).max(4)), egui::FontId::proportional(12.0), name_col);
                if tile_h >= 56.0 {
                    let status_opt: Option<(String, egui::Color32)> = match &snap.status {
                        PadStatus::Loading => Some((String::from("Загрузка…"), C_AMBER)),
                        PadStatus::Failed(msg) => Some((truncate_chars(msg, 18), C_RED)),
                        _ => None,
                    };
                    if let Some((status_text, status_color)) = status_opt {
                        let srect = egui::Rect::from_min_size(egui::pos2(trect.right() - 96.0, trect.bottom() - 17.0), egui::vec2(88.0, 12.0));
                        painter.with_clip_rect(srect).text(srect.right_center(), egui::Align2::RIGHT_CENTER, status_text, egui::FontId::proportional(9.5), status_color);
                    }
                }
            }
            if let Some(secs) = snap.clip_seconds {
                let drect = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.bottom() - 17.0), egui::vec2(42.0, 12.0));
                painter.with_clip_rect(drect).text(drect.left_center(), egui::Align2::LEFT_CENTER, fmt_pad_duration(secs), egui::FontId::monospace(9.5), egui::Color32::from_rgb(212, 212, 222));
            }
            if snap.playing || snap.progress > 0.0 {
                let bar = egui::Rect::from_min_size(egui::pos2(trect.left() + 7.0, trect.bottom() - 3.0), egui::vec2((tile_w - 14.0).max(10.0), 3.0));
                painter.rect_filled(bar, 1.5, rgba(255, 255, 255, 22));
                let fw = bar.width() * snap.progress.clamp(0.0, 1.0);
                if fw > 2.0 {
                    let bar_col = if has_color { mixc(accent, egui::Color32::WHITE, 0.35) } else { egui::Color32::from_rgb(255, 59, 48) };
                    painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(fw, 3.0)), 1.5, bar_col);
                }
            }
            if pointer_hover && snap.path.is_some() {
                let cfill = if clear_hovered { rgba(248, 113, 113, 220) } else { rgba(10, 12, 18, 150) };
                painter.rect_filled(clear_rect, 6.0, cfill);
                painter.rect_stroke(clear_rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
                painter.text(clear_rect.center(), egui::Align2::CENTER_CENTER, "\u{00d7}", egui::FontId::proportional(13.0), egui::Color32::WHITE);
            }
            if tile_resp.hovered() && !clear_clicked {
                let path_text = snap.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| String::from("файл не назначен"));
                let status_full = match &snap.status {
                    PadStatus::Empty => String::from("Пустой"),
                    PadStatus::Loading => String::from("Загрузка…"),
                    PadStatus::Ready => String::from("Готово"),
                    PadStatus::Failed(msg) => msg.clone(),
                };
                tile_resp.on_hover_text(format!("Пэд {} · {}\n{}\nХоткей: {}\n{}\nКлик — играть/стоп · ПКМ — настройки", idx + 1, snap.name, status_full, snap.hotkey.clone().unwrap_or_else(|| String::from("нет")), path_text));
            }
        }
        if let Some(idx) = clear_action {
            if let Err(e) = control.clear_pad(idx) {
                self.sp_message = e;
            }
        }
        if let Some(idx) = select_action {
            self.select_sp_pad(idx);
        }
        if let Some(idx) = stop_action {
            control.stop_pad(idx);
        }
        if let Some(idx) = play_action {
            if let Err(e) = control.play(idx) {
                self.sp_message = e;
            }
        }
        if let Some((idx, pos)) = ctx_open {
            self.sp_ctx_pad = Some(idx);
            self.sp_ctx_pos = pos;
        }
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) && self.sp_ctx_pad.is_some() {
            self.sp_ctx_pad = None;
        }
        if let Some(pad_idx) = self.sp_ctx_pad {
            let snap = control.pad_snapshot(pad_idx);
            let mut set_name: Option<String> = None;
            let mut set_icon: Option<String> = None;
            let mut set_gain: Option<f32> = None;
            let mut set_mode: Option<PlayMode> = None;
            let mut set_choke: Option<u8> = None;
            let mut set_color: Option<[u8; 3]> = None;
            let mut capture_req = false;
            let mut clear_hk_req = false;
            let mut pick_req = false;
            let mut clear_req = false;
            let mut play_toggle_req = false;
            let mut close_req = false;
            let mut reset_req = false;
            let win_rect = ui.max_rect();
            let mx = self.sp_ctx_pos.x.min(win_rect.right() - 256.0).max(8.0);
            let my = self.sp_ctx_pos.y.min(win_rect.bottom() - 384.0).max(44.0);
            egui::Area::new(egui::Id::NULL.with("pad_ctx"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(mx, my))
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(rgba(24, 24, 28, 252))
                        .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 20)))
                        .corner_radius(12.0)
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(224.0);
                            ui.label(egui::RichText::new(format!("Пэд {} — настройки", pad_idx + 1)).size(12.5).strong().color(C_WHITE));
                            if let Some(rate) = snap.source_rate {
                                let ch = snap.source_channels.map(|c| format!(" · {c} ch")).unwrap_or_default();
                                ui.label(egui::RichText::new(format!("{rate} Hz{ch} · голосов: {}", snap.active_voices)).size(10.5).color(C_MUTED));
                            }
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("Название").size(10.5).color(C_MUTED));
                            let nresp = ui.add(egui::TextEdit::singleline(&mut self.sp_name).hint_text("Название пэда").desired_width(224.0));
                            if nresp.lost_focus() {
                                set_name = Some(self.sp_name.clone());
                            }
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Иконка").size(10.5).color(C_MUTED));
                            let iresp = ui.add(egui::TextEdit::singleline(&mut self.sp_icon).hint_text("Символ").desired_width(90.0));
                            if iresp.lost_focus() {
                                set_icon = Some(self.sp_icon.clone());
                            }
                            ui.add_space(4.0);
                            let mut g = snap.gain_db;
                            if neon_slider(ui, "sp_ctx_gain", &mut g, -30.0..=18.0, 0.0, "Громкость", "dB", 224.0, 38.0) {
                                set_gain = Some(g);
                            }
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                if glass_btn(ui, "Restart", egui::vec2(102.0, 26.0), if snap.mode == PlayMode::Restart { 1 } else { 0 }, true).clicked() {
                                    set_mode = Some(PlayMode::Restart);
                                }
                                if glass_btn(ui, "Overlay", egui::vec2(102.0, 26.0), if snap.mode == PlayMode::Overlay { 1 } else { 0 }, true).clicked() {
                                    set_mode = Some(PlayMode::Overlay);
                                }
                            });
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(format!("Группа: {}", if snap.choke_group == 0 { String::from("Нет") } else { snap.choke_group.to_string() })).size(10.5).color(C_MUTED));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                                for g in [0u8, 1, 2, 3, 4] {
                                    let label = if g == 0 { String::from("Нет") } else { g.to_string() };
                                    let w = if g == 0 { 52.0 } else { 34.0 };
                                    if glass_btn(ui, &label, egui::vec2(w, 24.0), if snap.choke_group == g { 1 } else { 0 }, true).clicked() {
                                        set_choke = Some(g);
                                    }
                                }
                            });
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("Цвет").size(10.5).color(C_MUTED));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                                for col in [[56u8, 189u8, 248u8], [167, 139, 250], [52, 211, 153], [251, 191, 36], [244, 114, 182], [148, 163, 184]] {
                                    let (crect, cresp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                                    let cc = egui::Color32::from_rgb(col[0], col[1], col[2]);
                                    ui.painter().circle_filled(crect.center(), 8.0, cc);
                                    if snap.color == col {
                                        ui.painter().circle_stroke(crect.center(), 8.0, egui::Stroke::new(1.5, egui::Color32::WHITE));
                                    }
                                    if cresp.clicked() {
                                        set_color = Some(col);
                                    }
                                }
                            });
                            ui.add_space(8.0);
                            if self.sp_capture == Some(HotkeyTarget::Pad(pad_idx)) {
                                ui.label(egui::RichText::new("Нажмите комбинацию (Esc — отмена)…").size(11.0).color(C_AMBER));
                            } else {
                                let hk_text = snap.hotkey.clone().unwrap_or_else(|| String::from("нет"));
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    let (hrect, _hr) = ui.allocate_exact_size(egui::vec2(104.0, 20.0), egui::Sense::hover());
                                    ui.painter().with_clip_rect(hrect).text(hrect.left_center(), egui::Align2::LEFT_CENTER, format!("Хоткей: {hk_text}"), egui::FontId::monospace(10.5), C_MUTED);
                                    if glass_btn(ui, "Захват", egui::vec2(66.0, 24.0), 0, true).clicked() {
                                        capture_req = true;
                                    }
                                    if glass_btn(ui, "Сброс", egui::vec2(58.0, 24.0), 0, true).clicked() {
                                        clear_hk_req = true;
                                    }
                                });
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                if glass_btn(ui, "Файл…", egui::vec2(66.0, 26.0), 0, true).clicked() {
                                    pick_req = true;
                                }
                                if glass_btn(ui, if snap.playing { "Стоп" } else { "Играть" }, egui::vec2(76.0, 26.0), 1, true).clicked() {
                                    play_toggle_req = true;
                                }
                                if glass_btn(ui, "Очистить", egui::vec2(80.0, 26.0), 2, true).clicked() {
                                    clear_req = true;
                                }
                            });
                            ui.add_space(8.0);
                            if glass_btn(ui, "Сбросить на стандартные", egui::vec2(224.0, 26.0), 0, true).clicked() {
                                reset_req = true;
                            }
                            ui.add_space(6.0);
                            if glass_btn(ui, "Закрыть", egui::vec2(224.0, 26.0), 0, true).clicked() {
                                close_req = true;
                            }
                        });
                });
            if let Some(v) = set_name {
                if let Err(e) = control.set_pad_name(pad_idx, &v) {
                    self.sp_message = e;
                }
            }
            if let Some(v) = set_icon {
                if let Err(e) = control.set_pad_icon(pad_idx, &v) {
                    self.sp_message = e;
                }
            }
            if let Some(g) = set_gain {
                if let Err(e) = control.set_pad_gain_db(pad_idx, g) {
                    self.sp_message = e;
                }
            }
            if let Some(m) = set_mode {
                if let Err(e) = control.set_pad_mode(pad_idx, m) {
                    self.sp_message = e;
                }
            }
            if let Some(g) = set_choke {
                if let Err(e) = control.set_pad_choke_group(pad_idx, g) {
                    self.sp_message = e;
                }
            }
            if let Some(c) = set_color {
                if let Err(e) = control.set_pad_color(pad_idx, c) {
                    self.sp_message = e;
                }
            }
            if capture_req {
                self.sp_capture = Some(HotkeyTarget::Pad(pad_idx));
            }
            if clear_hk_req {
                if let Err(e) = control.set_hotkey(HotkeyTarget::Pad(pad_idx), None) {
                    self.sp_message = e;
                }
            }
            if pick_req {
                if let Err(e) = control.pick_and_import(pad_idx) {
                    self.sp_message = e;
                }
            }
            if play_toggle_req {
                if snap.playing {
                    control.stop_pad(pad_idx);
                } else if let Err(e) = control.play(pad_idx) {
                    self.sp_message = e;
                }
            }
            if reset_req {
                control.reset_builtins();
                self.sp_ctx_pad = None;
            }
            if clear_req {
                if let Err(e) = control.clear_pad(pad_idx) {
                    self.sp_message = e;
                }
                self.sp_ctx_pad = None;
            }
            if close_req {
                self.sp_ctx_pad = None;
            }
        }
    }

}
