pub(super) const C_TEXT: egui::Color32 = egui::Color32::from_rgb(233, 234, 240);
pub(super) const C_SOFT: egui::Color32 = egui::Color32::from_rgb(199, 201, 210);
pub(super) const C_MUTED: egui::Color32 = egui::Color32::from_rgb(138, 140, 150);
pub(super) const C_WHITE: egui::Color32 = egui::Color32::from_rgb(242, 242, 245);
pub(super) const C_CYAN: egui::Color32 = egui::Color32::from_rgb(56, 189, 248);
pub(super) const C_INDIGO: egui::Color32 = egui::Color32::from_rgb(99, 102, 241);
pub(super) const C_INDIGO_L: egui::Color32 = egui::Color32::from_rgb(167, 155, 250);
pub(super) const C_PINK: egui::Color32 = egui::Color32::from_rgb(236, 72, 153);
pub(super) const C_MINT: egui::Color32 = egui::Color32::from_rgb(16, 185, 129);
pub(super) const C_AMBER: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
pub(super) const C_RED: egui::Color32 = egui::Color32::from_rgb(248, 113, 113);
pub(super) const C_PITCH: egui::Color32 = egui::Color32::from_rgb(167, 139, 250);

pub(super) fn rgba(r: u8, g: u8, b: u8, a: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub(super) fn with_alpha(c: egui::Color32, a: u8) -> egui::Color32 {
    rgba(c.r(), c.g(), c.b(), a)
}

pub(super) fn mixc(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from_rgb(
        (f32::from(a.r()) + (f32::from(b.r()) - f32::from(a.r())) * t) as u8,
        (f32::from(a.g()) + (f32::from(b.g()) - f32::from(a.g())) * t) as u8,
        (f32::from(a.b()) + (f32::from(b.b()) - f32::from(a.b())) * t) as u8,
    )
}


pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('\u{2026}');
    out
}

pub(super) fn slider_value_text(value: f32, span: f32, suffix: &str) -> String {
    let dec: usize = if span > 1000.0 { 0 } else { 1 };
    let suffix = suffix.trim();
    let suffix = if suffix == "dB" { "дБ" } else { suffix };
    if suffix.is_empty() {
        format!("{value:.prec$}", prec = dec)
    } else {
        format!("{value:.prec$} {suffix}", prec = dec)
    }
}

pub(super) fn c_card() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(16, 16, 20, 208)
}
pub(super) const C_ACCENT: egui::Color32 = egui::Color32::from_rgb(229, 57, 53);

pub(super) fn rounded_gradient(painter: &egui::Painter, rect: egui::Rect, radius: f32, c1: egui::Color32, c2: egui::Color32) {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5).max(0.0);
    let color_at = |x: f32| -> egui::Color32 {
        let t = ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        mixc(c1, c2, t)
    };
    let center = rect.center();
    let mut mesh = egui::epaint::Mesh::default();
    mesh.vertices.push(egui::epaint::Vertex { pos: center, uv: egui::Pos2::ZERO, color: color_at(center.x) });
    let corners: [(egui::Pos2, f32); 4] = [
        (egui::pos2(rect.right() - r, rect.top() + r), -std::f32::consts::FRAC_PI_2),
        (egui::pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (egui::pos2(rect.left() + r, rect.bottom() - r), std::f32::consts::FRAC_PI_2),
        (egui::pos2(rect.left() + r, rect.top() + r), std::f32::consts::PI),
    ];
    for (cc, start) in corners {
        for k in 0..4 {
            let a = start + (k as f32 / 4.0) * (std::f32::consts::FRAC_PI_2);
            let p = egui::pos2(cc.x + a.cos() * r, cc.y + a.sin() * r);
            mesh.vertices.push(egui::epaint::Vertex { pos: p, uv: egui::Pos2::ZERO, color: color_at(p.x) });
        }
    }
    let n = mesh.vertices.len() as u32;
    for i in 1..n {
        let nxt = if i + 1 < n { i + 1 } else { 1 };
        mesh.indices.extend_from_slice(&[0, i, nxt]);
    }
    painter.add(egui::Shape::Mesh(mesh.into()));
}

