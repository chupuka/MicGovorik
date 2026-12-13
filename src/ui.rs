use crate::audio::{enumerate_devices, is_vbcable_input_device, pick_vbcable_input, AudioEngine};
use crate::state::{config_path, factory_presets, linear_to_db, load_config, load_user_presets, save_config, save_user_presets, Config, Meters, SharedParams, UserPreset};
use crate::tray::{TrayAction, TrayController};
use crate::soundpad::{HotkeyTarget, PadControl, PadStatus, PlayMode};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const C_BG: egui::Color32 = egui::Color32::from_rgb(16, 18, 29);
const C_SURFACE: egui::Color32 = egui::Color32::from_rgb(26, 32, 50);
const C_SURFACE2: egui::Color32 = egui::Color32::from_rgb(21, 26, 43);
const C_BORDER: egui::Color32 = egui::Color32::from_rgb(42, 51, 80);
const C_TEXT: egui::Color32 = egui::Color32::from_rgb(232, 237, 247);
const C_SOFT: egui::Color32 = egui::Color32::from_rgb(199, 208, 224);
const C_MUTED: egui::Color32 = egui::Color32::from_rgb(154, 166, 190);
const C_WHITE: egui::Color32 = egui::Color32::from_rgb(240, 244, 252);
const C_UV: egui::Color32 = egui::Color32::from_rgb(139, 124, 246);
const C_UV_DEEP: egui::Color32 = egui::Color32::from_rgb(109, 94, 224);
const C_UV_LIGHT: egui::Color32 = egui::Color32::from_rgb(167, 155, 250);
const C_MINT: egui::Color32 = egui::Color32::from_rgb(82, 217, 168);
const C_AMBER: egui::Color32 = egui::Color32::from_rgb(232, 185, 90);
const C_RED: egui::Color32 = egui::Color32::from_rgb(229, 83, 75);
const C_RED_DARK: egui::Color32 = egui::Color32::from_rgb(150, 48, 44);
const C_ON_UV: egui::Color32 = egui::Color32::from_rgb(20, 18, 44);
const C_DIM: egui::Color32 = egui::Color32::from_rgb(86, 97, 124);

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
    soundpad: Arc<PadControl>,
    sp_selected: usize,
    sp_capture: Option<HotkeyTarget>,
    sp_name: String,
    sp_icon: String,
    sp_message: String,
    tab: u8,
    last_poll: Option<Instant>,
    sp_featured: Option<usize>,
    sp_prev_active: [bool; 16],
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
            head_painter.text(head_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_MUTED);
            let span = (*range.end() - *range.start()).max(0.001);
            let text = slider_value_text(*value, span, suffix);
            head_painter.text(head_rect.right_center(), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
            let (track_rect, resp) = ui.allocate_exact_size(egui::vec2(w, 16.0), egui::Sense::click_and_drag());
            let min = *range.start();
            let max = *range.end();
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
            if resp.has_focus() {
                let (left, right, home, end, page_down, page_up, fine_key) = ui.ctx().input(|i| {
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
                if end { new_v = max; }
                new_v = new_v.clamp(min, max);
                if new_v != *value {
                    *value = new_v;
                    changed = true;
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
                    ui.ctx().input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
                }
            }
            let frac = ((*value - min) / span).clamp(0.0, 1.0);
            let painter = ui.painter();
            let cy = track_rect.center().y;
            let track = egui::Rect::from_min_size(egui::pos2(track_rect.left(), cy - 2.0), egui::vec2(track_rect.width(), 4.0));
            painter.rect_filled(track, 2.0, C_SURFACE);
            painter.rect_stroke(track, 2.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
            let filled_w = track.width() * frac;
            if filled_w > 3.0 {
                let filled = egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 4.0));
                painter.rect_filled(filled, 2.0, C_UV);
            }
            let hx = (track.left() + filled_w).clamp(track.left() + 5.0, track.right() - 5.0);
            let thumb = egui::Rect::from_center_size(egui::pos2(hx, cy), egui::vec2(10.0, 14.0));
            painter.rect_filled(thumb, 3.0, C_WHITE);
            painter.rect_stroke(thumb, 3.0, egui::Stroke::new(1.0, C_UV), egui::StrokeKind::Inside);
            if resp.hovered() {
                painter.rect_stroke(track, 2.0, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(139, 124, 246, 160)), egui::StrokeKind::Inside);
            }
            if resp.has_focus() {
                painter.rect_stroke(track_rect.expand(2.0), 4.0, egui::Stroke::new(1.5, C_UV_LIGHT), egui::StrokeKind::Inside);
            }
            resp.on_hover_text(format!("{label}: {text} · колесо — с Ctrl, Shift — точно, стрелки — после клика"));
        });
    });
    changed
}

fn icon_button(ui: &mut egui::Ui, kind: u8, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 28.0), egui::Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        let fill = if kind == 2 { C_RED_DARK } else { C_SURFACE };
        painter.rect_filled(rect, 6.0, fill);
    }
    let cx = rect.center().x;
    let cy = rect.center().y;
    let stroke = egui::Stroke::new(1.6, C_TEXT);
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
        painter.rect_filled(rect.expand(2.0), 6.0, egui::Color32::from_rgba_unmultiplied(139, 124, 246, (70.0 * anim) as u8));
    }
    painter.rect_filled(rect, 4.0, mixc(egui::Color32::from_rgb(30, 36, 54), C_UV, anim));
    painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, mixc(C_BORDER, C_UV, anim)), egui::StrokeKind::Inside);
    let knob_x = rect.left() + 3.0 + anim * (rect.width() - 18.0);
    let knob = egui::Rect::from_min_size(egui::pos2(knob_x, rect.center().y - 6.0), egui::vec2(12.0, 12.0));
    painter.rect_filled(knob, 3.0, C_WHITE);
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
            ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(11.5), C_MUTED);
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

fn vu_update(cur: f32, peak_db: f32, dt: f32) -> f32 {
    let decayed = cur - 54.0 * dt.max(0.0);
    let v = if peak_db > decayed { peak_db } else { decayed };
    v.clamp(-60.0, 0.0)
}

fn vu_bar(ui: &mut egui::Ui, label: &str, db: f32, peak_db: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(54.0, 18.0), egui::Sense::hover());
        ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_MUTED);
        let bar_w = (ui.available_width() - 64.0).max(80.0);
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(bar_w, 18.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, C_BG);
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, C_SURFACE), egui::StrokeKind::Inside);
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
                C_SURFACE
            } else if t > 0.88 {
                C_RED
            } else if t > 0.72 {
                C_AMBER
            } else {
                C_MINT
            };
            painter.rect_filled(seg, 2.0, col);
        }
        let peak_frac = ((peak_db + 60.0) / 60.0).clamp(0.0, 1.0);
        let px = rect.left() + 3.0 + peak_frac * (rect.width() - 6.0);
        painter.line_segment([egui::pos2(px, rect.top() - 1.0), egui::pos2(px, rect.bottom() + 1.0)], egui::Stroke::new(2.0, C_WHITE));
        let (value_rect, _value_resp) = ui.allocate_exact_size(egui::vec2(56.0, 18.0), egui::Sense::hover());
        let text = format!("{db:.1} dB");
        ui.painter().with_clip_rect(value_rect).text(value_rect.right_center(), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
    });
}

fn gr_bar(ui: &mut egui::Ui, gr_db: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(104.0, 18.0), egui::Sense::hover());
        ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, "Gain Reduction", egui::FontId::proportional(12.0), C_MUTED);
        let bar_w = (ui.available_width() - 64.0).max(80.0);
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(bar_w, 18.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, C_BG);
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, C_SURFACE), egui::StrokeKind::Inside);
        let segments = 24usize;
        let gap = 3.0f32;
        let seg_w = (rect.width() - gap * ((segments - 1) as f32)) / (segments as f32);
        let frac = ((-gr_db) / 24.0).clamp(0.0, 1.0);
        let lit = (frac * (segments as f32)) as usize;
        for i in 0..segments {
            let x = rect.left() + 3.0 + (i as f32) * (seg_w + gap);
            let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), egui::vec2(seg_w, rect.height() - 6.0));
            let t = i as f32 / ((segments - 1) as f32);
            let col = if i < lit { mixc(C_AMBER, C_RED, t) } else { C_SURFACE };
            painter.rect_filled(seg, 2.0, col);
        }
        let (value_rect, _value_resp) = ui.allocate_exact_size(egui::vec2(56.0, 18.0), egui::Sense::hover());
        let text = format!("{gr_db:.1} dB");
        ui.painter().with_clip_rect(value_rect).text(value_rect.right_center(), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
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
            painter.circle_filled(rect.center(), 5.0, C_DIM);
        }
        ui.label(egui::RichText::new(label).size(12.0).color(C_SOFT));
    });
}

