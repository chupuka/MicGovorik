use crate::audio::{enumerate_devices, AudioEngine};
use crate::state::{config_path, factory_presets, linear_to_db, load_config, load_user_presets, save_config, save_user_presets, Config, Meters, SharedParams, UserPreset};
use crate::tray::{TrayAction, TrayController};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct VoiceApp {
    config: Config,
    shared: Arc<SharedParams>,
    meters: Arc<Meters>,
    engine: AudioEngine,
    input_devices: Vec<String>,
    output_devices: Vec<String>,
    needs_restart: bool,
    status_message: String,
    vu_in_db: f32,
    vu_out_db: f32,
    gr_display_db: f32,
    agc_display_db: f32,
    gate_lamp: bool,
    vad_level: f32,
    wave_in: Vec<f32>,
    wave_out: Vec<f32>,
    dirty: bool,
    last_save: Instant,
    factory: Vec<(&'static str, Config)>,
    user_presets: Vec<UserPreset>,
    preset_name: String,
    preset_message: String,
    fft: FftAnalyzer,
    fft_in: FftAnalyzer,
    bg_grain: Vec<f32>,
    tray: Option<TrayController>,
    tray_hidden: bool,
    exit_requested: bool,
    maximized: bool,
    last_tray_mode: u8,
    last_tray_bypass: bool,
    vu_in_peak: f32,
    vu_out_peak: f32,
    vu_in_peak_timer: f32,
    vu_out_peak_timer: f32,
    bg_energy: f32,
    bg_warm: f32,
    bg_bypass: f32,
}

fn slider_value_text(value: f32, span: f32, suffix: &str) -> String {
    let dec: usize = if span > 50.0 { 0 } else if span > 5.0 { 1 } else { 2 };
    format!("{:.prec$} {suffix}", value, prec = dec)
}

fn track_slider(ui: &mut egui::Ui, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32) -> bool {
    let mut changed = false;
    let w = width.max(80.0);
    ui.push_id(id, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
            let (head_rect, _head_resp) = ui.allocate_exact_size(egui::vec2(w, 15.0), egui::Sense::hover());
            let head_painter = ui.painter().with_clip_rect(head_rect);
            head_painter.text(head_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), egui::Color32::from_rgb(148, 163, 184));
            let span = (*range.end() - *range.start()).max(0.001);
            let text = slider_value_text(*value, span, suffix);
            head_painter.text(head_rect.right_center(), egui::Align2::RIGHT_CENTER, text, egui::FontId::monospace(12.0), egui::Color32::from_rgb(248, 250, 252));
            let (track_rect, resp) = ui.allocate_exact_size(egui::vec2(w, 16.0), egui::Sense::click_and_drag());
            let min = *range.start();
            let max = *range.end();
            if resp.double_clicked() {
                if *value != default {
                    *value = default;
                    changed = true;
                }
            } else if resp.clicked() || resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let frac = ((pos.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0);
                    let raw_v = min + frac * span;
                    let fine = ui.ctx().input(|i| i.modifiers.shift);
                    let new_v = if fine { (*value + (raw_v - *value) * 0.2).clamp(min, max) } else { raw_v };
                    if new_v != *value {
                        *value = new_v;
                        changed = true;
                    }
                }
            }
            if resp.hovered() && ui.ctx().input(|i| i.modifiers.ctrl) {
                let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.001 {
                    let dir = if scroll_y > 0.0 { 1.0 } else { -1.0 };
                    let fine_step = if ui.ctx().input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
                    let new_v = (*value + span * 0.02 * dir * fine_step).clamp(min, max);
                    if new_v != *value {
                        *value = new_v;
                        changed = true;
                    }
                }
            }
            let frac = ((*value - min) / span).clamp(0.0, 1.0);
            let painter = ui.painter();
            let cy = track_rect.center().y;
            let track = egui::Rect::from_min_size(egui::pos2(track_rect.left(), cy - 2.0), egui::vec2(track_rect.width(), 4.0));
            painter.rect_filled(track, 2.0, egui::Color32::from_rgb(30, 34, 48));
            let filled_w = track.width() * frac;
            if filled_w > 3.0 {
                let filled = egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 4.0));
                painter.rect_filled(filled, 2.0, egui::Color32::from_rgb(56, 189, 248));
            }
            let hx = (track.left() + filled_w).clamp(track.left() + 5.0, track.right() - 5.0);
            let thumb = egui::Rect::from_center_size(egui::pos2(hx, cy), egui::vec2(10.0, 14.0));
            painter.rect_filled(thumb, 3.0, egui::Color32::from_rgb(248, 250, 252));
            painter.rect_stroke(thumb, 3.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 189, 248)), egui::StrokeKind::Inside);
            if resp.hovered() {
                painter.rect_stroke(track, 2.0, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(56, 189, 248, 160)), egui::StrokeKind::Inside);
            }
        });
    });
    changed
}

fn icon_button(ui: &mut egui::Ui, kind: u8, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 28.0), egui::Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        let fill = if kind == 2 { egui::Color32::from_rgb(190, 60, 50) } else { egui::Color32::from_rgb(30, 34, 48) };
        painter.rect_filled(rect, 6.0, fill);
    }
    let cx = rect.center().x;
    let cy = rect.center().y;
    let stroke = egui::Stroke::new(1.6, egui::Color32::from_rgb(226, 232, 240));
    match kind {
        0 => {
            painter.line_segment([egui::pos2(cx, cy - 8.0), egui::pos2(cx, cy + 3.0)], stroke);
            painter.line_segment([egui::pos2(cx - 4.0, cy - 2.0), egui::pos2(cx, cy + 3.0)], stroke);
            painter.line_segment([egui::pos2(cx + 4.0, cy - 2.0), egui::pos2(cx, cy + 3.0)], stroke);
            let tray = egui::Rect::from_min_max(egui::pos2(cx - 9.0, cy + 4.0), egui::pos2(cx + 9.0, cy + 10.0));
            painter.rect_stroke(tray, 1.5, stroke, egui::StrokeKind::Inside);
        }
        1 => {
            let sq = egui::Rect::from_center_size(egui::pos2(cx, cy), egui::vec2(13.0, 13.0));
            painter.rect_stroke(sq, 2.0, stroke, egui::StrokeKind::Inside);
        }
        _ => {
            painter.line_segment([egui::pos2(cx - 6.0, cy - 6.0), egui::pos2(cx + 6.0, cy + 6.0)], stroke);
            painter.line_segment([egui::pos2(cx + 6.0, cy - 6.0), egui::pos2(cx - 6.0, cy + 6.0)], stroke);
        }
    }
    let clicked = resp.clicked();
    resp.on_hover_text(tip);
    clicked
}

fn module_switch(ui: &mut egui::Ui, value: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 18.0), egui::Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *value = !*value;
        changed = true;
    }
    let anim = ui.ctx().animate_bool(resp.id, *value);
    let painter = ui.painter();
    if anim > 0.02 {
        painter.rect_filled(rect.expand(2.0), 6.0, egui::Color32::from_rgba_unmultiplied(56, 189, 248, (70.0 * anim) as u8));
    }
    painter.rect_filled(rect, 4.0, mixc(egui::Color32::from_rgb(30, 36, 54), egui::Color32::from_rgb(56, 189, 248), anim));
    painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, mixc(egui::Color32::from_rgb(51, 65, 85), egui::Color32::from_rgb(56, 189, 248), anim)), egui::StrokeKind::Inside);
    let knob_x = rect.left() + 3.0 + anim * (rect.width() - 18.0);
    let knob = egui::Rect::from_min_size(egui::pos2(knob_x, rect.center().y - 6.0), egui::vec2(12.0, 12.0));
    painter.rect_filled(knob, 3.0, egui::Color32::from_rgb(248, 250, 252));
    changed
}


fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

fn device_combo(ui: &mut egui::Ui, id: &str, label: &str, devices: &[String], current: &mut Option<String>, width: f32) -> bool {
    let mut changed = false;
    ui.push_id(id, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
            let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::hover());
            ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(11.5), egui::Color32::from_rgb(148, 163, 184));
            let full = current.as_deref().unwrap_or("По умолчанию").to_string();
            let shown = truncate_chars(&full, 32);
            let inner = egui::ComboBox::from_id_salt(id).selected_text(shown).width(width).show_ui(ui, |ui| {
                if ui.selectable_value(current, None, "По умолчанию").changed() {
                    changed = true;
                }
                for name in devices {
                    let v = Some(name.clone());
                    if ui.selectable_value(current, v, name.as_str()).changed() {
                        changed = true;
                    }
                }
            });
            inner.response.on_hover_text(full);
        });
    });
    changed
}

fn vu_update(cur: f32, peak_db: f32) -> f32 {
    let decayed = cur - 0.9;
    let v = if peak_db > decayed { peak_db } else { decayed };
    v.clamp(-60.0, 0.0)
}

fn vu_bar(ui: &mut egui::Ui, label: &str, db: f32, peak_db: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(54.0, 18.0), egui::Sense::hover());
        ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), egui::Color32::from_rgb(148, 163, 184));
        let bar_w = (ui.available_width() - 64.0).max(80.0);
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(bar_w, 18.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(17, 19, 26));
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 34, 48)), egui::StrokeKind::Inside);
        let segments = 28usize;
        let gap = 3.0f32;
        let seg_w = (rect.width() - gap * ((segments - 1) as f32)) / (segments as f32);
        let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let lit = (frac * (segments as f32)) as usize;
        for i in 0..segments {
            let x = rect.left() + 3.0 + (i as f32) * (seg_w + gap);
            let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), egui::vec2(seg_w, rect.height() - 6.0));
            let on = i < lit;
            let t = i as f32 / ((segments - 1) as f32);
            let col = if !on {
                egui::Color32::from_rgb(30, 34, 48)
            } else if t > 0.88 {
                egui::Color32::from_rgb(248, 113, 113)
            } else if t > 0.72 {
                egui::Color32::from_rgb(250, 204, 21)
            } else {
                egui::Color32::from_rgb(34, 197, 94)
            };
            painter.rect_filled(seg, 2.0, col);
        }
        let peak_frac = ((peak_db + 60.0) / 60.0).clamp(0.0, 1.0);
        let px = rect.left() + 3.0 + peak_frac * (rect.width() - 6.0);
        painter.line_segment([egui::pos2(px, rect.top() - 1.0), egui::pos2(px, rect.bottom() + 1.0)], egui::Stroke::new(2.0, egui::Color32::from_rgb(248, 250, 252)));
        let (value_rect, _value_resp) = ui.allocate_exact_size(egui::vec2(56.0, 18.0), egui::Sense::hover());
        let text = format!("{db:.1} dB");
        ui.painter().with_clip_rect(value_rect).text(value_rect.right_center(), egui::Align2::RIGHT_CENTER, text, egui::FontId::monospace(12.0), egui::Color32::from_rgb(248, 250, 252));
    });
}

fn gr_bar(ui: &mut egui::Ui, gr_db: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(104.0, 18.0), egui::Sense::hover());
        ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, "Gain Reduction", egui::FontId::proportional(12.0), egui::Color32::from_rgb(148, 163, 184));
        let bar_w = (ui.available_width() - 64.0).max(80.0);
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(bar_w, 18.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(17, 19, 26));
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 34, 48)), egui::StrokeKind::Inside);
        let segments = 24usize;
        let gap = 3.0f32;
        let seg_w = (rect.width() - gap * ((segments - 1) as f32)) / (segments as f32);
        let frac = ((-gr_db) / 24.0).clamp(0.0, 1.0);
        let lit = (frac * (segments as f32)) as usize;
        for i in 0..segments {
            let x = rect.left() + 3.0 + (i as f32) * (seg_w + gap);
            let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), egui::vec2(seg_w, rect.height() - 6.0));
            let t = i as f32 / ((segments - 1) as f32);
            let col = if i < lit { mixc(egui::Color32::from_rgb(250, 204, 21), egui::Color32::from_rgb(248, 113, 113), t) } else { egui::Color32::from_rgb(30, 34, 48) };
            painter.rect_filled(seg, 2.0, col);
        }
        let (value_rect, _value_resp) = ui.allocate_exact_size(egui::vec2(56.0, 18.0), egui::Sense::hover());
        let text = format!("{gr_db:.1} dB");
        ui.painter().with_clip_rect(value_rect).text(value_rect.right_center(), egui::Align2::RIGHT_CENTER, text, egui::FontId::monospace(12.0), egui::Color32::from_rgb(248, 250, 252));
    });
}

fn lamp(ui: &mut egui::Ui, on: bool, label: &str, on_color: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
        let painter = ui.painter();
        if on {
            let halo = egui::Color32::from_rgba_unmultiplied(on_color.r(), on_color.g(), on_color.b(), 70);
            painter.circle_filled(rect.center(), 8.0, halo);
            painter.circle_filled(rect.center(), 5.0, on_color);
        } else {
            painter.circle_filled(rect.center(), 5.0, egui::Color32::from_rgb(71, 85, 105));
        }
        ui.label(egui::RichText::new(label).size(12.0).color(egui::Color32::from_rgb(203, 213, 225)));
    });
}

fn draw_mirrored(painter: &egui::Painter, rect: egui::Rect, data: &[f32], c_center: egui::Color32, c_edge: egui::Color32, alpha: u8) {
    if data.is_empty() {
        return;
    }
    let cols = (rect.width() / 2.0) as usize;
    if cols == 0 {
        return;
    }
    let mid = rect.center().y;
    let half_h = (rect.height() / 2.0 - 3.0).max(1.0);
    let step = data.len() as f32 / cols as f32;
    for col in 0..cols {
        let start = (col as f32 * step) as usize;
        let end = (((col + 1) as f32 * step) as usize).max(start + 1).min(data.len());
        if start >= data.len() {
            break;
        }
        let mut amp = 0.0f32;
        for &s in &data[start..end] {
            let v = s.clamp(-1.0, 1.0).abs();
            if v > amp {
                amp = v;
            }
        }
        if amp < 0.003 {
            continue;
        }
        let x = rect.left() + (col as f32) * 2.0;
        let y0 = mid - amp * half_h;
        let y1 = mid + amp * half_h;
        let edge_col = mixc(c_center, c_edge, amp.clamp(0.0, 1.0));
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x - 1.0, y0), egui::vec2(3.0, (y1 - y0).max(1.0))), 1.0, egui::Color32::from_rgba_unmultiplied(edge_col.r(), edge_col.g(), edge_col.b(), (alpha as f32 * 0.18) as u8));
        let bands = 6usize;
        let seg_h = (y1 - y0) / (bands as f32);
        for b in 0..bands {
            let ya = y0 + (b as f32) * seg_h;
            let dist = (((ya + seg_h * 0.5) - mid).abs() / half_h).clamp(0.0, 1.0);
            let col = mixc(c_center, c_edge, dist);
            painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x - 1.0, ya), egui::vec2(2.0, seg_h + 0.4)), 0.8, egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha));
        }
    }
}