pub(super) fn studio_track(painter: &egui::Painter, track: egui::Rect, frac: f32, center_frac: Option<f32>, state: u8) {
    painter.rect_filled(track, 2.5, egui::Color32::from_rgba_unmultiplied(10, 10, 14, 210));
    painter.rect_stroke(track, 2.5, egui::Stroke::new(1.0, rgba(255, 255, 255, 28)), egui::StrokeKind::Inside);
    let thumb_x = track.left() + track.width() * frac.clamp(0.0, 1.0);
    let (fill_left, fill_right) = if let Some(cf) = center_frac {
        let cx = track.left() + track.width() * cf.clamp(0.0, 1.0);
        (cx.min(thumb_x), cx.max(thumb_x))
    } else {
        (track.left(), thumb_x)
    };
    let fw = fill_right - fill_left;
    if fw > 1.0 {
        let glow_rect = egui::Rect::from_min_max(egui::pos2(fill_left, track.top() - 1.5), egui::pos2(fill_right, track.bottom() + 1.5));
        painter.rect_filled(glow_rect, 3.0, rgba(255, 59, 48, 38));
        let fill_rect = egui::Rect::from_min_max(egui::pos2(fill_left, track.top()), egui::pos2(fill_right, track.bottom()));
        rounded_gradient(painter, fill_rect, 2.5, egui::Color32::from_rgb(94, 17, 21), egui::Color32::from_rgb(255, 59, 48));
    }
    let half_w = 5.0f32;
    let hx = thumb_x.clamp(track.left() + half_w, track.right() - half_w);
    let cy = track.center().y;
    let center = egui::pos2(hx, cy);
    if state >= 2 {
        painter.circle_filled(center, 12.0, with_alpha(C_ACCENT, 80));
    } else if state == 1 {
        painter.circle_filled(center, 11.0, with_alpha(C_ACCENT, 55));
    }
    let shadow = egui::Rect::from_center_size(egui::pos2(hx, cy + 1.0), egui::vec2(10.0, 16.0));
    painter.rect_filled(shadow, 3.0, rgba(0, 0, 0, 90));
    let thumb = egui::Rect::from_center_size(center, egui::vec2(10.0, 16.0));
    painter.rect_filled(thumb, 3.0, egui::Color32::from_rgb(212, 212, 220));
    let top_rect = egui::Rect::from_min_max(thumb.min, egui::pos2(thumb.right(), thumb.top() + thumb.height() * 0.55));
    painter.with_clip_rect(top_rect).rect_filled(top_rect, 3.0, egui::Color32::from_rgb(245, 245, 247));
    painter.rect_stroke(thumb, 3.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(10, 10, 13)), egui::StrokeKind::Inside);
    painter.line_segment([egui::pos2(hx, cy - 5.0), egui::pos2(hx, cy + 5.0)], egui::Stroke::new(1.0, egui::Color32::from_rgb(24, 24, 29)));
}