fn route_chip(ui: &mut egui::Ui, label: &str, state: u8, tip: &str) {
    let color = match state {
        1 => C_MINT,
        2 => C_AMBER,
        3 => C_RED,
        _ => C_DIM,
    };
    let text_color = if state == 0 { C_MUTED } else { C_SOFT };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(5.0, 0.0);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, color);
        resp.on_hover_text(tip.to_owned());
        let resp2 = ui.label(egui::RichText::new(label).size(11.5).color(text_color));
        resp2.on_hover_text(tip.to_owned());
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
    draw_mirrored(painter, rect, output, C_MINT, C_UV_DEEP, 240);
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
    let top_base = egui::Color32::from_rgb(13, 15, 26);
    let bot_base = mixc(egui::Color32::from_rgb(16, 18, 29), egui::Color32::from_rgb(22, 17, 28), warm);
    let top = mixc(top_base, egui::Color32::from_rgb(17, 18, 24), bypass);
    let bot = mixc(bot_base, egui::Color32::from_rgb(20, 20, 26), bypass);
    let corner_cols = [
        egui::Color32::from_rgb(96, 84, 196),
        egui::Color32::from_rgb(38, 120, 110),
        egui::Color32::from_rgb(30, 112, 98),
        egui::Color32::from_rgb(84, 64, 168),
    ];
    let warm_cols = [
        egui::Color32::from_rgb(112, 84, 46),
        egui::Color32::from_rgb(100, 72, 48),
        egui::Color32::from_rgb(92, 66, 50),
        egui::Color32::from_rgb(114, 86, 54),
    ];
    let grey_cols = [
        egui::Color32::from_rgb(52, 54, 62),
        egui::Color32::from_rgb(48, 50, 60),
        egui::Color32::from_rgb(44, 46, 54),
        egui::Color32::from_rgb(56, 54, 62),
    ];
    let mut corners = corner_cols;
    for k in 0..4 {
        corners[k] = mixc(mixc(corner_cols[k], warm_cols[k], warm * 0.7), grey_cols[k], bypass);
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
        .fill(egui::Color32::from_rgba_unmultiplied(20, 24, 41, 238))
        .stroke(egui::Stroke::new(1.0, C_SURFACE))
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
        ui.painter().with_clip_rect(rect).text(rect.left_center(), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), C_TEXT);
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
    plan: Arc<dyn rustfft::Fft<f32>>,
    window: Vec<f32>,
    buffer: Vec<rustfft::num_complex::Complex<f32>>,
    scratch: Vec<rustfft::num_complex::Complex<f32>>,
    bin_map: Vec<(usize, usize)>,
    sample_rate: u32,
    levels: Vec<f32>,
    peaks: Vec<f32>,
    peak_holds: Vec<f32>,
}

impl FftAnalyzer {
    fn new() -> Self {
        let mut planner = rustfft::FftPlanner::new();
        let plan = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = plan.get_inplace_scratch_len();
        let window: Vec<f32> = (0..FFT_SIZE).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * (i as f32) / ((FFT_SIZE - 1) as f32)).cos()).collect();
        Self {
            plan,
            window,
            buffer: vec![rustfft::num_complex::Complex::new(0.0, 0.0); FFT_SIZE],
            scratch: vec![rustfft::num_complex::Complex::new(0.0, 0.0); scratch_len],
            bin_map: Self::build_bin_map(48000),
            sample_rate: 48000,
            levels: vec![0.0; SPECTRUM_BARS],
            peaks: vec![0.0; SPECTRUM_BARS],
            peak_holds: vec![0.0; SPECTRUM_BARS],
        }
    }

    fn build_bin_map(sample_rate: u32) -> Vec<(usize, usize)> {
        let rate = sample_rate.max(8000) as f32;
        let nyquist = rate * 0.5;
        let top = 16000.0f32.min(nyquist * 0.98);
        (0..SPECTRUM_BARS).map(|b| {
            let f0 = 60.0f32 * (top / 60.0).powf((b as f32) / (SPECTRUM_BARS as f32));
            let f1 = 60.0f32 * (top / 60.0).powf(((b + 1) as f32) / (SPECTRUM_BARS as f32));
            let bin0 = ((f0 / rate) * (FFT_SIZE as f32)) as usize;
            let bin1 = (((f1 / rate) * (FFT_SIZE as f32)) as usize).max(bin0 + 1).min(FFT_SIZE / 2);
            (bin0.min(FFT_SIZE / 2), bin1)
        }).collect()
    }

    fn process_with_scratch(&mut self, samples: &[f32], sample_rate: u32, dt: f32) {
        if sample_rate != self.sample_rate {
            self.sample_rate = sample_rate;
            self.bin_map = Self::build_bin_map(sample_rate);
        }
        let start = samples.len().saturating_sub(FFT_SIZE);
        for i in 0..FFT_SIZE {
            let s = if start + i < samples.len() { samples[start + i] } else { 0.0 };
            self.buffer[i] = rustfft::num_complex::Complex::new(s * self.window[i], 0.0);
        }
        self.plan.process_with_scratch(&mut self.buffer, &mut self.scratch);
        let mut targets = [0.0f32; SPECTRUM_BARS];
        for b in 0..SPECTRUM_BARS {
            let (bin0, bin1) = self.bin_map[b];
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
        let dt = dt.clamp(0.0, 0.1);
        let attack = 1.0 - (-30.0 * dt).exp();
        let fall = (-9.0 * dt).exp();
        for b in 0..SPECTRUM_BARS {
            let t = targets[b];
            if t > self.levels[b] {
                self.levels[b] += (t - self.levels[b]) * attack;
            } else {
                self.levels[b] = (self.levels[b] * fall).max(t);
            }
            if t >= self.peaks[b] {
                self.peaks[b] = t;
                self.peak_holds[b] = 0.45;
            } else if self.peak_holds[b] > 0.0 {
                self.peak_holds[b] = (self.peak_holds[b] - dt).max(0.0);
            } else {
                self.peaks[b] = (self.peaks[b] - 0.25 * dt).max(t);
            }
        }
    }
}