fn draw_waveform(painter: &egui::Painter, rect: egui::Rect, input: &[f32], output: &[f32]) {
    painter.rect_filled(rect, 8.0, egui::Color32::from_rgba_unmultiplied(11, 13, 20, 205));
    let mid = rect.center().y;
    painter.line_segment([egui::pos2(rect.left(), mid), egui::pos2(rect.right(), mid)], egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 35)));
    draw_mirrored(painter, rect, input, egui::Color32::from_rgb(196, 181, 253), egui::Color32::from_rgb(139, 92, 246), 110);
    draw_mirrored(painter, rect, output, egui::Color32::from_rgb(56, 189, 248), egui::Color32::from_rgb(99, 102, 241), 240);
}

fn mixc(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from_rgb(
        (f32::from(a.r()) + (f32::from(b.r()) - f32::from(a.r())) * t) as u8,
        (f32::from(a.g()) + (f32::from(b.g()) - f32::from(a.g())) * t) as u8,
        (f32::from(a.b()) + (f32::from(b.b()) - f32::from(a.b())) * t) as u8,
    )
}

fn addc(base: egui::Color32, add: egui::Color32, scale: f32) -> egui::Color32 {
    let s = scale.clamp(0.0, 1.5);
    egui::Color32::from_rgb(
        (f32::from(base.r()) + f32::from(add.r()) * s).min(255.0) as u8,
        (f32::from(base.g()) + f32::from(add.g()) * s).min(255.0) as u8,
        (f32::from(base.b()) + f32::from(add.b()) * s).min(255.0) as u8,
    )
}

const MESH_COLS: usize = 36;
const MESH_ROWS: usize = 24;

fn adjc(base: egui::Color32, amt: f32) -> egui::Color32 {
    egui::Color32::from_rgb(
        (f32::from(base.r()) + amt).clamp(0.0, 255.0) as u8,
        (f32::from(base.g()) + amt).clamp(0.0, 255.0) as u8,
        (f32::from(base.b()) + amt).clamp(0.0, 255.0) as u8,
    )
}

fn aurora_mesh(rect: egui::Rect, t: f64, energy: f32, warm: f32, bypass: f32, grain: &[f32]) -> egui::epaint::Mesh {
    let cols = MESH_COLS;
    let rows = MESH_ROWS;
    let top_base = egui::Color32::from_rgb(9, 10, 15);
    let bot_base = mixc(egui::Color32::from_rgb(12, 14, 21), egui::Color32::from_rgb(16, 14, 20), warm);
    let top = mixc(top_base, egui::Color32::from_rgb(14, 15, 18), bypass);
    let bot = mixc(bot_base, egui::Color32::from_rgb(18, 18, 22), bypass);
    let corner_cols = [
        egui::Color32::from_rgb(52, 48, 104),
        egui::Color32::from_rgb(34, 72, 126),
        egui::Color32::from_rgb(26, 84, 96),
        egui::Color32::from_rgb(70, 46, 108),
    ];
    let warm_cols = [
        egui::Color32::from_rgb(110, 62, 44),
        egui::Color32::from_rgb(96, 58, 46),
        egui::Color32::from_rgb(88, 54, 48),
        egui::Color32::from_rgb(112, 64, 52),
    ];
    let grey_cols = [
        egui::Color32::from_rgb(52, 54, 62),
        egui::Color32::from_rgb(48, 50, 60),
        egui::Color32::from_rgb(44, 46, 54),
        egui::Color32::from_rgb(56, 54, 62),
    ];
    let mut corners = corner_cols;
    for k in 0..4 {
        corners[k] = mixc(mixc(corner_cols[k], warm_cols[k], warm), grey_cols[k], bypass);
    }
    let bases = [(0.0f64, 0.0f64), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
    let glow = (1.0 - bypass * 0.55) * (0.55 + energy * 0.45);
    let mut vertices: Vec<egui::epaint::Vertex> = Vec::with_capacity((cols + 1) * (rows + 1));
    let mut v_idx = 0usize;
    for row in 0..=rows {
        let v = row as f32 / rows as f32;
        for col in 0..=cols {
            let u = col as f32 / cols as f32;
            let pos = egui::pos2(rect.left() + u * rect.width(), rect.top() + v * rect.height());
            let mut c = mixc(top, bot, v);
            for k in 0..4 {
                let (bcx, bcy) = bases[k];
                let cx = bcx + 0.05 * (t * 0.11 + (k as f64) * 1.31).sin();
                let cy = bcy + 0.05 * (t * 0.09 + (k as f64) * 2.17).sin();
                let dx = (f64::from(u) - cx) * 1.55;
                let dy = f64::from(v) - cy;
                let g = (-(dx * dx + dy * dy) * 2.6).exp() as f32;
                c = addc(c, corners[k], g * glow * 0.32);
            }
            let grain_v = if v_idx < grain.len() { grain[v_idx] } else { 0.5 };
            c = adjc(c, (grain_v - 0.5) * 8.0);
            v_idx += 1;
            vertices.push(egui::epaint::Vertex::untextured(pos, c));
        }
    }
    let mut indices: Vec<u32> = Vec::with_capacity(cols * rows * 6);
    for row in 0..rows {
        for col in 0..cols {
            let a = (row * (cols + 1) + col) as u32;
            let b = a + 1;
            let cc = a + (cols + 1) as u32;
            let d = cc + 1;
            indices.extend_from_slice(&[a, b, cc, b, d, cc]);
        }
    }
    egui::epaint::Mesh {
        indices,
        vertices,
        texture_id: egui::epaint::TextureId::default(),
    }
}
fn panel<F>(ui: &mut egui::Ui, body: F)
where
    F: FnOnce(&mut egui::Ui),
{
    egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(17, 19, 26, 242))
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 34, 48)))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                body(ui);
            });
        });
}

fn card_header(ui: &mut egui::Ui, title: &str, switch: Option<&mut bool>, width: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
        let title_w = if switch.is_some() { (width - 40.0).max(60.0) } else { width };
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(title_w, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(rect).text(rect.left_center(), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), egui::Color32::from_rgb(241, 245, 249));
        if let Some(v) = switch {
            if module_switch(ui, v) {
                changed = true;
            }
        }
    });
    ui.add_space(4.0);
    changed
}

fn card<F>(ui: &mut egui::Ui, title: &str, body: F)
where
    F: FnOnce(&mut egui::Ui),
{
    panel(ui, |ui| {
        let w = ui.available_width();
        card_header(ui, title, None, w);
        body(ui);
    });
    ui.add_space(8.0);
}

const FFT_SIZE: usize = 2048;
const SPECTRUM_BARS: usize = 48;

struct FftAnalyzer {
    planner: rustfft::FftPlanner<f32>,
    buffer: Vec<rustfft::num_complex::Complex<f32>>,
    levels: Vec<f32>,
    peaks: Vec<f32>,
}

impl FftAnalyzer {
    fn new() -> Self {
        Self {
            planner: rustfft::FftPlanner::new(),
            buffer: vec![rustfft::num_complex::Complex::new(0.0, 0.0); FFT_SIZE],
            levels: vec![0.0; SPECTRUM_BARS],
            peaks: vec![0.0; SPECTRUM_BARS],
        }
    }