pub(super) fn inline_slider(ui: &mut egui::Ui, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32) -> bool {
    let mut changed = false;
    let w = width.max(120.0);
    let row_h = slot_h.max(24.0);
    ui.push_id(id, |ui| {
        let (region, _resp) = ui.allocate_exact_size(egui::vec2(w, row_h), egui::Sense::hover());
        let painter = ui.painter();
        let cy = region.center().y;
        let min = *range.start();
        let max = *range.end();
        let span = (max - min).max(0.001);
        let label_w = 86.0f32;
        let value_w = 74.0f32;
        let clip = painter.with_clip_rect(region);
        let label_rect = egui::Rect::from_min_max(region.min, egui::pos2(region.left() + label_w, region.bottom()));
        clip.with_clip_rect(label_rect).text(egui::pos2(region.left(), cy), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_SOFT);
        let text = slider_value_text(*value, span, suffix);
        let value_rect = egui::Rect::from_min_max(egui::pos2(region.right() - value_w, region.top()), region.max);
        clip.with_clip_rect(value_rect).text(egui::pos2(region.right(), cy), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
        let track = egui::Rect::from_min_size(egui::pos2(region.left() + label_w + 8.0, cy - 2.5), egui::vec2((w - label_w - value_w - 16.0).max(20.0), 5.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left() + label_w, region.top()), egui::pos2(region.right() - value_w, region.bottom()));
        let resp = ui.interact(hit, ui.scope_id().with("nf_hit_inline"), egui::Sense::click_and_drag());
        if resp.clicked() {
            resp.request_focus();
        }
        if resp.double_clicked() {
            if *value != default {
                *value = default;
                changed = true;
            }
        } else if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let frac = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
                let raw_v = min + frac * span;
                let fine = ui.ctx().input(|i| i.modifiers.shift);
                let new_v = if fine { (*value + (raw_v - *value) * 0.2).clamp(min, max) } else { raw_v };
                if new_v != *value {
                    *value = new_v;
                    changed = true;
                }
            }
        }
        if resp.has_focus() {
            let (left, right, home, end_key, page_down, page_up, fine_key) = ui.ctx().input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::Home),
                    i.key_pressed(egui::Key::End),
                    i.key_pressed(egui::Key::PageDown),
                    i.key_pressed(egui::Key::PageUp),
                    i.modifiers.shift,
                )
            });
            let step = span * if fine_key { 0.001 } else { 0.01 };
            let mut new_v = *value;
            if left { new_v -= step; }
            if right { new_v += step; }
            if page_down { new_v -= span * 0.1; }
            if page_up { new_v += span * 0.1; }
            if home { new_v = min; }
            if end_key { new_v = max; }
            new_v = new_v.clamp(min, max);
            if new_v != *value {
                *value = new_v;
                changed = true;
            }
        }
        if resp.hovered() && ui.ctx().input(|i| i.modifiers.ctrl) {
            let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
            if scroll_y.abs() > 0.001 {
                let dir = if scroll_y < 0.0 { 1.0 } else { -1.0 };
                let fine_step = if ui.ctx().input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
                let new_v = (*value + dir * fine_step * span * 0.02).clamp(min, max);
                if new_v != *value {
                    *value = new_v;
                    changed = true;
                }
                ui.ctx().input_mut(|i| { i.smooth_scroll_delta = egui::Vec2::ZERO; i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. })); });
            }
        }
        let frac = ((*value - min) / span).clamp(0.0, 1.0);
        let center_frac = if min < 0.0 && max > 0.0 && default == 0.0 {
            Some(((0.0 - min) / span).clamp(0.0, 1.0))
        } else {
            None
        };
        let painter = ui.painter();
        let thumb_state: u8 = if resp.dragged() { 2 } else if resp.hovered() || resp.has_focus() { 1 } else { 0 };
        studio_track(&painter, track, frac, center_frac, thumb_state);
    });
    changed
}

pub(super) fn neon_slider(ui: &mut egui::Ui, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32) -> bool {
    let mut changed = false;
    let w = width.max(60.0);
    let slot = slot_h.max(30.0);
    ui.push_id(id, |ui| {
        let (region, _resp) = ui.allocate_exact_size(egui::vec2(w, slot), egui::Sense::hover());
        let painter = ui.painter();
        let clip = painter.with_clip_rect(region);
        clip.text(egui::pos2(region.left(), region.top() + 7.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_SOFT);
        let min = *range.start();
        let max = *range.end();
        let span = (max - min).max(0.001);
        let text = slider_value_text(*value, span, suffix);
        clip.text(egui::pos2(region.right(), region.top() + 7.0), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
        let track = egui::Rect::from_min_size(egui::pos2(region.left(), region.top() + 19.0), egui::vec2(w, 5.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left(), region.top() + 13.0), egui::pos2(region.right(), region.top() + slot.min(38.0)));
        let resp = ui.interact(hit, ui.scope_id().with("nf_hit"), egui::Sense::click_and_drag());
        if resp.clicked() {
            resp.request_focus();
        }
        if resp.double_clicked() {
            if *value != default {
                *value = default;
                changed = true;
            }
        } else if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let frac = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
                let raw_v = min + frac * span;
                let fine = ui.ctx().input(|i| i.modifiers.shift);
                let new_v = if fine { (*value + (raw_v - *value) * 0.2).clamp(min, max) } else { raw_v };
                if new_v != *value {
                    *value = new_v;
                    changed = true;
                }
            }
        }
        if resp.has_focus() {
            let (left, right, home, end_key, page_down, page_up, fine_key) = ui.ctx().input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::Home),
                    i.key_pressed(egui::Key::End),
                    i.key_pressed(egui::Key::PageDown),
                    i.key_pressed(egui::Key::PageUp),
                    i.modifiers.shift,
                )
            });
            let step = span * if fine_key { 0.001 } else { 0.01 };
            let mut new_v = *value;
            if left { new_v -= step; }
            if right { new_v += step; }
            if page_down { new_v -= span * 0.1; }
            if page_up { new_v += span * 0.1; }
            if home { new_v = min; }
            if end_key { new_v = max; }
            new_v = new_v.clamp(min, max);
            if new_v != *value {
                *value = new_v;
                changed = true;
            }
        }
        if resp.hovered() && ui.ctx().input(|i| i.modifiers.ctrl) {
            let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
            if scroll_y.abs() > 0.001 {
                let dir = if scroll_y < 0.0 { 1.0 } else { -1.0 };
                let fine_step = if ui.ctx().input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
                let new_v = (*value + dir * fine_step * span * 0.02).clamp(min, max);
                if new_v != *value {
                    *value = new_v;
                    changed = true;
                }
                ui.ctx().input_mut(|i| { i.smooth_scroll_delta = egui::Vec2::ZERO; i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. })); });
            }
        }
        let frac = ((*value - min) / span).clamp(0.0, 1.0);
        let center_frac = if min < 0.0 && max > 0.0 && default == 0.0 {
            Some(((0.0 - min) / span).clamp(0.0, 1.0))
        } else {
            None
        };
        let painter = ui.painter();
        let thumb_state: u8 = if resp.dragged() { 2 } else if resp.hovered() || resp.has_focus() { 1 } else { 0 };
        studio_track(&painter, track, frac, center_frac, thumb_state);
    });
    changed
}

