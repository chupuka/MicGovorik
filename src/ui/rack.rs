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

pub(super) fn eq_curve(ui: &mut egui::Ui, rect: egui::Rect, cfg: &mut Config) -> bool {
    let mut changed = false;
    let painter = ui.painter();
    painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 14)), egui::StrokeKind::Inside);
    let zero_y = eq_y(rect, 0.0);
    for (gf, label) in [(80.0f64, "80"), (250.0, "250"), (1000.0, "1k"), (3500.0, "3.5k"), (10000.0, "10k")] {
        let x = eq_x(rect, gf);
        painter.line_segment([egui::pos2(x, rect.top() + 6.0), egui::pos2(x, rect.bottom() - 14.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 16)));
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
        let segs = 6usize;
        let seg_h = h / (segs as f32);
        for s in 0..segs {
            let dist_from_curve = if y <= zero_y { s as f32 / (segs as f32) } else { (segs - 1 - s) as f32 / (segs as f32) };
            let alpha = (96.0 * (1.0 - dist_from_curve) + 6.0 * dist_from_curve) as u8;
            let sy = top + seg_h * (s as f32);
            painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, sy), egui::vec2(2.5, seg_h + 0.6)), 1.0, rgba(229, 57, 53, alpha));
        }
        x += 2.5;
    }
    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(6.0, rgba(255, 59, 48, 35))));
    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(3.5, rgba(255, 59, 48, 90))));
    painter.add(egui::Shape::line(pts, egui::Stroke::new(1.8, egui::Color32::from_rgb(255, 69, 58))));
    let mut bands = cfg.eq_bands();
    let anchors: [(f64, f64, f64, bool, &str, u8); 5] = [
        (bands[0].frequency, bands[0].gain_db, bands[0].width, bands[0].enabled, "Low", 0),
        (bands[1].frequency, bands[1].gain_db, bands[1].width, bands[1].enabled, "Low-Mid", 1),
        (bands[2].frequency, bands[2].gain_db, bands[2].width, bands[2].enabled, "Mid", 2),
        (bands[3].frequency, bands[3].gain_db, bands[3].width, bands[3].enabled, "Presence", 3),
        (bands[4].frequency, bands[4].gain_db, bands[4].width, bands[4].enabled, "Air", 4),
    ];
    let band_colors: [egui::Color32; 5] = [
        egui::Color32::from_rgb(255, 107, 74),
        egui::Color32::from_rgb(251, 191, 36),
        egui::Color32::from_rgb(52, 211, 153),
        egui::Color32::from_rgb(56, 189, 248),
        egui::Color32::from_rgb(167, 139, 250),
    ];
    for (freq, gain, width_val, on, kind_label, band) in anchors {
        let band_idx = band as usize;
        let marker_gain = cascade_db(&coefficients, freq);
        let center = egui::pos2(eq_x(rect, freq), eq_y(rect, marker_gain));
        let hit = egui::Rect::from_center_size(center, egui::vec2(34.0, 34.0));
        let resp = ui.interact(hit, ui.scope_id().with(("eq_anchor", band)), egui::Sense::click_and_drag());
        let p = ui.painter();
        let band_color = band_colors.get(band_idx).copied().unwrap_or(egui::Color32::WHITE);
        if resp.hovered() || resp.dragged() {
            p.circle_stroke(center, 11.0, egui::Stroke::new(1.5, with_alpha(band_color, 220)));
        }
        if on {
            p.circle_filled(center, 12.0, with_alpha(band_color, 38));
        }
        let fill_col = if on { band_color } else { rgba(148, 160, 184, 200) };
        p.circle_filled(center, 8.0, fill_col);
        p.text(center, egui::Align2::CENTER_CENTER, format!("{}", band_idx + 1), egui::FontId::proportional(10.0), rgba(9, 11, 18, 235));
        if resp.double_clicked() {
            bands[band_idx].gain_db = 0.0;
            changed = true;
        } else if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let f_new = eq_freq_at_x(rect, pos.x);
                let gy = eq_gain_at_y(rect, pos.y);
                let b = &mut bands[band_idx];
                b.enabled = true;
                b.frequency = f_new;
                b.gain_db = (b.gain_db + gy - marker_gain).clamp(-18.0, 18.0);
                changed = true;
            }
        }
        if resp.hovered() {
            if ui.ctx().input(|i| i.modifiers.ctrl) {
                let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.001 {
                    let dir = if scroll_y < 0.0 { 1.0f32 } else { -1.0f32 };
                    let step = 1.08f32.powf(dir) as f64;
                    let b = &mut bands[band_idx];
                    b.width = match b.kind {
                        crate::state::EqKind::Peak => (b.width * step).clamp(0.3, 6.0),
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