fn peak_update(cur: f32, peak_db: f32, timer: &mut f32, dt: f32) -> f32 {
    let v = if peak_db >= cur - 0.05 {
        *timer = 0.0;
        peak_db
    } else {
        *timer += dt;
        if *timer > 0.8 { (cur - 24.0 * dt).max(peak_db) } else { cur }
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
    let c_cyan = C_UV;
    let c_indigo = C_UV_DEEP;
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
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut config = load_config();
        let (input_devices, output_devices) = enumerate_devices();
        if !config_path().exists() {
            if config.output_device.is_none() {
                if let Some(picked) = pick_vbcable_input(&output_devices) {
                    config.output_device = Some(picked);
                }
            }
            let _ = save_config(&config);
        }
        let shared = Arc::new(SharedParams::new(&config));
        let meters = Arc::new(Meters::new());
        let mut engine = AudioEngine::new(shared.clone(), meters.clone());
        let soundpad = PadControl::new(cc.egui_ctx.clone());
        engine.set_pad_control(soundpad.clone());
        let mut status_message = match engine.start(config.input_device.as_deref(), config.output_device.as_deref(), config.monitor_device.as_deref()) {
            Ok(s) => s,
            Err(e) => format!("Ошибка запуска: {e}"),
        };
        if !soundpad.load_error().is_empty() {
            status_message = format!("{} | SoundPad: {}", status_message, soundpad.load_error());
        }
        let factory = factory_presets();
        let user_presets = load_user_presets();
        let tray_names: Vec<String> = factory.iter().map(|(n, _)| (*n).to_string()).collect();
        let tray = TrayController::new(&tray_names);
        let snap0 = soundpad.pad_snapshot(0);
        let sp_name0 = snap0.name.clone();
        let sp_icon0 = snap0.icon.clone();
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
            soundpad,
            sp_selected: 0,
            sp_capture: None,
            sp_name: sp_name0,
            sp_icon: sp_icon0,
            sp_message: String::new(),
            tab: 0,
            last_poll: None,
            sp_featured: None,
            sp_prev_active: [false; 16],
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
        let monitor_enabled = self.config.monitor_enabled;
        self.config = cfg.clone().sanitized();
        self.config.input_device = input_device;
        self.config.output_device = output_device;
        self.config.monitor_device = monitor_device;
        self.config.monitor_enabled = monitor_enabled;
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
        cfg.monitor_enabled = false;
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
        let now = Instant::now();
        let dt = self.last_poll.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.1);
        self.last_poll = Some(now);
        self.soundpad.poll();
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
        let energy_target = ((self.vu_out_db + 42.0) / 42.0).clamp(0.0, 1.0);
        self.bg_energy += (energy_target - self.bg_energy) * (1.0 - (-8.0 * dt).exp());
        let warm_target = if self.tray_mode() == 2 { 1.0 } else { 0.0 };
        self.bg_warm += (warm_target - self.bg_warm) * (1.0 - (-4.0 * dt).exp());
        let bypass_target = if self.config.bypass { 1.0 } else { 0.0 };
        self.bg_bypass += (bypass_target - self.bg_bypass) * (1.0 - (-6.0 * dt).exp());
        self.engine.drain_sink();
        self.fft.process_with_scratch(&self.wave_out, 48000, dt);
        let in_rate = self.engine.ui_input_rate;
        self.fft_in.process_with_scratch(&self.wave_in, in_rate, dt);
        self.sync_tray_mode();
    }

    fn update_featured(&mut self) {
        let active = self.soundpad.active_pads();
        let mut newly: Vec<usize> = Vec::new();
        for &pad in &active {
            if !self.sp_prev_active[pad] {
                newly.push(pad);
            }
        }
        if newly.len() == 1 {
            self.sp_featured = Some(newly[0]);
        }
        if let Some(f) = self.sp_featured {
            if !active.contains(&f) {
                self.sp_featured = newly.first().copied().or_else(|| active.first().copied());
            }
        }
        for i in 0..16 {
            self.sp_prev_active[i] = active.contains(&i);
        }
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
        self.last_poll = None;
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


    fn draw_resize_handles(&self, ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let thickness = 5.0f32;
        let top_inset = 92.0f32;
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
    fn top_panel(&mut self, ui: &mut egui::Ui) {
        let title_ctx = ui.ctx().clone();
        let active = self.soundpad.active_pads();
        let featured = self.sp_featured.filter(|p| active.contains(p)).or_else(|| active.first().copied());
        let featured_snap = featured.map(|p| self.soundpad.pad_snapshot(p));
        let total_voices = self.soundpad.total_active_voices();
        let others = active.len().saturating_sub(if featured.is_some() { 1 } else { 0 });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 2.0);
            let (logo_rect, _logo_resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
            let logo_painter = ui.painter();
            logo_painter.rect_filled(logo_rect, 5.0, C_UV);
            logo_painter.text(logo_rect.center(), egui::Align2::CENTER_CENTER, "M", egui::FontId::monospace(13.0), C_ON_UV);
            ui.label(egui::RichText::new("MICGOVORIK").size(15.0).strong().color(C_TEXT));
            let in_err = self.engine.in_error.load(Ordering::Relaxed);
            let out_err = self.engine.out_error.load(Ordering::Relaxed);
            let (badge_text, badge_color) = if in_err || out_err {
                ("Ошибка потока", C_RED)
            } else if self.engine.main_ok {
                ("В эфире", C_MINT)
            } else {
                ("Остановлен", C_MUTED)
            };
            let badge_tip = if self.engine.last_error.is_empty() { self.status_message.clone() } else { self.engine.last_error.clone() };
            let (badge_rect, badge_resp) = ui.allocate_exact_size(egui::vec2(132.0, 24.0), egui::Sense::hover());
            let badge_painter = ui.painter();
            badge_painter.rect_filled(badge_rect, 12.0, egui::Color32::from_rgba_unmultiplied(badge_color.r(), badge_color.g(), badge_color.b(), 36));
            badge_painter.rect_stroke(badge_rect, 12.0, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(badge_color.r(), badge_color.g(), badge_color.b(), 170)), egui::StrokeKind::Inside);
            badge_painter.text(badge_rect.center(), egui::Align2::CENTER_CENTER, badge_text, egui::FontId::proportional(12.0), badge_color);
            badge_resp.on_hover_text(badge_tip);
            let drag_w = (ui.available_width() - 118.0).max(32.0);
            let (_drag_rect, drag_resp) = ui.allocate_exact_size(egui::vec2(drag_w, 34.0), egui::Sense::click_and_drag());
            if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                title_ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag_resp.double_clicked() {
                self.maximized = !self.maximized;
                let maximized_now = self.maximized;
                title_ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(maximized_now));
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
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 2.0);
            for (idx, label) in [(0u8, "Микрофон (DSP)"), (1u8, "Саундпад")] {
                let selected = self.tab == idx;
                let fill = if selected { C_UV } else { C_SURFACE };
                let stroke_col = if selected { C_UV_LIGHT } else { C_BORDER };
                let text_col = if selected { C_ON_UV } else { C_SOFT };
                let resp = ui.add(egui::Button::new(egui::RichText::new(label).size(13.0).strong().color(text_col)).fill(fill).stroke(egui::Stroke::new(1.0, stroke_col)).corner_radius(6.0).min_size(egui::vec2(148.0, 32.0)));
                if resp.clicked() { self.tab = idx; }
            }
            let mini_w = 342.0;
            let (mini_rect, mini_resp) = ui.allocate_exact_size(egui::vec2(mini_w, 40.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(mini_rect, 7.0, C_SURFACE2);
            painter.rect_stroke(mini_rect, 7.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
            if let Some(snap) = &featured_snap {
                painter.circle_filled(egui::pos2(mini_rect.left() + 12.0, mini_rect.top() + 12.0), 4.0, C_MINT);
                let name_rect = egui::Rect::from_min_size(egui::pos2(mini_rect.left() + 22.0, mini_rect.top() + 4.0), egui::vec2(170.0, 15.0));
                painter.with_clip_rect(name_rect).text(name_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&snap.name, 20), egui::FontId::proportional(12.5), C_TEXT);
                if others > 0 {
                    let others_rect = egui::Rect::from_min_size(egui::pos2(mini_rect.right() - 190.0, mini_rect.top() + 4.0), egui::vec2(120.0, 15.0));
                    painter.with_clip_rect(others_rect).text(others_rect.right_center(), egui::Align2::RIGHT_CENTER, format!("+{others} ещё · {total_voices} гол."), egui::FontId::monospace(10.5), C_MUTED);
                }
                let track = egui::Rect::from_min_size(egui::pos2(mini_rect.left() + 22.0, mini_rect.bottom() - 10.0), egui::vec2(150.0, 4.0));
                painter.rect_filled(track, 2.0, C_SURFACE);
                let filled_w = track.width() * snap.progress.clamp(0.0, 1.0);
                if filled_w > 2.0 {
                    painter.rect_filled(egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 4.0)), 2.0, C_MINT);
                }
                let pct_rect = egui::Rect::from_min_size(egui::pos2(track.right() + 6.0, mini_rect.bottom() - 17.0), egui::vec2(42.0, 14.0));
                painter.with_clip_rect(pct_rect).text(pct_rect.left_center(), egui::Align2::LEFT_CENTER, format!("{:.0}%", snap.progress.clamp(0.0, 1.0) * 100.0), egui::FontId::monospace(10.5), C_MUTED);
                let stop_rect = egui::Rect::from_min_size(egui::pos2(mini_rect.right() - 58.0, mini_rect.center().y - 13.0), egui::vec2(50.0, 26.0));
                let stop_resp = ui.interact(stop_rect, ui.scope_id().with(("mini_stop", snap.index)), egui::Sense::click());
                let stop_fill = if stop_resp.hovered() { C_RED_DARK } else { C_SURFACE };
                painter.rect_filled(stop_rect, 6.0, stop_fill);
                painter.rect_stroke(stop_rect, 6.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
                painter.text(stop_rect.center(), egui::Align2::CENTER_CENTER, "Стоп", egui::FontId::proportional(11.5), C_WHITE);
                stop_resp.clone().on_hover_text(format!("Остановить пэд «{}»", snap.name));
                if stop_resp.clicked() {
                    self.soundpad.stop_pad(snap.index);
                }
                mini_resp.on_hover_text(format!("Пэд «{}»: прогресс {:.0}%, голосов на пэде {}, активных пэдов {}, всего голосов {}", snap.name, snap.progress.clamp(0.0, 1.0) * 100.0, snap.active_voices, active.len(), total_voices));
            } else {
                painter.with_clip_rect(mini_rect).text(egui::pos2(mini_rect.left() + 12.0, mini_rect.center().y), egui::Align2::LEFT_CENTER, "Активных пэдов нет", egui::FontId::proportional(12.0), C_MUTED);
                mini_resp.on_hover_text("Саундпад сейчас ничего не играет");
            }
            let stop_enabled = total_voices > 0 || !active.is_empty();
            let stop_fill = if stop_enabled { C_RED } else { C_SURFACE };
            let stop_text = if stop_enabled { C_WHITE } else { C_DIM };
            let stop_resp = ui.add_enabled(stop_enabled, egui::Button::new(egui::RichText::new("Стоп всё").size(12.5).strong().color(stop_text)).fill(stop_fill).stroke(egui::Stroke::new(1.0, C_RED_DARK)).corner_radius(6.0).min_size(egui::vec2(96.0, 32.0)));
            if stop_resp.clicked() {
                self.soundpad.stop_all();
            }
            stop_resp.on_hover_text(if stop_enabled { "Остановить все активные пэды" } else { "Нет активных пэдов" });
        });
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
                if device_combo(ui, "output_dev", "Выход в Discord (VB-CABLE)", &self.output_devices, &mut self.config.output_device, combo_w) {
                    self.needs_restart = true;
                    self.dirty = true;
                }
                if device_combo(ui, "monitor_dev", "Прослушка в наушники", &self.output_devices, &mut self.config.monitor_device, combo_w) {
                    self.needs_restart = true;
                    self.dirty = true;
                }
                ui.horizontal(|ui| {
                    if module_switch(ui, &mut self.config.monitor_enabled) {
                        self.dirty = true;
                    }
                    let (label_rect, _label_resp) = ui.allocate_exact_size(egui::vec2(64.0, 18.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(label_rect).text(label_rect.left_center(), egui::Align2::LEFT_CENTER, "Слушать", egui::FontId::proportional(12.0), C_MUTED);
                });
                if ui.add(egui::Button::new(egui::RichText::new("Перезапуск").size(12.5).color(C_WHITE)).fill(C_SURFACE)).on_hover_text("Перезапустить аудиодвижок").clicked() {
                    self.restart_engine();
                }
                if ui.add(egui::Button::new(egui::RichText::new("Обновить").size(12.5).color(C_SOFT)).fill(C_SURFACE)).on_hover_text("Обновить список устройств").clicked() {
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
                                ui.label(egui::RichText::new("Пресеты:").size(12.5).strong().color(C_TEXT));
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
                                    cur.monitor_enabled = false;
                                    cur.viz_mode = 0;
                                    let mut want = cfg_clone.clone();
                                    want.viz_mode = 0;
                                    cur == want
                                };
                                let btn_fill = if is_active { C_UV } else { C_SURFACE };
                                let btn_text = if is_active { C_ON_UV } else { C_TEXT };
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
                            ui.label(egui::RichText::new("Мои:").size(12.0).color(C_MUTED));
                            for (i, preset) in self.user_presets.iter().enumerate() {
                                if ui.add(egui::Button::new(egui::RichText::new(preset.name.as_str()).size(12.0).color(C_WHITE)).fill(C_SURFACE)).on_hover_text("Загрузить пользовательский пресет").clicked() {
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
                        if ui.add(egui::Button::new(egui::RichText::new("Сохранить").size(12.5).strong().color(C_ON_UV)).fill(C_UV)).on_hover_text("Сохранить текущий набор как пользовательский пресет").clicked() {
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
                ui.colored_label(C_AMBER, "Изменения устройств вступят в силу после перезапуска движка.");
            }
            match &self.config.output_device {
                Some(name) if is_vbcable_input_device(name) => {
                    ui.label(egui::RichText::new("В Discord на входе выберите CABLE Output.").size(11.5).color(C_MUTED));
                }
                Some(_) => {
                    ui.colored_label(C_AMBER, "Выход в Discord (VB-CABLE): выбран не CABLE Input — звук уйдёт на выбранное физическое устройство. В Discord на входе выберите CABLE Output.");
                }
                None => {
                    ui.colored_label(C_AMBER, "Выход в Discord (VB-CABLE) не выбран: выберите CABLE Input. В Discord на входе выберите CABLE Output.");
                }
            }
            if let (Some(out_name), Some(mon_name)) = (&self.config.output_device, &self.config.monitor_device) {
                if out_name == mon_name {
                    ui.colored_label(C_RED, "Прослушка отдельно невозможна: для выхода и прослушки выбран один и тот же endpoint.");
                }
            }
            let dropped_main = self.meters.dropped_main_blocks();
            let dropped_mon = self.meters.dropped_monitor_blocks();
            if dropped_main > 0 || dropped_mon > 0 {
                ui.label(egui::RichText::new(format!("Пропущено блоков: выход {dropped_main}, прослушка {dropped_mon}")).size(11.5).color(C_MUTED));
            }
            if !self.engine.last_error.is_empty() {
                let err_text = self.engine.last_error.clone();
                if self.engine.in_ok && self.engine.out_ok {
                    ui.colored_label(C_AMBER, "Некритичная ошибка (мониторинг) — наведите для деталей").on_hover_text(err_text);
                } else {
                    ui.colored_label(C_RED, "Ошибка аудиоустройства — наведите для деталей").on_hover_text(err_text);
                }
            }
            if !self.preset_message.is_empty() {
                ui.label(egui::RichText::new(self.preset_message.as_str()).size(11.5).color(C_MUTED));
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
                ui.label(egui::RichText::new("AGC").size(12.5).strong().color(C_SOFT));
                let avail = ui.available_width();
                let (rect, _resp) = ui.allocate_exact_size(egui::vec2(avail.max(40.0), 18.0), egui::Sense::hover());
                let text = format!("{:+.1} dB", self.agc_display_db);
                ui.painter().with_clip_rect(rect).text(rect.right_center(), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_UV);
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

    fn mic_page(&mut self, ui: &mut egui::Ui) {
        let page_w = (ui.ctx().content_rect().width() - 40.0).max(300.0);
        egui::ScrollArea::vertical().id_salt("mic_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(page_w);
            self.hero_card(ui);
            self.devices_presets_panel(ui);
            let total_w = ui.available_width();
            let col_w = ((total_w - 12.0) * 0.5).max(300.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    self.studio_card(ui);
                });
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    self.creative_card(ui);
                });
            });
        });
    }

    fn hero_card(&mut self, ui: &mut egui::Ui) {
        panel(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
            let in_err = self.engine.in_error.load(Ordering::Relaxed);
            let out_err = self.engine.out_error.load(Ordering::Relaxed);
            let mon_err = self.engine.mon_error.load(Ordering::Relaxed);
            let detail = if self.engine.last_error.is_empty() { self.engine.status.clone() } else { self.engine.last_error.clone() };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 2.0);
                let (title_rect, _title_resp) = ui.allocate_exact_size(egui::vec2(170.0, 20.0), egui::Sense::hover());
                ui.painter().with_clip_rect(title_rect).text(title_rect.left_center(), egui::Align2::LEFT_CENTER, "Мониторинг сигнала", egui::FontId::proportional(13.0), C_TEXT);
                let mic_state = if in_err { 3 } else if self.engine.in_ok { 1 } else { 0 };
                route_chip(ui, "Микрофон", mic_state, &detail);
                let out_state = if out_err { 3 } else if self.engine.out_ok { 1 } else { 0 };
                route_chip(ui, "Discord-выход", out_state, &detail);
                let mon_state = if !self.config.monitor_enabled { 0 } else if mon_err { 3 } else if self.engine.mon_ok { 1 } else { 2 };
                let mon_label = if !self.config.monitor_enabled { "Прослушка выкл" } else { "Прослушка" };
                route_chip(ui, mon_label, mon_state, &detail);
            });
            let viz_h = match self.config.viz_mode {
                1 => 130.0,
                2 => 190.0,
                _ => 150.0,
            };
            let (viz_rect, _viz_resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), viz_h), egui::Sense::hover());
            let glow_rect = viz_rect.expand(10.0).intersect(ui.ctx().content_rect().shrink(2.0));
            let t = ui.ctx().input(|i| i.time);
            let mesh = aurora_mesh(glow_rect, t, self.bg_energy, self.bg_warm, self.bg_bypass, &self.bg_grain);
            ui.painter().with_clip_rect(glow_rect).add(egui::Shape::mesh(std::sync::Arc::new(mesh)));
            match self.config.viz_mode {
                1 => {
                    let inner = egui::Rect::from_min_size(egui::pos2(viz_rect.left() + 8.0, viz_rect.top()), egui::vec2((viz_rect.width() - 16.0).max(10.0), viz_rect.height()));
                    draw_waveform(ui.painter(), inner, &self.wave_in, &self.wave_out);
                }
                2 => {
                    let spec_full = egui::Rect::from_min_size(viz_rect.min, egui::vec2(viz_rect.width(), viz_rect.height() * 0.58));
                    let spec_rect = egui::Rect::from_min_size(egui::pos2(spec_full.left() + 8.0, spec_full.top()), egui::vec2((spec_full.width() - 16.0).max(10.0), spec_full.height()));
                    draw_spectrum(ui.painter(), spec_rect, &self.fft.levels, &self.fft.peaks, &self.fft_in.levels);
                    let wave_rect = egui::Rect::from_min_size(egui::pos2(viz_rect.left() + 8.0, spec_full.bottom() + 6.0), egui::vec2((viz_rect.width() - 16.0).max(10.0), viz_rect.height() * 0.36));
                    draw_waveform(ui.painter(), wave_rect, &self.wave_in, &self.wave_out);
                }
                _ => {
                    let spec_rect = egui::Rect::from_min_size(egui::pos2(viz_rect.left() + 8.0, viz_rect.top()), egui::vec2((viz_rect.width() - 16.0).max(10.0), viz_rect.height()));
                    draw_spectrum(ui.painter(), spec_rect, &self.fft.levels, &self.fft.peaks, &self.fft_in.levels);
                }
            }
            vu_bar(ui, "Вход", self.vu_in_db, self.vu_in_peak);
            vu_bar(ui, "Выход", self.vu_out_db, self.vu_out_peak);
            ui.horizontal(|ui| {
                lamp(ui, self.gate_lamp, "Gate", C_MINT);
                ui.add_space(12.0);
                lamp(ui, self.vad_level > 0.5, "RNNoise", C_UV_LIGHT);
            });
            gr_bar(ui, self.gr_display_db);
            ui.horizontal(|ui| {
                let modes = ["Спектр", "Осциллограмма", "Комбо"];
                for (i, name) in modes.iter().enumerate() {
                    let selected = (self.config.viz_mode as usize) == i;
                    let fill = if selected { C_UV } else { C_SURFACE };
                    let text_col = if selected { C_ON_UV } else { C_SOFT };
                    if ui.add(egui::Button::new(egui::RichText::new(*name).size(12.5).color(text_col)).fill(fill).stroke(egui::Stroke::new(1.0, if selected { C_UV_LIGHT } else { C_BORDER })).corner_radius(6.0)).clicked() {
                        self.config.viz_mode = i as u32;
                        self.dirty = true;
                    }
                }
                ui.label(egui::RichText::new("Вход на спектре — исходный сигнал микрофона, выход — после DSP и лимитера.").size(11.5).color(C_MUTED));
            });
            ui.horizontal(|ui| {
                let fill = if self.config.bypass { C_AMBER } else { C_SURFACE };
                let text_col = if self.config.bypass { C_ON_UV } else { C_SOFT };
                let label = if self.config.bypass { "BYPASS DSP · ВКЛ" } else { "BYPASS DSP" };
                if ui.add(egui::Button::new(egui::RichText::new(label).size(12.5).strong().color(text_col)).fill(fill).stroke(egui::Stroke::new(1.0, if self.config.bypass { C_AMBER } else { C_BORDER })).corner_radius(6.0).min_size(egui::vec2(150.0, 30.0))).on_hover_text("Обход голосового DSP. Финальный лимитер и саундпад работают").clicked() {
                    self.config.bypass = !self.config.bypass;
                    self.dirty = true;
                }
                ui.label(egui::RichText::new("Обходится только голосовой DSP: шумодав, EQ, AGC, гейт, компрессор и творческие эффекты. Финальный лимитер и саундпад продолжают работать.").size(11.5).color(C_MUTED));
            });
        });
        ui.add_space(8.0);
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
                        ui.label(egui::RichText::new("Шум").size(12.0).color(C_SOFT));
                        ui.add_space(8.0);
                        if module_switch(ui, &mut self.config.radio_roger) {
                            self.dirty = true;
                        }
                        ui.label(egui::RichText::new("Beep").size(12.0).color(C_SOFT));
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