pub(super) fn high_pass_slider(ui: &mut egui::Ui, value: &mut f32, width: f32, slot_h: f32) -> bool {
    let mut changed = false;
    let w = width.max(60.0);
    let slot = slot_h.max(30.0);
    let min_hz = 20.0f32;
    let max_hz = 500.0f32;
    let log_span = (max_hz / min_hz).ln();
    ui.push_id(("high_pass_frequency", "cleanup_input_hpf"), |ui| {
        let (region, _resp) = ui.allocate_exact_size(egui::vec2(w, slot), egui::Sense::hover());
        let painter = ui.painter();
        let clip = painter.with_clip_rect(region);
        clip.text(egui::pos2(region.left(), region.top() + 7.0), egui::Align2::LEFT_CENTER, "High-Pass", egui::FontId::proportional(12.0), C_SOFT);
        let text = format!("{value:.0} Hz");
        clip.text(egui::pos2(region.right(), region.top() + 7.0), egui::Align2::RIGHT_CENTER, &text, egui::FontId::proportional(12.0), C_WHITE);
        let track = egui::Rect::from_min_size(egui::pos2(region.left(), region.top() + 19.0), egui::vec2(w, 5.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left(), region.top() + 13.0), egui::pos2(region.right(), region.top() + slot.min(38.0)));
        let slider_id = ui.make_persistent_id(("high_pass_frequency", "cleanup_input_hpf"));
        let resp = ui.interact(hit, slider_id, egui::Sense::click_and_drag());
        if resp.double_clicked() {
            if *value != 80.0 {
                *value = 80.0;
                changed = true;
            }
        } else if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let frac = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
                let new_v = (min_hz * (max_hz / min_hz).powf(frac)).clamp(min_hz, max_hz);
                if new_v != *value {
                    *value = new_v;
                    changed = true;
                }
            }
        }
        if resp.hovered() && ui.ctx().input(|i| i.modifiers.ctrl) {
            let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
            if scroll_y.abs() > 0.001 {
                let dir = if scroll_y < 0.0 { 1.0 } else { -1.0 };
                let new_v = (*value * 1.07f32.powf(dir)).clamp(min_hz, max_hz);
                if new_v != *value {
                    *value = new_v;
                    changed = true;
                }
                ui.ctx().input_mut(|i| {
                    i.smooth_scroll_delta.y = 0.0;
                    i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. }));
                });
            }
        }
        let frac = (((*value).clamp(min_hz, max_hz) / min_hz).ln() / log_span).clamp(0.0, 1.0);
        let painter = ui.painter();
        let thumb_state: u8 = if resp.dragged() { 2 } else if resp.hovered() { 1 } else { 0 };
        studio_track(&painter, track, frac, None, thumb_state);
    });
    changed
}

pub(super) fn cfg_slider(ui: &mut egui::Ui, dirty: &mut bool, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32) {
    if neon_slider(ui, id, value, range, default, label, suffix, width, slot_h) { *dirty = true; }
}