    fn process(&mut self, samples: &[f32]) {
        let start = samples.len().saturating_sub(FFT_SIZE);
        for i in 0..FFT_SIZE {
            let s = if start + i < samples.len() { samples[start + i] } else { 0.0 };
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * (i as f32) / ((FFT_SIZE - 1) as f32)).cos();
            self.buffer[i] = rustfft::num_complex::Complex::new(s * w, 0.0);
        }
        let fft = self.planner.plan_fft_forward(FFT_SIZE);
        fft.process(&mut self.buffer);
        let mut targets = [0.0f32; SPECTRUM_BARS];
        for b in 0..SPECTRUM_BARS {
            let f0 = 60.0f32 * (16000.0f32 / 60.0).powf((b as f32) / (SPECTRUM_BARS as f32));
            let f1 = 60.0f32 * (16000.0f32 / 60.0).powf(((b + 1) as f32) / (SPECTRUM_BARS as f32));
            let bin0 = ((f0 / 48000.0) * (FFT_SIZE as f32)) as usize;
            let bin1 = (((f1 / 48000.0) * (FFT_SIZE as f32)) as usize).max(bin0 + 1).min(FFT_SIZE / 2);
            let mut peak = 0.0f32;
            for bin in bin0..bin1 {
                let c = self.buffer[bin];
                let m = (c.re * c.re + c.im * c.im).sqrt();
                if m > peak {
                    peak = m;
                }
            }
            let db = 20.0 * (peak / (FFT_SIZE as f32) * 3.0).max(1.0e-6).log10();
            targets[b] = ((db + 75.0) / 75.0).clamp(0.0, 1.0);
        }
        for b in 0..SPECTRUM_BARS {
            let t = targets[b];
            self.levels[b] = if t > self.levels[b] { t } else { (self.levels[b] * 0.86).max(t) };
            self.peaks[b] = if t > self.peaks[b] { t } else { (self.peaks[b] - 0.004).max(t) };
        }
    }
}

fn peak_update(cur: f32, peak_db: f32, timer: &mut f32) -> f32 {
    let v = if peak_db >= cur - 0.05 {
        *timer = 0.0;
        peak_db
    } else {
        *timer += 1.0 / 60.0;
        if *timer > 0.8 { (cur - 24.0 / 60.0).max(peak_db) } else { cur }
    };
    v.clamp(-60.0, 0.0)
}