impl VoiceApp {
    fn select_sp_pad(&mut self, index: usize) {
        self.sp_selected = index;
        let snap = self.soundpad.pad_snapshot(index);
        self.sp_name = snap.name;
        self.sp_icon = snap.icon;
    }

    fn soundpad_input(&mut self, ctx: &egui::Context) {
        if self.sp_capture.is_some() {
            let captured = ctx.input(|i| {
                let mut found: Option<String> = None;
                let mut cancel = false;
                for event in &i.events {
                    if let egui::Event::Key { key, pressed, repeat, modifiers, .. } = event {
                        if *pressed && !*repeat {
                            if *key == egui::Key::Escape {
                                cancel = true;
                            } else {
                                let mut parts: Vec<String> = Vec::new();
                                if modifiers.ctrl {
                                    parts.push(String::from("ctrl"));
                                }
                                if modifiers.alt {
                                    parts.push(String::from("alt"));
                                }
                                if modifiers.shift {
                                    parts.push(String::from("shift"));
                                }
                                if modifiers.command {
                                    parts.push(String::from("super"));
                                }
                                parts.push(format!("{key:?}").to_lowercase());
                                found = Some(parts.join("+"));
                            }
                        }
                    }
                }
                (found, cancel)
            });
            if captured.1 {
                self.sp_capture = None;
            } else if let Some(text) = captured.0 {
                if let Some(target) = self.sp_capture.take() {
                    match self.soundpad.set_hotkey(target, Some(text)) {
                        Ok(()) => self.sp_message.clear(),
                        Err(e) => self.sp_message = e,
                    }
                }
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| { let p = f.path().to_path_buf(); if p.as_os_str().is_empty() { None } else { Some(p) } }).collect::<Vec<_>>());
        if dropped.is_empty() {
            return;
        }
        let single = dropped.len() == 1;
        let selected = self.sp_selected;
        let mut free_pads: Vec<usize> = Vec::new();
        for step in 1..16usize {
            let idx = (selected + step) % 16;
            let snap = self.soundpad.pad_snapshot(idx);
            if matches!(snap.status, PadStatus::Empty) && snap.path.is_none() {
                free_pads.push(idx);
            }
        }
        let sel_snap = self.soundpad.pad_snapshot(selected);
        if matches!(sel_snap.status, PadStatus::Empty) && sel_snap.path.is_none() {
            free_pads.push(selected);
        }
        let mut assigned_first: Option<usize> = None;
        let mut skipped = 0usize;
        for (fi, path) in dropped.into_iter().enumerate() {
            let target = if single {
                Some(selected)
            } else if let Some(free) = free_pads.first().copied() {
                Some(free)
            } else if fi == 0 {
                Some(selected)
            } else {
                None
            };
            if let Some(target) = target {
                if !single {
                    if let Some(pos) = free_pads.iter().position(|p| *p == target) {
                        free_pads.remove(pos);
                    }
                }
                if assigned_first.is_none() {
                    assigned_first = Some(target);
                }
                if let Err(e) = self.soundpad.import_file(target, path) {
                    self.sp_message = e;
                }
            } else {
                skipped += 1;
            }
        }
        if skipped > 0 {
            self.sp_message = format!("Нет свободных пэдов: пропущено файлов — {skipped}. Существующие клипы не перезаписаны.");
        }
        if let Some(target) = assigned_first {
            self.select_sp_pad(target);
        }
    }