pub(super) fn module_switch(ui: &mut egui::Ui, value: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(38.0, 21.0), egui::Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *value = !*value;
        changed = true;
    }
    let anim = ui.ctx().animate_bool(resp.id, *value);
    let painter = ui.painter();
    let track_col = mixc(egui::Color32::from_rgb(34, 34, 42), egui::Color32::from_rgb(229, 57, 53), anim);
    painter.rect_filled(rect, 10.5, track_col);
    if anim > 0.05 {
        painter.rect_stroke(rect, 10.5, egui::Stroke::new(1.0, with_alpha(egui::Color32::from_rgb(229, 57, 53), (anim * 255.0) as u8)), egui::StrokeKind::Inside);
    }
    let kx = rect.left() + 10.5 + anim * (rect.width() - 21.0);
    let kc = egui::pos2(kx, rect.center().y);
    let knob_col = egui::Color32::WHITE;
    painter.circle_filled(kc, 7.0, knob_col);
    changed
}

pub(super) fn glass_btn(ui: &mut egui::Ui, text: &str, size: egui::Vec2, mode: u8, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    let hovered = enabled && resp.hovered();
    let (top_col, bot_col, stroke_col, text_col) = if !enabled {
        (rgba(255, 255, 255, 8), rgba(255, 255, 255, 5), rgba(255, 255, 255, 18), rgba(255, 255, 255, 110))
    } else if mode == 1 {
        (egui::Color32::from_rgb(74, 22, 28), egui::Color32::from_rgb(58, 18, 22), egui::Color32::from_rgb(229, 57, 53), C_WHITE)
    } else if mode == 2 {
        (egui::Color32::from_rgb(255, 59, 48), egui::Color32::from_rgb(198, 40, 40), egui::Color32::from_rgb(255, 59, 48), egui::Color32::WHITE)
    } else if hovered {
        (egui::Color32::from_rgb(38, 38, 46), egui::Color32::from_rgb(24, 24, 30), egui::Color32::from_rgb(69, 69, 82), C_WHITE)
    } else {
        (egui::Color32::from_rgb(29, 29, 36), egui::Color32::from_rgb(21, 21, 27), egui::Color32::from_rgb(46, 46, 56), C_WHITE)
    };
    if mode == 1 && enabled {
        painter.rect_filled(rect.expand(2.0), 10.0, rgba(255, 59, 48, 28));
    }
    painter.rect_filled(rect, 8.0, bot_col);
    let top_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + rect.height() * 0.55));
    painter.with_clip_rect(top_rect).rect_filled(top_rect, 8.0, top_col);
    if mode == 1 && enabled {
        painter.with_clip_rect(rect).circle_filled(rect.center(), rect.height() * 0.85, rgba(255, 59, 48, 24));
    }
    painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    painter.line_segment([egui::pos2(rect.left() + 8.0, rect.top() + 0.5), egui::pos2(rect.right() - 8.0, rect.top() + 0.5)], egui::Stroke::new(1.0, rgba(255, 255, 255, 14)));
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(12.0), text_col);
    resp
}

pub(super) fn gr_bar(ui: &mut egui::Ui, gr_db: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(104.0, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Gain Reduction", egui::FontId::proportional(11.5), C_MUTED);
        let vw = 56.0f32;
        let barw = (ui.available_width() - vw - 8.0).max(50.0);
        let (rect, _rr) = ui.allocate_exact_size(egui::vec2(barw, 20.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, rgba(255, 255, 255, 10));
        let segments = 24usize;
        let gap = 2.0f32;
        let inner_w = (rect.width() - 8.0).max(10.0);
        let seg_w = (inner_w - gap * ((segments - 1) as f32)) / (segments as f32);
        let frac = ((-gr_db) / 24.0).clamp(0.0, 1.0);
        let lit = (frac * (segments as f32)) as usize;
        for i in 0..segments {
            let x = rect.left() + 4.0 + (i as f32) * (seg_w + gap);
            let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 4.0), egui::vec2(seg_w, rect.height() - 8.0));
            let col = if i < lit { rgba(255, 255, 255, 235) } else { rgba(255, 255, 255, 16) };
            painter.rect_filled(seg, 2.0, col);
        }
        let (vrect, _vr) = ui.allocate_exact_size(egui::vec2(vw, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(vrect).text(vrect.right_center(), egui::Align2::RIGHT_CENTER, format!("{gr_db:.1}"), egui::FontId::monospace(11.0), C_WHITE);
    });
}