fn draw_spectrum(painter: &egui::Painter, rect: egui::Rect, levels: &[f32], peaks: &[f32], in_levels: &[f32]) {
    painter.rect_filled(rect, 8.0, egui::Color32::from_rgba_unmultiplied(10, 12, 19, 210));
    let n = levels.len();
    if n == 0 || rect.height() < 4.0 {
        return;
    }
    let gap = 2.0f32;
    let bw = ((rect.width() - gap * ((n - 1) as f32)) / (n as f32)).max(1.0);
    let usable_h = rect.height() - 20.0;
    let base_y = rect.bottom() - 16.0;
    let grid_freqs: [(f32, &str); 8] = [(100.0, "100"), (200.0, "200"), (400.0, "400"), (800.0, "800"), (1600.0, "1.6k"), (3200.0, "3.2k"), (6400.0, "6.4k"), (12800.0, "12.8k")];
    for (freq, label) in grid_freqs {
        let fx = ((freq / 60.0).ln() / (16000.0f32 / 60.0).ln()).clamp(0.0, 1.0);
        let x = rect.left() + fx * rect.width();
        painter.line_segment([egui::pos2(x, rect.top() + 4.0), egui::pos2(x, base_y)], egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 26)));
        painter.text(egui::pos2(x, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(10.0), egui::Color32::from_rgb(140, 148, 168));
    }
    for i in 0..n {
        if i < in_levels.len() {
            let ih = in_levels[i].clamp(0.0, 1.0) * usable_h;
            if ih > 0.5 {
                let x = rect.left() + (i as f32) * (bw + gap);
                let seg = egui::Rect::from_min_size(egui::pos2(x, base_y - ih), egui::vec2(bw, ih));
                painter.rect_filled(seg, 1.5, egui::Color32::from_rgba_unmultiplied(150, 100, 255, 105));
            }
        }
    }
    let c_cyan = egui::Color32::from_rgb(56, 189, 248);
    let c_indigo = egui::Color32::from_rgb(99, 102, 241);
    let bass_n = 8usize.min(n);
    let bass = levels[..bass_n].iter().sum::<f32>() / (bass_n as f32).max(1.0);
    let glow_alpha = 26.0 + 64.0 * bass.clamp(0.0, 1.0);
    for i in 0..n {
        let lvl = levels[i].clamp(0.0, 1.0);
        let h = lvl * usable_h;
        if h > 1.5 {
            let t = i as f32 / ((n - 1) as f32).max(1.0);
            let col = mixc(c_cyan, c_indigo, t);
            let x = rect.left() + (i as f32) * (bw + gap);
            let glow = egui::Rect::from_min_size(egui::pos2(x - 1.5, base_y - h - 2.0), egui::vec2(bw + 3.0, h + 2.0));
            painter.rect_filled(glow, 3.0, egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), glow_alpha as u8));
        }
    }
    let bands = 10usize;
    for i in 0..n {
        let t = i as f32 / ((n - 1) as f32).max(1.0);
        let base_color = mixc(c_cyan, c_indigo, t);
        let x = rect.left() + (i as f32) * (bw + gap);
        let lvl = levels[i].clamp(0.0, 1.0);
        let h = lvl * usable_h;
        if h > 0.5 {
            let seg_h = h / (bands as f32);
            for s in 0..bands {
                let frac = s as f32 / ((bands - 1) as f32);
                let alpha = (34.0 + 150.0 * frac * (0.55 + 0.45 * lvl)) as u8;
                let bright = 0.35 + 0.65 * frac;
                let col = mixc(egui::Color32::from_rgb(16, 18, 30), base_color, bright);
                let y_top = base_y - (s as f32 + 1.0) * seg_h;
                let seg = egui::Rect::from_min_size(egui::pos2(x, y_top), egui::vec2(bw, seg_h + 0.5));
                painter.rect_filled(seg, 1.2, egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha));
            }
            let cap_y = base_y - h;
            painter.line_segment([egui::pos2(x, cap_y), egui::pos2(x + bw, cap_y)], egui::Stroke::new(1.4, egui::Color32::from_rgba_unmultiplied(base_color.r(), base_color.g(), base_color.b(), 220)));
        }
        if i < peaks.len() {
            let py = base_y - peaks[i].clamp(0.0, 1.0) * usable_h;
            let tick = egui::Rect::from_min_size(egui::pos2(x, py - 0.75), egui::vec2(bw, 1.5));
            painter.rect_filled(tick, 0.8, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 105));
        }
    }
    if n > 1 {
        for i in 0..(n - 1) {
            let x0 = rect.left() + (i as f32) * (bw + gap) + bw * 0.5;
            let x1 = rect.left() + ((i + 1) as f32) * (bw + gap) + bw * 0.5;
            let y0 = base_y - levels[i].clamp(0.0, 1.0) * usable_h;
            let y1 = base_y - levels[i + 1].clamp(0.0, 1.0) * usable_h;
            let t = i as f32 / ((n - 1) as f32);
            let col = mixc(c_cyan, c_indigo, t);
            painter.line_segment([egui::pos2(x0, y0), egui::pos2(x1, y1)], egui::Stroke::new(1.3, egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150)));
        }
    }
    painter.line_segment([egui::pos2(rect.left(), base_y - 0.5), egui::pos2(rect.right(), base_y - 0.5)], egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 45)));
}
impl VoiceApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let config = load_config();
        if !config_path().exists() {
            let _ = save_config(&config);
        }
        let shared = Arc::new(SharedParams::new(&config));
        let meters = Arc::new(Meters::new());
        let mut engine = AudioEngine::new(shared.clone(), meters.clone());
        let (input_devices, output_devices) = enumerate_devices();
        let status_message = match engine.start(config.input_device.as_deref(), config.output_device.as_deref(), config.monitor_device.as_deref()) {
            Ok(s) => s,
            Err(e) => format!("Ошибка запуска: {e}"),
        };
        let factory = factory_presets();
        let user_presets = load_user_presets();
        let tray_names: Vec<String> = factory.iter().map(|(n, _)| (*n).to_string()).collect();
        let tray = TrayController::new(&tray_names);
        Self {
            config,
            shared,
            meters,
            engine,
            input_devices,
            output_devices,
            needs_restart: false,
            status_message,
            vu_in_db: -60.0,
            vu_out_db: -60.0,
            gr_display_db: 0.0,
            agc_display_db: 0.0,
            gate_lamp: false,
            vad_level: 0.0,
            wave_in: Vec::new(),
            wave_out: Vec::new(),
            dirty: false,
            last_save: Instant::now(),
            factory,
            user_presets,
            preset_name: String::new(),
            preset_message: String::new(),
            fft: FftAnalyzer::new(),
            fft_in: FftAnalyzer::new(),
            bg_grain: (0..((MESH_COLS + 1) * (MESH_ROWS + 1))).map(|i| { let h = (i as u32).wrapping_mul(2654435761); ((h >> 24) as f32) / 255.0 }).collect(),
            tray,
            tray_hidden: false,
            exit_requested: false,
            maximized: false,
            last_tray_mode: 0,
            last_tray_bypass: false,
            vu_in_peak: -60.0,
            vu_out_peak: -60.0,
            vu_in_peak_timer: 0.0,
            vu_out_peak_timer: 0.0,
            bg_energy: 0.0,
            bg_warm: 0.0,
            bg_bypass: 0.0,
        }
    }

    fn restart_engine(&mut self) {
        match self.engine.start(self.config.input_device.as_deref(), self.config.output_device.as_deref(), self.config.monitor_device.as_deref()) {
            Ok(s) => {
                self.status_message = s;
                self.needs_restart = false;
            }
            Err(e) => {
                self.status_message = format!("Ошибка запуска: {e}");
            }
        }
    }


    fn apply_preset(&mut self, cfg: &Config, name: &str) {
        let input_device = self.config.input_device.take();
        let output_device = self.config.output_device.take();
        let monitor_device = self.config.monitor_device.take();
        self.config = cfg.clone().sanitized();
        self.config.input_device = input_device;
        self.config.output_device = output_device;
        self.config.monitor_device = monitor_device;
        self.shared.apply(&self.config);
        self.dirty = true;
        self.preset_message = format!("Загружен пресет: {name}");
    }

    fn save_current_preset(&mut self) {
        let name = self.preset_name.trim().to_string();
        if name.is_empty() {
            self.preset_message = String::from("Введите имя пресета");
            return;
        }
        let mut cfg = self.config.clone();
        cfg.input_device = None;
        cfg.output_device = None;
        cfg.monitor_device = None;
        let mut message = format!("Пресет сохранён: {name}");
        if let Some(existing) = self.user_presets.iter_mut().find(|p| p.name == name) {
            existing.config = cfg;
            message = format!("Пресет обновлён: {name}");
        } else {
            self.user_presets.push(UserPreset { name: name.clone(), config: cfg });
        }
        let _ = save_user_presets(&self.user_presets);
        self.preset_message = message;
        self.dirty = true;
    }

    fn delete_user_preset(&mut self, idx: usize) {
        if idx < self.user_presets.len() {
            let removed = self.user_presets.remove(idx);
            let _ = save_user_presets(&self.user_presets);
            self.preset_message = format!("Пресет удалён: {}", removed.name);
        }
    }

    fn poll(&mut self) {
        self.engine.drain_waveforms(&mut self.wave_in, &mut self.wave_out);
        let in_db = linear_to_db(self.meters.input_peak());
        let out_db = linear_to_db(self.meters.output_peak());
        self.vu_in_db = vu_update(self.vu_in_db, in_db);
        self.vu_out_db = vu_update(self.vu_out_db, out_db);
        self.vu_in_peak = peak_update(self.vu_in_peak, in_db, &mut self.vu_in_peak_timer);
        self.vu_out_peak = peak_update(self.vu_out_peak, out_db, &mut self.vu_out_peak_timer);
        self.gr_display_db = self.meters.gain_reduction_db();
        self.agc_display_db = self.meters.agc_gain_db();
        self.gate_lamp = self.meters.gate_open.load(Ordering::Relaxed);
        self.vad_level = self.meters.noise_vad();
        let energy_target = ((self.vu_out_db + 42.0) / 42.0).clamp(0.0, 1.0);
        self.bg_energy += (energy_target - self.bg_energy) * 0.08;
        let warm_target = if self.tray_mode() == 2 { 1.0 } else { 0.0 };
        self.bg_warm += (warm_target - self.bg_warm) * 0.04;
        let bypass_target = if self.config.bypass { 1.0 } else { 0.0 };
        self.bg_bypass += (bypass_target - self.bg_bypass) * 0.06;
        self.engine.drain_sink();
        self.fft.process(&self.wave_out);
        self.fft_in.process(&self.wave_in);
        self.sync_tray_mode();
    }

    fn tray_mode(&self) -> u8 {
        if self.config.bypass {
            1
        } else if self.config.radio_enabled || (self.config.pitch_enabled && self.config.pitch_semitones.abs() >= 3.0) {
            2
        } else {
            0
        }
    }

    fn sync_tray_mode(&mut self) {
        let mode = self.tray_mode();
        if mode != self.last_tray_mode || self.config.bypass != self.last_tray_bypass {
            self.last_tray_mode = mode;
            self.last_tray_bypass = self.config.bypass;
            if let Some(tray) = &mut self.tray {
                tray.set_mode(mode, self.config.bypass);
            }
        }
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        if self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.tray_hidden = true;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.tray_hidden = false;
        ctx.request_repaint();
    }

    fn handle_tray_actions(&mut self, actions: Vec<TrayAction>, ctx: &egui::Context) {
        for action in actions {
            match action {
                TrayAction::Show => {
                    self.show_window(ctx);
                }
                TrayAction::ToggleBypass => {
                    self.config.bypass = !self.config.bypass;
                    self.shared.apply(&self.config);
                    let _ = save_config(&self.config);
                    self.dirty = false;
                    self.last_save = Instant::now();
                }
                TrayAction::Preset(i) => {
                    if let Some((name, cfg)) = self.factory.get(i).cloned() {
                        self.apply_preset(&cfg, name);
                        let _ = save_config(&self.config);
                        self.dirty = false;
                        self.last_save = Instant::now();
                    }
                }
                TrayAction::Exit => {
                    let _ = save_config(&self.config);
                    self.exit_requested = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.sync_tray_mode();
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        if self.tray.is_some() {
            let actions = self.tray.as_mut().unwrap().poll();
            if !actions.is_empty() {
                let ctx_clone = ctx.clone();
                self.handle_tray_actions(actions, &ctx_clone);
                return;
            }
        }
        self.sync_tray_mode();
    }

    fn draw_background(&self, ui: &egui::Ui) {
        let rect = ui.ctx().content_rect();
        if rect.width() < 10.0 || rect.height() < 10.0 {
            return;
        }
        let t = ui.ctx().input(|i| i.time);
        let mesh = aurora_mesh(rect, t, self.bg_energy, self.bg_warm, self.bg_bypass, &self.bg_grain);
        let painter = ui.ctx().layer_painter(egui::LayerId::background());
        painter.add(egui::Shape::mesh(std::sync::Arc::new(mesh)));
    }

    fn draw_resize_handles(&self, ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let thickness = 5.0f32;
        let top_inset = 36.0f32;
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
}

impl VoiceApp {
    fn titlebar(&mut self, ui: &mut egui::Ui) {
        let title_ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 2.0);
            let (logo_rect, _logo_resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
            let logo_painter = ui.painter();
            logo_painter.rect_filled(logo_rect, 5.0, egui::Color32::from_rgb(56, 189, 248));
            logo_painter.text(logo_rect.center(), egui::Align2::CENTER_CENTER, "M", egui::FontId::monospace(13.0), egui::Color32::from_rgb(9, 10, 15));
            ui.label(egui::RichText::new("MICGOVORIK").size(15.0).strong().color(egui::Color32::from_rgb(241, 245, 249)));
            let main_bad = self.engine.in_error.load(Ordering::Relaxed) || self.engine.out_error.load(Ordering::Relaxed);
            let has_error = !self.engine.last_error.is_empty();
            let mon_issue = self.engine.mon_error.load(Ordering::Relaxed) || has_error;
            let (badge_text, badge_color, hover_text) = if main_bad {
                ("Ошибка потока", egui::Color32::from_rgb(248, 113, 113), if has_error { self.engine.last_error.clone() } else { String::from("Основной поток завершён с ошибкой: устройство отключено или изменено") })
            } else if !self.engine.main_ok {
                if has_error {
                    ("Ошибка устройства", egui::Color32::from_rgb(248, 113, 113), self.engine.last_error.clone())
                } else {
                    ("Остановлен", egui::Color32::from_rgb(148, 163, 184), self.status_message.clone())
                }
            } else if mon_issue {
                ("48 kHz • Активен", egui::Color32::from_rgb(52, 211, 153), self.engine.last_error.clone())
            } else {
                ("48 kHz • Активен", egui::Color32::from_rgb(52, 211, 153), self.status_message.clone())
            };
            let (badge_rect, badge_resp) = ui.allocate_exact_size(egui::vec2(150.0, 24.0), egui::Sense::hover());
            let badge_painter = ui.painter();
            badge_painter.rect_filled(badge_rect, 12.0, egui::Color32::from_rgba_unmultiplied(badge_color.r(), badge_color.g(), badge_color.b(), 36));
            badge_painter.rect_stroke(badge_rect, 12.0, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(badge_color.r(), badge_color.g(), badge_color.b(), 170)), egui::StrokeKind::Inside);
            badge_painter.text(badge_rect.center(), egui::Align2::CENTER_CENTER, badge_text, egui::FontId::proportional(12.0), badge_color);
            badge_resp.on_hover_text(hover_text);
            let drag_w = (ui.available_width() - 252.0).max(40.0);
            let (_drag_rect, drag_resp) = ui.allocate_exact_size(egui::vec2(drag_w, 34.0), egui::Sense::click_and_drag());
            if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                title_ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag_resp.double_clicked() {
                self.maximized = !self.maximized;
                let maximized_now = self.maximized;
                title_ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(maximized_now));
            }
            let bypass_fill = if self.config.bypass { egui::Color32::from_rgb(190, 60, 50) } else { egui::Color32::from_rgb(30, 34, 48) };
            let bypass_text = if self.config.bypass { egui::Color32::from_rgb(248, 250, 252) } else { egui::Color32::from_rgb(203, 213, 225) };
            if ui.add(egui::Button::new(egui::RichText::new("BYPASS").size(12.0).strong().color(bypass_text)).fill(bypass_fill)).on_hover_text("Обход всей обработки звука").clicked() {
                self.config.bypass = !self.config.bypass;
                self.dirty = true;
            }
            if icon_button(ui, 0, "Свернуть в трей") {
                self.hide_to_tray(&title_ctx);
            }
            if icon_button(ui, 1, "Развернуть / восстановить") {
                self.maximized = !self.maximized;
                let maximized_now = self.maximized;
                title_ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(maximized_now));
            }
            if icon_button(ui, 2, "Закрыть (в трей)") {
                self.hide_to_tray(&title_ctx);
            }
        });
        ui.add_space(6.0);
    }

    fn devices_presets_panel(&mut self, ui: &mut egui::Ui) {
        panel(ui, |ui| {
            let mut load_idx: Option<usize> = None;
            let mut delete_idx: Option<usize> = None;
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
            let total_w = ui.available_width();
            let combo_w = ((total_w - 430.0) / 3.0).clamp(150.0, 280.0);
            ui.horizontal(|ui| {
                if device_combo(ui, "input_dev", "Микрофон", &self.input_devices, &mut self.config.input_device, combo_w) {
                    self.needs_restart = true;
                    self.dirty = true;
                }
                if device_combo(ui, "output_dev", "Основной выход", &self.output_devices, &mut self.config.output_device, combo_w) {
                    self.needs_restart = true;
                    self.dirty = true;
                }
                if device_combo(ui, "monitor_dev", "Мониторинг", &self.output_devices, &mut self.config.monitor_device, combo_w) {
                    self.needs_restart = true;
                    self.dirty = true;
                }
                ui.horizontal(|ui| {
                    if module_switch(ui, &mut self.config.monitor_enabled) {
                        self.dirty = true;
                        self.needs_restart = true;
                    }
                    let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(64.0, 18.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, "Слушать", egui::FontId::proportional(12.0), egui::Color32::from_rgb(148, 163, 184));
                });
                if ui.add(egui::Button::new(egui::RichText::new("Перезапуск").size(12.5).color(egui::Color32::from_rgb(248, 250, 252))).fill(egui::Color32::from_rgb(30, 34, 48))).on_hover_text("Перезапустить аудиодвижок").clicked() {
                    self.restart_engine();
                }
                if ui.add(egui::Button::new(egui::RichText::new("Обновить").size(12.5).color(egui::Color32::from_rgb(203, 213, 225))).fill(egui::Color32::from_rgb(30, 34, 48))).on_hover_text("Обновить список устройств").clicked() {
                    let (ins, outs) = enumerate_devices();
                    self.input_devices = ins;
                    self.output_devices = outs;
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    for row in 0..2 {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                            if row == 0 {
                                ui.label(egui::RichText::new("Пресеты:").size(12.5).strong().color(egui::Color32::from_rgb(226, 232, 240)));
                            } else {
                                ui.allocate_exact_size(egui::vec2(62.0, 24.0), egui::Sense::hover());
                            }
                            for i in (row * 5)..((row + 1) * 5) {
                                if i >= self.factory.len() {
                                    break;
                                }
                                let (name, cfg_clone) = {
                                    let (n, c) = &self.factory[i];
                                    (*n, c.clone())
                                };
                                let is_active = {
                                    let mut cur = self.config.clone();
                                    cur.input_device = None;
                                    cur.output_device = None;
                                    cur.monitor_device = None;
                                    cur.viz_mode = 0;
                                    let mut want = cfg_clone.clone();
                                    want.viz_mode = 0;
                                    cur == want
                                };
                                let btn_fill = if is_active { egui::Color32::from_rgb(56, 189, 248) } else { egui::Color32::from_rgb(30, 34, 48) };
                                let btn_text = if is_active { egui::Color32::from_rgb(9, 10, 15) } else { egui::Color32::from_rgb(226, 232, 240) };
                                if ui.add(egui::Button::new(egui::RichText::new(name).size(11.5).color(btn_text)).fill(btn_fill)).clicked() {
                                    self.apply_preset(&cfg_clone, name);
                                }
                            }
                        });
                    }
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    if !self.user_presets.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Мои:").size(12.0).color(egui::Color32::from_rgb(148, 163, 184)));
                            for (i, preset) in self.user_presets.iter().enumerate() {
                                if ui.add(egui::Button::new(egui::RichText::new(preset.name.as_str()).size(12.0).color(egui::Color32::from_rgb(248, 250, 252))).fill(egui::Color32::from_rgb(30, 34, 48))).on_hover_text("Загрузить пользовательский пресет").clicked() {
                                    load_idx = Some(i);
                                }
                                if ui.button("×").on_hover_text("Удалить пресет").clicked() {
                                    delete_idx = Some(i);
                                }
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text("Имя пресета").desired_width(150.0));
                        if ui.add(egui::Button::new(egui::RichText::new("Сохранить").size(12.5).strong().color(egui::Color32::from_rgb(9, 10, 15))).fill(egui::Color32::from_rgb(56, 189, 248))).on_hover_text("Сохранить текущий набор как пользовательский пресет").clicked() {
                            self.save_current_preset();
                        }
                    });
                });
            });
            if let Some(i) = load_idx {
                if let Some(p) = self.user_presets.get(i) {
                    let cfg_clone = p.config.clone();
                    let name_clone = p.name.clone();
                    self.apply_preset(&cfg_clone, &name_clone);
                }
            }
            if let Some(i) = delete_idx {
                self.delete_user_preset(i);
            }
            if self.needs_restart {
                ui.colored_label(egui::Color32::from_rgb(250, 204, 21), "Изменения устройств вступят в силу после перезапуска движка.");
            }
            if !self.engine.last_error.is_empty() {
                let err_text = self.engine.last_error.clone();
                if self.engine.main_ok {
                    ui.colored_label(egui::Color32::from_rgb(250, 204, 21), "Некритичная ошибка (мониторинг) — наведите для деталей").on_hover_text(err_text);
                } else {
                    ui.colored_label(egui::Color32::from_rgb(248, 113, 113), "Ошибка аудиоустройства — наведите для деталей").on_hover_text(err_text);
                }
            }
            if !self.preset_message.is_empty() {
                ui.label(egui::RichText::new(self.preset_message.as_str()).size(11.5).color(egui::Color32::from_rgb(148, 163, 184)));
            }
        });
        ui.add_space(8.0);
    }

    fn studio_card(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        panel(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0);
            let w = ui.available_width();
            if card_header(ui, "Вход и шумоподавление", Some(&mut self.config.noise_enabled), w) {
                self.dirty = true;
            }
            if track_slider(ui, "input_gain", &mut self.config.input_gain_db, -12.0..=36.0, 0.0, "Input Gain", "dB", w) {
                self.dirty = true;
            }
            let mut mix_pct = self.config.noise_mix * 100.0;
            if track_slider(ui, "noise_mix", &mut mix_pct, 0.0..=100.0, 100.0, "RNNoise Mix", "%", w) {
                self.config.noise_mix = (mix_pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            if track_slider(ui, "hp_freq", &mut self.config.hp_freq, 40.0..=160.0, 80.0, "High-Pass", "Hz", w) {
                self.dirty = true;
            }
            ui.horizontal(|ui| {
                if module_switch(ui, &mut self.config.agc_enabled) {
                    self.dirty = true;
                }
                ui.label(egui::RichText::new("AGC").size(12.5).strong().color(egui::Color32::from_rgb(203, 213, 225)));
                let avail = ui.available_width();
                let (rect, _resp) = ui.allocate_exact_size(egui::vec2(avail.max(40.0), 18.0), egui::Sense::hover());
                let text = format!("{:+.1} dB", self.agc_display_db);
                ui.painter().with_clip_rect(rect).text(rect.right_center(), egui::Align2::RIGHT_CENTER, text, egui::FontId::monospace(12.0), egui::Color32::from_rgb(56, 189, 248));
            });
            if track_slider(ui, "agc_target", &mut self.config.agc_target_db, -24.0..=-6.0, -14.0, "Целевой уровень", "dBFS", w) {
                self.dirty = true;
            }
            if track_slider(ui, "gate_thr", &mut self.config.gate_threshold_db, -70.0..=-10.0, -45.0, "Gate Threshold", "dB", w) {
                self.dirty = true;
            }
        });
        panel(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0);
            let w = ui.available_width();
            let mut eq_on = self.config.low_shelf_enabled || self.config.mid_enabled || self.config.high_shelf_enabled;
            if card_header(ui, "3-Band EQ", Some(&mut eq_on), w) {
                self.config.low_shelf_enabled = eq_on;
                self.config.mid_enabled = eq_on;
                self.config.high_shelf_enabled = eq_on;
                self.dirty = true;
            }
            if track_slider(ui, "eq_low", &mut self.config.low_shelf_gain_db, -15.0..=15.0, 0.0, "Low Shelf", "dB", w) {
                self.dirty = true;
            }
            if track_slider(ui, "eq_mid_freq", &mut self.config.mid_freq, 400.0..=2500.0, 1000.0, "Mid Freq", "Hz", w) {
                self.dirty = true;
            }
            if track_slider(ui, "eq_mid_gain", &mut self.config.mid_gain_db, -15.0..=15.0, 0.0, "Mid Gain", "dB", w) {
                self.dirty = true;
            }
            if track_slider(ui, "eq_high", &mut self.config.high_shelf_gain_db, -15.0..=15.0, 0.0, "High Shelf", "dB", w) {
                self.dirty = true;
            }
        });
        panel(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0);
            let w = ui.available_width();
            if card_header(ui, "Компрессор и лимитер", Some(&mut self.config.comp_enabled), w) {
                self.dirty = true;
            }
            if track_slider(ui, "comp_thr", &mut self.config.comp_threshold_db, -36.0..=0.0, -18.0, "Threshold", "dB", w) {
                self.dirty = true;
            }
            if track_slider(ui, "comp_ratio", &mut self.config.comp_ratio, 1.0..=20.0, 4.0, "Ratio", ":1", w) {
                self.dirty = true;
            }
            if track_slider(ui, "comp_makeup", &mut self.config.comp_makeup_db, 0.0..=24.0, 0.0, "Makeup Gain", "dB", w) {
                self.dirty = true;
            }
            gr_bar(ui, self.gr_display_db);
        });
    }

    fn monitor_card(&mut self, ui: &mut egui::Ui) {
        card(ui, "Визуализация и мониторинг", |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
            vu_bar(ui, "Вход", self.vu_in_db, self.vu_in_peak);
            vu_bar(ui, "Выход", self.vu_out_db, self.vu_out_peak);
            ui.horizontal(|ui| {
                lamp(ui, self.gate_lamp, "Gate", egui::Color32::from_rgb(74, 222, 128));
                ui.add_space(12.0);
                lamp(ui, self.vad_level > 0.5, "RNNoise", egui::Color32::from_rgb(56, 189, 248));
            });
            ui.horizontal(|ui| {
                let modes = ["Спектр", "Осциллограмма", "Комбо"];
                for (i, name) in modes.iter().enumerate() {
                    let selected = (self.config.viz_mode as usize) == i;
                    let fill = if selected { egui::Color32::from_rgb(56, 189, 248) } else { egui::Color32::from_rgb(30, 34, 48) };
                    let text_col = if selected { egui::Color32::from_rgb(9, 10, 15) } else { egui::Color32::from_rgb(203, 213, 225) };
                    if ui.add(egui::Button::new(egui::RichText::new(*name).size(12.5).color(text_col)).fill(fill)).clicked() {
                        self.config.viz_mode = i as u32;
                        self.dirty = true;
                    }
                }
            });
            match self.config.viz_mode {
                1 => {
                    let (wrect, _wresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 120.0), egui::Sense::hover());
                    let inner = egui::Rect::from_min_size(egui::pos2(wrect.left() + 8.0, wrect.top()), egui::vec2((wrect.width() - 16.0).max(10.0), wrect.height()));
                    draw_waveform(ui.painter(), inner, &self.wave_in.clone(), &self.wave_out.clone());
                }
                2 => {
                    let (wrect, _wresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 145.0), egui::Sense::hover());
                    let spec_full = egui::Rect::from_min_size(wrect.min, egui::vec2(wrect.width(), wrect.height() * 0.58));
                    let spec_rect = egui::Rect::from_min_size(egui::pos2(spec_full.left() + 8.0, spec_full.top()), egui::vec2((spec_full.width() - 16.0).max(10.0), spec_full.height()));
                    draw_spectrum(ui.painter(), spec_rect, &self.fft.levels.clone(), &self.fft.peaks.clone(), &self.fft_in.levels.clone());
                    let wave_rect = egui::Rect::from_min_size(egui::pos2(wrect.left() + 8.0, spec_full.bottom() + 6.0), egui::vec2((wrect.width() - 16.0).max(10.0), wrect.height() * 0.36));
                    draw_waveform(ui.painter(), wave_rect, &self.wave_in.clone(), &self.wave_out.clone());
                }
                _ => {
                    let (wrect, _wresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 130.0), egui::Sense::hover());
                    let spec_rect = egui::Rect::from_min_size(egui::pos2(wrect.left() + 8.0, wrect.top()), egui::vec2((wrect.width() - 16.0).max(10.0), wrect.height()));
                    draw_spectrum(ui.painter(), spec_rect, &self.fft.levels.clone(), &self.fft.peaks.clone(), &self.fft_in.levels.clone());
                }
            }
        });
    }

    fn creative_card(&mut self, ui: &mut egui::Ui) {
        card(ui, "Творческие эффекты", |ui| {
            let card_w = ((ui.available_width() - 10.0) * 0.5).max(160.0);
            let content_w = (card_w - 20.0).max(60.0);
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
            ui.horizontal(|ui| {
                panel(ui, |ui| {
                    ui.set_width(content_w);
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    ui.spacing_mut().slider_width = (card_w - 24.0).max(80.0);
                    if card_header(ui, "Питч-шифтер", Some(&mut self.config.pitch_enabled), content_w) {
                        self.dirty = true;
                    }
                    if track_slider(ui, "pitch_shift", &mut self.config.pitch_semitones, -12.0..=12.0, 0.0, "Сдвиг", "ст.", content_w) {
                        self.dirty = true;
                    }
                    let mut mix_pct = self.config.pitch_mix * 100.0;
                    if track_slider(ui, "pitch_mix", &mut mix_pct, 0.0..=100.0, 100.0, "Mix", "%", content_w) {
                        self.config.pitch_mix = (mix_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                });
                panel(ui, |ui| {
                    ui.set_width(content_w);
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    ui.spacing_mut().slider_width = (card_w - 24.0).max(80.0);
                    if card_header(ui, "Сатурация", Some(&mut self.config.saturation_enabled), content_w) {
                        self.dirty = true;
                    }
                    let mut drive_pct = self.config.saturation_drive * 100.0;
                    if track_slider(ui, "sat_drive", &mut drive_pct, 0.0..=100.0, 35.0, "Drive", "%", content_w) {
                        self.config.saturation_drive = (drive_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                    let mut smix_pct = self.config.saturation_mix * 100.0;
                    if track_slider(ui, "sat_mix", &mut smix_pct, 0.0..=100.0, 60.0, "Mix", "%", content_w) {
                        self.config.saturation_mix = (smix_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                });
            });
            ui.horizontal(|ui| {
                panel(ui, |ui| {
                    ui.set_width(content_w);
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    ui.spacing_mut().slider_width = (card_w - 24.0).max(80.0);
                    if card_header(ui, "Рация + Roger Beep", Some(&mut self.config.radio_enabled), content_w) {
                        self.dirty = true;
                    }
                    let mut rdrive_pct = self.config.radio_drive * 100.0;
                    if track_slider(ui, "radio_drive", &mut rdrive_pct, 0.0..=100.0, 60.0, "Drive", "%", content_w) {
                        self.config.radio_drive = (rdrive_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                    let mut rmix_pct = self.config.radio_mix * 100.0;
                    if track_slider(ui, "radio_mix", &mut rmix_pct, 0.0..=100.0, 80.0, "Mix", "%", content_w) {
                        self.config.radio_mix = (rmix_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                    ui.horizontal(|ui| {
                        if module_switch(ui, &mut self.config.radio_noise) {
                            self.dirty = true;
                        }
                        ui.label(egui::RichText::new("Шум").size(12.0).color(egui::Color32::from_rgb(203, 213, 225)));
                        ui.add_space(8.0);
                        if module_switch(ui, &mut self.config.radio_roger) {
                            self.dirty = true;
                        }
                        ui.label(egui::RichText::new("Beep").size(12.0).color(egui::Color32::from_rgb(203, 213, 225)));
                    });
                });
                panel(ui, |ui| {
                    ui.set_width(content_w);
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    ui.spacing_mut().slider_width = (card_w - 24.0).max(80.0);
                    if card_header(ui, "Реверберация", Some(&mut self.config.reverb_enabled), content_w) {
                        self.dirty = true;
                    }
                    let mut room_pct = self.config.reverb_room_size * 100.0;
                    if track_slider(ui, "reverb_room", &mut room_pct, 0.0..=100.0, 50.0, "Room Size", "%", content_w) {
                        self.config.reverb_room_size = (room_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                    let mut damp_pct = self.config.reverb_damping * 100.0;
                    if track_slider(ui, "reverb_damp", &mut damp_pct, 0.0..=100.0, 50.0, "Damping", "%", content_w) {
                        self.config.reverb_damping = (damp_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                    let mut vmix_pct = self.config.reverb_mix * 100.0;
                    if track_slider(ui, "reverb_mix", &mut vmix_pct, 0.0..=100.0, 25.0, "Mix", "%", content_w) {
                        self.config.reverb_mix = (vmix_pct / 100.0).clamp(0.0, 1.0);
                        self.dirty = true;
                    }
                });
            });
        });
    }
}

impl eframe::App for VoiceApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_tray(ctx);
        if self.tray_hidden {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
        self.poll_tray(ui.ctx());
        if ui.ctx().input(|i| i.viewport().close_requested()) && !self.exit_requested {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ui.ctx());
        }
        self.poll();
        self.draw_background(ui);
        self.draw_resize_handles(ui.ctx());
        egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::from_rgba_unmultiplied(0, 0, 0, 0)).inner_margin(egui::Margin::same(10))).show(ui, |ui| {
            self.titlebar(ui);
            self.devices_presets_panel(ui);
            let total_w = ui.available_width();
            let left_w = (total_w * 0.36).max(320.0);
            let right_w = (total_w - left_w - 12.0).max(320.0);
            let avail_h = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    egui::ScrollArea::vertical().id_salt("left_col_scroll").max_height(avail_h).show(ui, |ui| {
                        
                        self.studio_card(ui);
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    egui::ScrollArea::vertical().id_salt("right_col_scroll").max_height(avail_h).show(ui, |ui| {
                        self.monitor_card(ui);
                        self.creative_card(ui);
                    });
                });
            });
            self.shared.apply(&self.config);
            if self.dirty && self.last_save.elapsed() >= Duration::from_millis(500) {
                let _ = save_config(&self.config);
                self.dirty = false;
                self.last_save = Instant::now();
            }
        });
    }
}