    fn soundpad_page(&mut self, ui: &mut egui::Ui) {
        let control = self.soundpad.clone();
        let selected = self.sp_selected;
        let mut name_buf = self.sp_name.clone();
        let mut icon_buf = self.sp_icon.clone();
        let capturing = self.sp_capture;
        let sp_message = self.sp_message.clone();
        let mut play_action: Option<usize> = None;
        let mut stop_action: Option<usize> = None;
        let mut select_action: Option<usize> = None;
        let mut stop_all_action = false;
        let mut pick_file = false;
        let mut clear_selected = false;
        let mut capture_target: Option<HotkeyTarget> = None;
        let mut clear_hotkey: Option<HotkeyTarget> = None;
        let mut set_name: Option<String> = None;
        let mut set_icon: Option<String> = None;
        let mut set_gain: Option<f32> = None;
        let mut set_mode: Option<PlayMode> = None;
        let mut set_color: Option<[u8; 3]> = None;
        let mut set_master: Option<f32> = None;
        let mut set_pad_monitor: Option<bool> = None;
        let mut clear_error = false;
        let page_w = (ui.ctx().content_rect().width() - 40.0).max(300.0);
        egui::ScrollArea::vertical().id_salt("soundpad_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(page_w);
            panel(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                let w = ui.available_width();
                ui.horizontal(|ui| {
                    let (rect, _resp) = ui.allocate_exact_size(egui::vec2(90.0, 20.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(rect).text(rect.left_center(), egui::Align2::LEFT_CENTER, "Общие", egui::FontId::proportional(13.0), C_TEXT);
                    ui.label(egui::RichText::new(format!("Активных пэдов: {} · голосов: {}", control.active_pads().len(), control.total_active_voices())).size(11.5).color(C_MUTED));
                });
                let mut master = control.master_gain_db();
                if track_slider(ui, "sp_master", &mut master, -30.0..=18.0, 0.0, "Master", "dB", w) {
                    set_master = Some(master);
                }
                ui.horizontal(|ui| {
                    let mut pad_mon = control.pad_monitor();
                    if module_switch(ui, &mut pad_mon) {
                        set_pad_monitor = Some(pad_mon);
                    }
                    let resp = ui.label(egui::RichText::new("Слышать пэды в наушниках").size(12.5).color(C_SOFT));
                    resp.on_hover_text("Пэды также звучат в прослушке, независимо от голосового выхода");
                });
                ui.horizontal(|ui| {
                    let stop_hk = control.config_snapshot().stop_hotkey.unwrap_or_else(|| String::from("нет"));
                    ui.label(egui::RichText::new(format!("Стоп всё — хоткей: {stop_hk}")).size(12.0).color(C_SOFT));
                    if ui.add(egui::Button::new("Захват").fill(C_SURFACE).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0)).on_hover_text("Назначить глобальный хоткей для остановки всех пэдов").clicked() {
                        capture_target = Some(HotkeyTarget::StopAll);
                    }
                    if ui.add(egui::Button::new("Сброс").fill(C_SURFACE).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0)).on_hover_text("Снять хоткей стоп всё").clicked() {
                        clear_hotkey = Some(HotkeyTarget::StopAll);
                    }
                    let any_active = !control.active_pads().is_empty();
                    let resp = ui.add_enabled(any_active, egui::Button::new(egui::RichText::new("Стоп всё").size(12.0).strong().color(if any_active { C_WHITE } else { C_DIM })).fill(if any_active { C_RED_DARK } else { C_SURFACE }).stroke(egui::Stroke::new(1.0, C_RED_DARK)).corner_radius(6.0));
                    if resp.clicked() {
                        stop_all_action = true;
                    }
                    resp.on_hover_text(if any_active { "Остановить все активные пэды" } else { "Нет активных пэдов" });
                });
                if capturing == Some(HotkeyTarget::StopAll) {
                    ui.label(egui::RichText::new("Нажмите комбинацию клавиш для «Стоп всё» (Esc — отмена)…").size(12.0).color(C_AMBER));
                }
                let last_error = control.last_error();
                if !last_error.is_empty() {
                    ui.horizontal(|ui| {
                        ui.colored_label(C_RED, last_error);
                        if ui.button("Сброс").on_hover_text("Сбросить сообщение об ошибке").clicked() {
                            clear_error = true;
                        }
                    });
                }
                let load_error = control.load_error();
                if !load_error.is_empty() {
                    ui.colored_label(C_RED, load_error);
                }
                if !sp_message.is_empty() {
                    ui.colored_label(C_RED, sp_message.as_str());
                }
            });
            ui.add_space(8.0);
            panel(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                ui.horizontal(|ui| {
                    let (rect, _resp) = ui.allocate_exact_size(egui::vec2(110.0, 20.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(rect).text(rect.left_center(), egui::Align2::LEFT_CENTER, "Пэды 4×4", egui::FontId::proportional(13.0), C_TEXT);
                    ui.label(egui::RichText::new("Клик по плитке — выбрать пэд, «Играть» — запуск. Перетащите сюда аудиофайлы.").size(11.5).color(C_MUTED));
                });
                let avail_w = ui.available_width();
                let gap = 8.0f32;
                let tile_w = ((avail_w - gap * 3.0) / 4.0).max(110.0);
                let tile_h = (tile_w * 0.60).clamp(108.0, 148.0);
                let grid_w = tile_w * 4.0 + gap * 3.0;
                let grid_h = tile_h * 4.0 + gap * 3.0;
                let (grid_rect, _grid_resp) = ui.allocate_exact_size(egui::vec2(grid_w, grid_h), egui::Sense::hover());
                let (files_hovered, pointer_inside) = ui.ctx().input(|i| (!i.raw.hovered_files.is_empty(), i.pointer.latest_pos().map(|p| grid_rect.contains(p)).unwrap_or(false)));
                let drop_active = files_hovered && pointer_inside;
                if drop_active {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                }
                let grid_painter = ui.painter();
                let grid_fill = if drop_active { egui::Color32::from_rgba_unmultiplied(139, 124, 246, 42) } else { egui::Color32::from_rgba_unmultiplied(18, 22, 42, 160) };
                grid_painter.rect_filled(grid_rect, 8.0, grid_fill);
                grid_painter.rect_stroke(grid_rect, 8.0, egui::Stroke::new(if drop_active { 1.8 } else { 1.0 }, if drop_active { C_UV_LIGHT } else { C_BORDER }), egui::StrokeKind::Inside);
                for idx in 0..16usize {
                    let row = idx / 4;
                    let col = idx % 4;
                    let rect = egui::Rect::from_min_size(egui::pos2(grid_rect.left() + (col as f32) * (tile_w + gap), grid_rect.top() + (row as f32) * (tile_h + gap)), egui::vec2(tile_w, tile_h));
                    let snap = control.pad_snapshot(idx);
                    let is_selected = idx == selected;
                    let tile_resp = ui.interact(rect, ui.scope_id().with(("sp_tile", idx)), egui::Sense::click());
                    if tile_resp.clicked() {
                        select_action = Some(idx);
                    }
                    if tile_resp.double_clicked() && matches!(snap.status, PadStatus::Ready) {
                        play_action = Some(idx);
                    }
                    let painter = ui.painter();
                    let fill = if is_selected { mixc(C_SURFACE, C_UV, 0.16) } else { C_SURFACE };
                    painter.rect_filled(rect, 8.0, fill);
                    painter.rect_stroke(rect, 8.0, egui::Stroke::new(if is_selected { 1.8 } else { 1.0 }, if is_selected { C_UV_LIGHT } else { C_BORDER }), egui::StrokeKind::Inside);
                    let accent = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
                    painter.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top() + 8.0), egui::vec2(38.0, 4.0)), 2.0, accent);
                    if snap.playing {
                        painter.circle_filled(egui::pos2(rect.right() - 14.0, rect.top() + 12.0), 4.0, C_MINT);
                    }
                    let icon_text = if snap.icon.is_empty() { format!("{}", idx + 1) } else { snap.icon.clone() };
                    let icon_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top() + 18.0), egui::vec2(30.0, 24.0));
                    painter.with_clip_rect(icon_rect).text(icon_rect.left_center(), egui::Align2::LEFT_CENTER, icon_text, egui::FontId::proportional(19.0), accent);
                    let name_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 42.0, rect.top() + 18.0), egui::vec2((rect.width() - 56.0).max(30.0), 24.0));
                    painter.with_clip_rect(name_rect).text(name_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&snap.name, 22), egui::FontId::proportional(13.5), C_TEXT);
                    let (status_text, status_color) = match &snap.status {
                        PadStatus::Empty => (String::from("Пустой · перетащите файл"), C_MUTED),
                        PadStatus::Loading => (String::from("Загрузка…"), C_AMBER),
                        PadStatus::Ready => {
                            let secs = snap.clip_seconds.map(|s| format!("Готово · {s:.1} с")).unwrap_or_else(|| String::from("Готово"));
                            (secs, C_MINT)
                        }
                        PadStatus::Failed(msg) => (truncate_chars(msg, 30), C_RED),
                    };
                    let status_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top() + 44.0), egui::vec2(rect.width() - 20.0, 15.0));
                    painter.with_clip_rect(status_rect).text(status_rect.left_center(), egui::Align2::LEFT_CENTER, status_text, egui::FontId::proportional(11.5), status_color);
                    let mode_text = if snap.mode == PlayMode::Restart { "Restart" } else { "Overlay" };
                    let meta = format!("{} · {:+.0} dB · {}", snap.hotkey.clone().unwrap_or_else(|| String::from("без хоткея")), snap.gain_db, mode_text);
                    let meta_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top() + 61.0), egui::vec2(rect.width() - 20.0, 14.0));
                    painter.with_clip_rect(meta_rect).text(meta_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&meta, 34), egui::FontId::monospace(10.5), C_MUTED);
                    if snap.playing || snap.progress > 0.0 || matches!(snap.status, PadStatus::Loading) {
                        let bar = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.bottom() - 40.0), egui::vec2(rect.width() - 20.0, 4.0));
                        painter.rect_filled(bar, 2.0, C_SURFACE2);
                        let filled_w = bar.width() * snap.progress.clamp(0.0, 1.0);
                        if filled_w > 2.0 {
                            painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(filled_w, 4.0)), 2.0, C_MINT);
                        }
                        if snap.playing {
                            let pct_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.bottom() - 54.0), egui::vec2(90.0, 13.0));
                            painter.with_clip_rect(pct_rect).text(pct_rect.left_center(), egui::Align2::LEFT_CENTER, format!("Играет · {:.0}%", snap.progress.clamp(0.0, 1.0) * 100.0), egui::FontId::monospace(10.5), C_MINT);
                        }
                    }
                    let ready = matches!(snap.status, PadStatus::Ready);
                    let play_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.bottom() - 32.0), egui::vec2(72.0, 24.0));
                    let play_sense = if ready || snap.playing { egui::Sense::click() } else { egui::Sense::hover() };
                    let play_resp = ui.interact(play_rect, ui.scope_id().with(("sp_play", idx)), play_sense);
                    let (play_fill, play_text, play_label) = if snap.playing {
                        (C_RED_DARK, C_WHITE, "Стоп")
                    } else if ready {
                        (C_UV, C_ON_UV, "Играть")
                    } else if matches!(snap.status, PadStatus::Loading) {
                        (C_SURFACE2, C_AMBER, "Загрузка…")
                    } else {
                        (C_SURFACE2, C_DIM, "Играть")
                    };
                    painter.rect_filled(play_rect, 6.0, play_fill);
                    painter.rect_stroke(play_rect, 6.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
                    painter.text(play_rect.center(), egui::Align2::CENTER_CENTER, play_label, egui::FontId::proportional(11.5), play_text);
                    if play_resp.clicked() {
                        select_action = Some(idx);
                        if snap.playing {
                            stop_action = Some(idx);
                        } else if ready {
                            play_action = Some(idx);
                        }
                    }
                    let play_tip = if snap.playing {
                        format!("Остановить пэд «{}»", snap.name)
                    } else if ready {
                        format!("Играть пэд «{}»", snap.name)
                    } else {
                        String::from("Пэд ещё не загружен: перетащите файл или выберите через «Файл…» в инспекторе")
                    };
                    play_resp.on_hover_text(play_tip);
                    let edit_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - 54.0, rect.bottom() - 32.0), egui::vec2(44.0, 24.0));
                    let edit_resp = ui.interact(edit_rect, ui.scope_id().with(("sp_edit", idx)), egui::Sense::click());
                    painter.rect_filled(edit_rect, 6.0, if edit_resp.hovered() { C_SURFACE } else { C_SURFACE2 });
                    painter.rect_stroke(edit_rect, 6.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
                    painter.text(edit_rect.center(), egui::Align2::CENTER_CENTER, "Ред.", egui::FontId::proportional(11.5), C_SOFT);
                    edit_resp.clone().on_hover_text("Выбрать пэд для редактирования");
                    if edit_resp.clicked() {
                        select_action = Some(idx);
                    }
                    let hover_text = {
                        let path_text = snap.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| String::from("файл не назначен"));
                        let status_full = match &snap.status {
                            PadStatus::Empty => String::from("Пустой"),
                            PadStatus::Loading => String::from("Загрузка…"),
                            PadStatus::Ready => String::from("Готово"),
                            PadStatus::Failed(msg) => msg.clone(),
                        };
                        format!("Пэд {} · {}\n{} \nХоткей: {} \n{}", idx + 1, snap.name, status_full, snap.hotkey.clone().unwrap_or_else(|| String::from("нет")), path_text)
                    };
                    tile_resp.on_hover_text(hover_text);
                }
                if drop_active {
                    let chip_w = 360.0f32.min(grid_rect.width() - 24.0);
                    let chip = egui::Rect::from_center_size(egui::pos2(grid_rect.center().x, grid_rect.top() + 18.0), egui::vec2(chip_w, 26.0));
                    let chip_painter = ui.painter();
                    chip_painter.rect_filled(chip, 7.0, egui::Color32::from_rgba_unmultiplied(20, 24, 41, 235));
                    chip_painter.rect_stroke(chip, 7.0, egui::Stroke::new(1.2, C_UV_LIGHT), egui::StrokeKind::Inside);
                    chip_painter.text(chip.center(), egui::Align2::CENTER_CENTER, "Отпустите, чтобы загрузить в свободные пэды", egui::FontId::proportional(12.0), C_TEXT);
                }
            });
            ui.add_space(8.0);
            panel(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                let snap = control.pad_snapshot(selected);
                let w = ui.available_width();
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("Пэд {} — редактирование", selected + 1)).size(13.0).strong().color(C_TEXT));
                    let (chip_text, chip_color) = match &snap.status {
                        PadStatus::Empty => ("Пустой", C_MUTED),
                        PadStatus::Loading => ("Загрузка…", C_AMBER),
                        PadStatus::Ready => ("Готово", C_MINT),
                        PadStatus::Failed(_) => ("Ошибка", C_RED),
                    };
                    let resp = ui.label(egui::RichText::new(chip_text).size(11.5).strong().color(chip_color));
                    resp.on_hover_text(match &snap.status {
                        PadStatus::Failed(msg) => msg.clone(),
                        _ => chip_text.to_owned(),
                    });
                });
                if let Some(path) = &snap.path {
                    let resp = ui.label(egui::RichText::new(truncate_chars(&path.display().to_string(), 110)).size(11.5).color(C_MUTED));
                    resp.on_hover_text(path.display().to_string());
                } else {
                    ui.label(egui::RichText::new("Файл не назначен").size(11.5).color(C_MUTED));
                }
                match &snap.status {
                    PadStatus::Ready => {
                        let mut text = snap.clip_seconds.map(|s| format!("Клип: {s:.2} сек.")).unwrap_or_else(|| String::from("Клип готов"));
                        if let Some(rate) = snap.source_rate {
                            text = format!("{text} · {rate} Hz");
                        }
                        if let Some(chn) = snap.source_channels {
                            text = format!("{text} · {chn} ch");
                        }
                        if snap.active_voices > 0 {
                            text = format!("{text} · активных голосов: {}", snap.active_voices);
                        }
                        ui.label(egui::RichText::new(text).size(11.5).color(C_MUTED));
                    }
                    PadStatus::Failed(msg) => {
                        ui.colored_label(C_RED, msg.clone());
                    }
                    _ => {}
                }
                if snap.playing {
                    ui.add(egui::ProgressBar::new(snap.progress.clamp(0.0, 1.0)).show_percentage());
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Название").size(12.0).color(C_SOFT));
                    if ui.add(egui::TextEdit::singleline(&mut name_buf).desired_width(260.0)).lost_focus() {
                        set_name = Some(name_buf.clone());
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Иконка").size(12.0).color(C_SOFT));
                    if ui.add(egui::TextEdit::singleline(&mut icon_buf).desired_width(80.0)).lost_focus() {
                        set_icon = Some(icon_buf.clone());
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Цвет").size(12.0).color(C_SOFT));
                    let palette: [[u8; 3]; 8] = [[139, 124, 246], [82, 217, 168], [96, 165, 250], [232, 185, 90], [229, 83, 75], [244, 114, 182], [45, 212, 191], [154, 166, 190]];
                    for (i, c) in palette.iter().enumerate() {
                        let swatch = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(26.0, 20.0));
                        ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::hover());
                        let resp = ui.interact(swatch, ui.scope_id().with(("sp_swatch", i)), egui::Sense::click());
                        let col = egui::Color32::from_rgb(c[0], c[1], c[2]);
                        let painter = ui.painter();
                        painter.rect_filled(swatch, 5.0, col);
                        if snap.color == *c {
                            painter.rect_stroke(swatch.expand(1.5), 6.0, egui::Stroke::new(1.8, C_WHITE), egui::StrokeKind::Inside);
                        } else {
                            painter.rect_stroke(swatch, 5.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
                        }
                        resp.clone().on_hover_text("Выбрать этот цвет пэда");
                        if resp.clicked() {
                            set_color = Some(*c);
                        }
                    }
                    let mut col = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
                    if ui.color_edit_button_srgba(&mut col).on_hover_text("Свой цвет пэда").changed() {
                        set_color = Some([col.r(), col.g(), col.b()]);
                    }
                });
                let mut gain = snap.gain_db;
                if track_slider(ui, "sp_gain", &mut gain, -30.0..=18.0, 0.0, "Громкость пэда", "dB", w) {
                    set_gain = Some(gain);
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Режим запуска").size(12.0).color(C_SOFT));
                    for (mode, label, tip) in [(PlayMode::Restart, "Restart", "Повторный запуск играет сначала"), (PlayMode::Overlay, "Overlay", "Поверх текущего, до 8 голосов суммарно")] {
                        let is_sel = snap.mode == mode;
                        let fill = if is_sel { C_UV } else { C_SURFACE };
                        let text_col = if is_sel { C_ON_UV } else { C_SOFT };
                        if ui.add(egui::Button::new(egui::RichText::new(label).size(12.0).color(text_col)).fill(fill).stroke(egui::Stroke::new(1.0, if is_sel { C_UV_LIGHT } else { C_BORDER })).corner_radius(6.0)).on_hover_text(tip).clicked() {
                            set_mode = Some(mode);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let hk = control.pad_hotkey(HotkeyTarget::Pad(selected)).unwrap_or_else(|| String::from("нет"));
                    ui.label(egui::RichText::new(format!("Хоткей: {hk}")).size(12.0).color(C_SOFT));
                    if ui.add(egui::Button::new("Захват").fill(C_SURFACE).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0)).on_hover_text("Назначить глобальный хоткей этому пэду").clicked() {
                        capture_target = Some(HotkeyTarget::Pad(selected));
                    }
                    if ui.add(egui::Button::new("Сброс").fill(C_SURFACE).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0)).on_hover_text("Снять хоткей пэда").clicked() {
                        clear_hotkey = Some(HotkeyTarget::Pad(selected));
                    }
                });
                if capturing == Some(HotkeyTarget::Pad(selected)) {
                    ui.label(egui::RichText::new("Нажмите комбинацию клавиш (Esc — отмена)…").size(12.0).color(C_AMBER));
                }
                ui.horizontal(|ui| {
                    let ready = matches!(snap.status, PadStatus::Ready);
                    let play_resp = ui.add_enabled(ready, egui::Button::new(egui::RichText::new("Играть").size(12.5).strong().color(if ready { C_ON_UV } else { C_DIM })).fill(if ready { C_UV } else { C_SURFACE2 }).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0));
                    if play_resp.clicked() {
                        play_action = Some(selected);
                    }
                    play_resp.on_hover_text(if ready { "Играть выбранный пэд" } else { "Пэд не готов к запуску" });
                    let stop_resp = ui.add_enabled(snap.active_voices > 0, egui::Button::new(egui::RichText::new("Остановить выбранный").size(12.5).color(if snap.active_voices > 0 { C_WHITE } else { C_DIM })).fill(if snap.active_voices > 0 { C_RED_DARK } else { C_SURFACE2 }).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0));
                    if stop_resp.clicked() {
                        stop_action = Some(selected);
                    }
                    stop_resp.on_hover_text("Остановить только выбранный пэд");
                    if ui.add(egui::Button::new("Файл…").fill(C_SURFACE).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0)).on_hover_text("Импортировать или заменить файл выбранного пэда").clicked() {
                        pick_file = true;
                    }
                    if ui.add(egui::Button::new("Удалить").fill(C_SURFACE).stroke(egui::Stroke::new(1.0, C_BORDER)).corner_radius(6.0)).on_hover_text("Удалить клип выбранного пэда").clicked() {
                        clear_selected = true;
                    }
                });
            });
        });
        if let Some(master) = set_master {
            control.set_master_gain_db(master);
        }
        if clear_error {
            control.clear_last_error();
        }
        if let Some(enabled) = set_pad_monitor {
            control.set_pad_monitor(enabled);
        }
        if stop_all_action {
            control.stop_all();
        }
        if let Some(idx) = select_action {
            self.select_sp_pad(idx);
        }
        if let Some(name) = set_name {
            if let Err(e) = control.set_pad_name(selected, &name) {
                self.sp_message = e;
            }
            self.sp_name = name;
        }
        if let Some(icon) = set_icon {
            if let Err(e) = control.set_pad_icon(selected, &icon) {
                self.sp_message = e;
            }
            self.sp_icon = icon;
        }
        if let Some(gain) = set_gain {
            if let Err(e) = control.set_pad_gain_db(selected, gain) {
                self.sp_message = e;
            }
        }
        if let Some(mode) = set_mode {
            if let Err(e) = control.set_pad_mode(selected, mode) {
                self.sp_message = e;
            }
        }
        if let Some(color) = set_color {
            if let Err(e) = control.set_pad_color(selected, color) {
                self.sp_message = e;
            }
        }
        if let Some(target) = capture_target {
            self.sp_capture = Some(target);
        }
        if let Some(target) = clear_hotkey {
            if let Err(e) = control.set_hotkey(target, None) {
                self.sp_message = e;
            }
        }
        if let Some(idx) = stop_action {
            control.stop_pad(idx);
        }
        if let Some(idx) = play_action {
            if let Err(e) = control.play(idx) {
                self.sp_message = e;
            }
        }
        if pick_file {
            match control.pick_and_import(selected) {
                Ok(_) => {}
                Err(e) => self.sp_message = e,
            }
        }
        if clear_selected {
            if let Err(e) = control.clear_pad(selected) {
                self.sp_message = e;
            }
            self.sp_name = format!("Pad {}", selected + 1);
            self.sp_icon.clear();
        }
    }

}

impl eframe::App for VoiceApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_tray(ctx);
        self.soundpad.poll();
        self.update_featured();
        let visible = ctx.input(|i| i.viewport().visible()) != Some(false) && !self.tray_hidden;
        if visible {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_tray(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.exit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(&ctx);
        }
        let visible = ctx.input(|i| i.viewport().visible()) != Some(false) && !self.tray_hidden;
        if !visible {
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(16));
        self.poll();
        self.soundpad_input(&ctx);
        self.update_featured();
        egui::Panel::top("micgovorik_topbar")
            .frame(egui::Frame::new().fill(egui::Color32::from_rgba_unmultiplied(20, 24, 41, 242)).stroke(egui::Stroke::new(1.0, C_BORDER)).inner_margin(egui::Margin::same(10)))
            .show(ui, |ui| {
                self.top_panel(ui);
            });
        self.draw_resize_handles(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(C_BG).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| {
                match self.tab {
                    1 => self.soundpad_page(ui),
                    _ => self.mic_page(ui),
                }
                self.shared.apply(&self.config);
                if self.dirty && self.last_save.elapsed() >= Duration::from_millis(500) {
                    let _ = save_config(&self.config);
                    self.dirty = false;
                    self.last_save = Instant::now();
                }
            });
    }
}