pub(super) fn begin_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, _accent: egui::Color32, enabled: bool, switch: Option<&mut bool>, viz: Option<&mut u32>) -> (egui::Ui, bool) {
    let painter = ui.painter();
    let fill = c_card();
    painter.rect_filled(rect, 8.0, fill);
    painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(38, 38, 47)), egui::StrokeKind::Inside);
    painter.line_segment([egui::pos2(rect.left() + 10.0, rect.top() + 0.5), egui::pos2(rect.right() - 10.0, rect.top() + 0.5)], egui::Stroke::new(1.0, rgba(255, 255, 255, 14)));
    let inner = rect.shrink(10.0);
    let head_rect = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), 22.0));
    let mut head = ui.new_child(egui::UiBuilder::new().max_rect(head_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let mut changed = false;
    let right_w = if switch.is_some() {
        44.0
    } else if viz.is_some() {
        180.0
    } else {
        0.0
    };
    let title_w = (inner.width() - right_w - 8.0).max(40.0);
    let (trect, _tr) = head.allocate_exact_size(egui::vec2(title_w, 20.0), egui::Sense::hover());
    let hp = head.painter();
    let led_col = if enabled { egui::Color32::from_rgb(229, 57, 53) } else { rgba(255, 255, 255, 70) };
    hp.circle_filled(egui::pos2(trect.left() + 4.0, trect.center().y), 3.0, led_col);
    hp.with_clip_rect(trect).text(egui::pos2(trect.left() + 13.0, trect.center().y), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(12.5), C_WHITE);
    let spacer = (head.available_width() - right_w).max(0.0);
    head.add_space(spacer);
    if let Some(v) = viz {
        head.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
        let names = ["Спектр", "Волна", "Оба"];
        for (i, name) in names.iter().enumerate() {
            let (seg_rect, seg_resp) = head.allocate_exact_size(egui::vec2(56.0, 20.0), egui::Sense::click());
            let active = (*v as usize) == i;
            let sp = head.painter();
            if active {
                sp.rect_filled(seg_rect, 8.0, egui::Color32::from_rgb(58, 18, 22));
                sp.rect_stroke(seg_rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(229, 57, 53)), egui::StrokeKind::Inside);
            } else {
                sp.rect_filled(seg_rect, 8.0, rgba(255, 255, 255, if seg_resp.hovered() { 28 } else { 18 }));
            }
            sp.text(seg_rect.center(), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(10.5), if active { C_WHITE } else { C_SOFT });
            if seg_resp.clicked() && !active {
                *v = i as u32;
                changed = true;
            }
        }
    } else if let Some(s) = switch {
        if module_switch(&mut head, s) {
            changed = true;
        }
    }
    let div_y = inner.top() + 28.0;
    ui.painter().line_segment([egui::pos2(inner.left(), div_y), egui::pos2(inner.right(), div_y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 10)));
    let body_rect = egui::Rect::from_min_max(egui::pos2(inner.left(), inner.top() + 34.0), inner.max);
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect).layout(egui::Layout::top_down(egui::Align::Min)));
    body.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    (body, changed)
}

pub(super) fn install_visuals(ctx: &egui::Context) {
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let v = &mut style.visuals;
    v.panel_fill = egui::Color32::TRANSPARENT;
    v.window_fill = rgba(8, 8, 10, 248);
    v.faint_bg_color = rgba(255, 255, 255, 10);
    v.extreme_bg_color = rgba(255, 255, 255, 12);
    v.selection.bg_fill = rgba(229, 57, 53, 190);
    v.selection.stroke = egui::Stroke::new(1.0, C_WHITE);
    v.hyperlink_color = C_INDIGO_L;
    v.warn_fg_color = C_AMBER;
    v.error_fg_color = C_RED;
    v.text_cursor.stroke = egui::Stroke::new(1.0, C_WHITE);
    let apply_w = |w: &mut egui::style::WidgetVisuals, bg: egui::Color32, stroke_c: egui::Color32, rad: u8| {
        w.bg_fill = bg;
        w.weak_bg_fill = bg;
        w.bg_stroke = egui::Stroke::new(1.0, stroke_c);
        w.corner_radius = egui::CornerRadius::same(rad);
        w.expansion = 0.0;
    };
    apply_w(&mut v.widgets.inactive, egui::Color32::from_rgb(26, 26, 32), egui::Color32::from_rgb(44, 44, 53), 8);
    apply_w(&mut v.widgets.hovered, egui::Color32::from_rgb(34, 34, 42), egui::Color32::from_rgb(69, 69, 82), 8);
    apply_w(&mut v.widgets.active, egui::Color32::from_rgb(58, 18, 22), egui::Color32::from_rgb(229, 57, 53), 8);
    apply_w(&mut v.widgets.open, rgba(16, 16, 20, 250), egui::Color32::from_rgb(44, 44, 53), 8);
    v.widgets.noninteractive.bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.noninteractive.weak_bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(0.0, egui::Color32::TRANSPARENT);
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub(super) fn clipped_cell<R>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let clip = ui.clip_rect().intersect(rect);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(clip);
    child.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    contents(&mut child)
}

pub(super) fn device_combo(ui: &mut egui::Ui, salt: &str, current: &mut Option<String>, devices: &[String], fallback: &str, prefix: &str, width: f32) -> bool {
    let mut changed = false;
    let full = current.clone().unwrap_or_else(|| String::from(fallback));
    let full = full.replace(['\r', '\n'], " ");
    let combo_w = width.min(300.0).max(1.0);
    ui.spacing_mut().combo_width = combo_w;
    let name_chars = (((combo_w - 30.0) / 6.0) as usize).clamp(3, 48);
    let shown = truncate_chars(&full, name_chars);
    let resp = egui::ComboBox::from_id_salt(salt).selected_text(shown).width(combo_w).show_ui(ui, |ui| {
        if ui.selectable_value(current, None, "По умолчанию").changed() { changed = true; }
        for name in devices {
            let clean = name.replace(['\r', '\n'], " ");
            if ui.selectable_value(current, Some(name.clone()), truncate_chars(&clean, 42)).changed() { changed = true; }
        }
    }).response;
    resp.on_hover_text(format!("{prefix}{full}"));
    changed
}

pub(super) fn line_icon(painter: &egui::Painter, center: egui::Pos2, kind: u8, col: egui::Color32) {
    let stroke = egui::Stroke::new(1.5, col);
    let cx = center.x;
    let cy = center.y;
    match kind {
        0 => {
            let mut prev: Option<egui::Pos2> = None;
            for i in 0..=12 {
                let a = std::f32::consts::PI * (i as f32) / 12.0;
                let p = egui::pos2(cx + a.cos() * 6.5, cy - 1.0 - a.sin() * 6.5);
                if let Some(q) = prev {
                    painter.line_segment([q, p], stroke);
                }
                prev = Some(p);
            }
            painter.line_segment([egui::pos2(cx - 6.5, cy - 1.0), egui::pos2(cx - 6.5, cy + 2.0)], stroke);
            painter.line_segment([egui::pos2(cx + 6.5, cy - 1.0), egui::pos2(cx + 6.5, cy + 2.0)], stroke);
            painter.rect_filled(egui::Rect::from_center_size(egui::pos2(cx - 6.5, cy + 3.0), egui::vec2(5.0, 9.0)), 2.5, col);
            painter.rect_filled(egui::Rect::from_center_size(egui::pos2(cx + 6.5, cy + 3.0), egui::vec2(5.0, 9.0)), 2.5, col);
        }
        1 => {
            let mut prev: Option<egui::Pos2> = None;
            let start = egui::pos2(cx + 8.0, cy - 1.0);
            for i in 0..=16 {
                let a = (i as f32) / 16.0 * 4.6;
                let p = egui::pos2(cx + a.cos() * 8.0, cy - 1.0 + a.sin() * 8.0);
                if let Some(q) = prev {
                    painter.line_segment([q, p], stroke);
                }
                prev = Some(p);
            }
            painter.line_segment([start, egui::pos2(start.x - 2.0, start.y - 7.0)], stroke);
            painter.line_segment([start, egui::pos2(start.x - 7.0, start.y - 2.0)], stroke);
        }
        2 => {
            painter.line_segment([egui::pos2(cx - 6.0, cy), egui::pos2(cx + 6.0, cy)], stroke);
            painter.line_segment([egui::pos2(cx, cy - 6.0), egui::pos2(cx, cy + 6.0)], stroke);
        }
        4 => {
            let cap = egui::Rect::from_center_size(egui::pos2(cx, cy - 3.0), egui::vec2(9.0, 15.0));
            painter.rect_stroke(cap, 4.5, stroke, egui::StrokeKind::Inside);
            painter.line_segment([egui::pos2(cx, cy + 4.0), egui::pos2(cx, cy + 8.0)], stroke);
            let mut prev: Option<egui::Pos2> = None;
            for i in 0..=10 {
                let a = std::f32::consts::PI * (i as f32) / 10.0;
                let p = egui::pos2(cx + a.cos() * 8.0, cy + 1.0 - a.sin() * 7.0);
                if let Some(q) = prev {
                    painter.line_segment([q, p], stroke);
                }
                prev = Some(p);
            }
            painter.line_segment([egui::pos2(cx - 5.0, cy + 9.0), egui::pos2(cx + 5.0, cy + 9.0)], stroke);
        }
        5 => {
            for dx in [-6.0f32, 2.5] {
                for dy in [-6.0f32, 2.5] {
                    let r = egui::Rect::from_min_size(egui::pos2(cx + dx, cy + dy), egui::vec2(8.5, 8.5));
                    painter.rect_stroke(r, 2.5, stroke, egui::StrokeKind::Inside);
                }
            }
        }
        6 => {
            painter.circle_stroke(egui::pos2(cx, cy), 5.0, stroke);
            for k in 0..6 {
                let a = (k as f32) * std::f32::consts::PI / 3.0;
                let p1 = egui::pos2(cx + a.cos() * 6.5, cy + a.sin() * 6.5);
                let p2 = egui::pos2(cx + a.cos() * 9.0, cy + a.sin() * 9.0);
                painter.line_segment([p1, p2], stroke);
            }
            painter.circle_filled(egui::pos2(cx, cy), 1.8, col);
        }
        7 => {
            let pts = [
                egui::pos2(cx - 8.0, cy - 2.5),
                egui::pos2(cx - 4.0, cy - 2.5),
                egui::pos2(cx + 1.0, cy - 7.0),
                egui::pos2(cx + 1.0, cy + 7.0),
                egui::pos2(cx - 4.0, cy + 2.5),
                egui::pos2(cx - 8.0, cy + 2.5),
                egui::pos2(cx - 8.0, cy - 2.5),
            ];
            for w in 0..pts.len() - 1 {
                painter.line_segment([pts[w], pts[w + 1]], stroke);
            }
            for r in [4.5f32, 8.0] {
                let mut prev: Option<egui::Pos2> = None;
                for i in 0..=10 {
                    let a = -0.65 + (i as f32) / 10.0 * 1.3;
                    let p = egui::pos2(cx + 2.0 + a.cos() * r, cy + a.sin() * r * 0.8);
                    if let Some(q) = prev {
                        painter.line_segment([q, p], stroke);
                    }
                    prev = Some(p);
                }
            }
        }
        8 => {
            painter.rect_filled(egui::Rect::from_center_size(egui::pos2(cx, cy), egui::vec2(10.0, 10.0)), 2.0, col);
        }
        9 => {
            painter.line_segment([egui::pos2(cx, cy - 7.0), egui::pos2(cx, cy + 3.0)], stroke);
            painter.line_segment([egui::pos2(cx - 4.0, cy - 1.0), egui::pos2(cx, cy + 3.0)], stroke);
            painter.line_segment([egui::pos2(cx + 4.0, cy - 1.0), egui::pos2(cx, cy + 3.0)], stroke);
            painter.line_segment([egui::pos2(cx - 7.0, cy + 7.0), egui::pos2(cx + 7.0, cy + 7.0)], stroke);
        }
        10 => {
            painter.line_segment([egui::pos2(cx - 6.0, cy - 6.0), egui::pos2(cx + 6.0, cy + 6.0)], stroke);
            painter.line_segment([egui::pos2(cx + 6.0, cy - 6.0), egui::pos2(cx - 6.0, cy + 6.0)], stroke);
        }
        _ => {
            painter.line_segment([egui::pos2(cx - 5.0, cy - 5.0), egui::pos2(cx + 5.0, cy + 5.0)], stroke);
            painter.line_segment([egui::pos2(cx + 5.0, cy - 5.0), egui::pos2(cx - 5.0, cy + 5.0)], stroke);
        }
    }
}


