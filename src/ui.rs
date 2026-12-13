use crate::audio::{enumerate_devices, is_vbcable_input_device, pick_vbcable_input, AudioEngine};
use crate::soundpad::{HotkeyTarget, PadControl, PadStatus, PlayMode, PAD_COUNT};
use crate::state::{
    config_path, factory_presets, linear_to_db, load_config, load_user_presets, save_config,
    save_user_presets, Config, Meters, SharedParams, UserPreset,
};
use crate::tray::{TrayAction, TrayController};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const C_TEXT: egui::Color32 = egui::Color32::from_rgb(232, 237, 247);
const C_SOFT: egui::Color32 = egui::Color32::from_rgb(199, 208, 224);
const C_MUTED: egui::Color32 = egui::Color32::from_rgb(148, 160, 184);
const C_WHITE: egui::Color32 = egui::Color32::from_rgb(245, 247, 255);
const C_CYAN: egui::Color32 = egui::Color32::from_rgb(56, 189, 248);
const C_INDIGO: egui::Color32 = egui::Color32::from_rgb(129, 140, 248);
const C_INDIGO_L: egui::Color32 = egui::Color32::from_rgb(167, 155, 250);
const C_PINK: egui::Color32 = egui::Color32::from_rgb(236, 72, 153);
const C_MINT: egui::Color32 = egui::Color32::from_rgb(82, 217, 168);
const C_AMBER: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
const C_RED: egui::Color32 = egui::Color32::from_rgb(248, 113, 113);
const C_TRACK: egui::Color32 = egui::Color32::from_rgb(30, 36, 54);
const C_PITCH: egui::Color32 = egui::Color32::from_rgb(167, 139, 250);
const C_SAT: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
const C_RADIO: egui::Color32 = egui::Color32::from_rgb(52, 211, 153);
const C_REVERB: egui::Color32 = egui::Color32::from_rgb(45, 212, 191);

fn rgba(r: u8, g: u8, b: u8, a: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn with_alpha(c: egui::Color32, a: u8) -> egui::Color32 {
    rgba(c.r(), c.g(), c.b(), a)
}

fn mixc(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from_rgb(
        (f32::from(a.r()) + (f32::from(b.r()) - f32::from(a.r())) * t) as u8,
        (f32::from(a.g()) + (f32::from(b.g()) - f32::from(a.g())) * t) as u8,
        (f32::from(a.b()) + (f32::from(b.b()) - f32::from(a.b())) * t) as u8,
    )
}

fn mixa(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t) as u8;
    rgba(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

fn grad3(t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        mixc(C_CYAN, C_INDIGO, t * 2.0)
    } else {
        mixc(C_INDIGO, C_PINK, (t - 0.5) * 2.0)
    }
}

fn grad_h(painter: &egui::Painter, rect: egui::Rect, c1: egui::Color32, c2: egui::Color32) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let n = ((rect.width() / 5.0) as usize).clamp(1, 72);
    let w = rect.width() / n as f32;
    let rad = (rect.height() * 0.22).min(1.4);
    for i in 0..n {
        let t = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 };
        let x = rect.left() + i as f32 * w;
        let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w + 0.6, rect.height()));
        painter.rect_filled(seg, rad, mixa(c1, c2, t));
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('\u{2026}');
    out
}

fn slider_value_text(value: f32, span: f32, suffix: &str) -> String {
    let dec: usize = if span > 50.0 { 0 } else if span > 5.0 { 1 } else { 2 };
    format!("{:.prec$} {suffix}", value, prec = dec)
}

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
    preset_msg_at: Instant,
    preset_add_open: bool,
    fft: FftAnalyzer,
    fft_in: FftAnalyzer,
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
    sp_prev_active: [bool; PAD_COUNT],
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
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * (i as f32) / ((FFT_SIZE - 1) as f32)).cos())
            .collect();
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
        (0..SPECTRUM_BARS)
            .map(|b| {
                let f0 = 60.0f32 * (top / 60.0).powf((b as f32) / (SPECTRUM_BARS as f32));
                let f1 = 60.0f32 * (top / 60.0).powf(((b + 1) as f32) / (SPECTRUM_BARS as f32));
                let bin0 = ((f0 / rate) * (FFT_SIZE as f32)) as usize;
                let bin1 = (((f1 / rate) * (FFT_SIZE as f32)) as usize).max(bin0 + 1).min(FFT_SIZE / 2);
                (bin0.min(FFT_SIZE / 2), bin1)
            })
            .collect()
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
        if *timer > 0.8 {
            (cur - 24.0 * dt).max(peak_db)
        } else {
            cur
        }
    };
    v.clamp(-60.0, 0.0)
}

fn vu_update(cur: f32, peak_db: f32, dt: f32) -> f32 {
    let decayed = cur - 54.0 * dt.max(0.0);
    let v = if peak_db > decayed { peak_db } else { decayed };
    v.clamp(-60.0, 0.0)
}
fn neon_slider(ui: &mut egui::Ui, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32, c1: egui::Color32, c2: egui::Color32) -> bool {
    let mut changed = false;
    let w = width.max(60.0);
    let slot = slot_h.max(30.0);
    ui.push_id(id, |ui| {
        let (region, _resp) = ui.allocate_exact_size(egui::vec2(w, slot), egui::Sense::hover());
        let painter = ui.painter();
        let clip = painter.with_clip_rect(region);
        clip.text(egui::pos2(region.left(), region.top() + 8.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(11.5), C_MUTED);
        let min = *range.start();
        let max = *range.end();
        let span = (max - min).max(0.001);
        let text = slider_value_text(*value, span, suffix);
        clip.text(egui::pos2(region.right(), region.top() + 8.0), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(11.5), C_WHITE);
        let cy = region.bottom() - 9.0;
        let track = egui::Rect::from_min_size(egui::pos2(region.left(), cy - 2.5), egui::vec2(w, 5.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left(), region.top() + slot * 0.35), egui::pos2(region.right(), region.bottom()));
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
        painter.rect_filled(track, 2.5, C_TRACK);
        painter.rect_stroke(track, 2.5, egui::Stroke::new(1.0, rgba(255, 255, 255, 16)), egui::StrokeKind::Inside);
        let filled_w = track.width() * frac;
        if filled_w > 2.0 {
            let filled = egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 5.0));
            grad_h(&painter, filled, c1, c2);
        }
        let hx = (track.left() + filled_w).clamp(track.left() + 7.0, track.right() - 7.0);
        let center = egui::pos2(hx, cy);
        let mid = mixc(c1, c2, 0.5);
        painter.circle_filled(center, 11.0, with_alpha(mid, 52));
        painter.circle_filled(center, 8.5, with_alpha(mid, 96));
        painter.circle_filled(center, 7.0, mixc(mid, C_WHITE, 0.45));
        painter.circle_filled(center, 3.0, rgba(9, 11, 18, 235));
        painter.circle_filled(egui::pos2(center.x - 2.0, center.y - 2.5), 1.6, with_alpha(C_WHITE, 200));
        if resp.hovered() {
            painter.rect_stroke(track, 2.5, egui::Stroke::new(1.0, with_alpha(mid, 170)), egui::StrokeKind::Inside);
        }
        if resp.has_focus() {
            painter.rect_stroke(region.shrink(1.0), 6.0, egui::Stroke::new(1.2, rgba(255, 255, 255, 70)), egui::StrokeKind::Inside);
        }
        resp.on_hover_text(format!("{label}: {text} \u{00B7} \u{041A}\u{043E}\u{043B}\u{0435}\u{0441}\u{043E} \u{2014} \u{0441} Ctrl, \u{0434}\u{0432}\u{043E}\u{0439}\u{043D}\u{043E}\u{0439} \u{043A}\u{043B}\u{0438}\u{043A} \u{2014} \u{0441}\u{0431}\u{0440}\u{043E}\u{0441}"));
    });
    changed
}

fn module_switch(ui: &mut egui::Ui, value: &mut bool, c1: egui::Color32, c2: egui::Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 19.0), egui::Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *value = !*value;
        changed = true;
    }
    let anim = ui.ctx().animate_bool(resp.id, *value);
    let painter = ui.painter();
    painter.rect_filled(rect, 9.5, rgba(255, 255, 255, 16));
    if anim > 0.02 {
        let on_rect = rect.shrink(1.0);
        grad_h(&painter, on_rect, mixa(c1, rgba(0, 0, 0, 0), 0.0), mixa(c2, rgba(0, 0, 0, 0), 0.0));
        let fade = (anim * 255.0) as u8;
        painter.rect_filled(on_rect, 8.5, rgba(0, 0, 0, 0));
        grad_h(&painter, on_rect, with_alpha(c1, fade), with_alpha(c2, fade));
    }
    let stroke_col = if resp.hovered() { rgba(255, 255, 255, 64) } else { rgba(255, 255, 255, 24) };
    painter.rect_stroke(rect, 9.5, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    let kx = rect.left() + 9.5 + anim * (rect.width() - 19.0);
    let kc = egui::pos2(kx, rect.center().y);
    painter.circle_filled(kc, 8.0, rgba(255, 255, 255, 40));
    painter.circle_filled(kc, 6.5, C_WHITE);
    if anim > 0.05 {
        painter.circle_filled(kc, 2.4, with_alpha(mixc(c1, c2, 0.5), (anim * 230.0) as u8));
    }
    changed
}

fn glass_btn(ui: &mut egui::Ui, text: &str, size: egui::Vec2, mode: u8, accent: egui::Color32, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    let hovered = enabled && resp.hovered();
    let (fill, stroke_col, text_col) = if !enabled {
        (rgba(255, 255, 255, 8), rgba(255, 255, 255, 14), rgba(148, 160, 184, 160))
    } else if mode == 1 {
        (accent, with_alpha(accent, 220), rgba(9, 11, 18, 255))
    } else if mode == 2 {
        (if hovered { rgba(229, 83, 75, 170) } else { rgba(229, 83, 75, 110) }, rgba(248, 113, 113, 170), C_WHITE)
    } else if hovered {
        (rgba(255, 255, 255, 30), rgba(255, 255, 255, 64), C_WHITE)
    } else {
        (rgba(255, 255, 255, 13), rgba(255, 255, 255, 24), C_SOFT)
    };
    if mode == 1 && enabled {
        grad_h(&painter, rect, mixc(accent, C_WHITE, 0.18), accent);
    } else {
        painter.rect_filled(rect, 8.0, fill);
    }
    painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(12.0), text_col);
    resp
}

fn seg_meter(painter: &egui::Painter, rect: egui::Rect, db: f32, peak_db: f32) {
    painter.rect_filled(rect, 6.0, rgba(9, 11, 18, 200));
    painter.rect_stroke(rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 18)), egui::StrokeKind::Inside);
    let segments = 30usize;
    let gap = 2.0f32;
    let inner_w = (rect.width() - 8.0).max(10.0);
    let seg_w = (inner_w - gap * ((segments - 1) as f32)) / (segments as f32);
    let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let lit = (frac * (segments as f32)) as usize;
    let y0 = rect.top() + 4.0;
    let hh = (rect.height() - 8.0).max(2.0);
    for i in 0..segments {
        let x = rect.left() + 4.0 + (i as f32) * (seg_w + gap);
        let seg = egui::Rect::from_min_size(egui::pos2(x, y0), egui::vec2(seg_w, hh));
        let t = i as f32 / ((segments - 1) as f32);
        let col = if i >= lit {
            rgba(255, 255, 255, 13)
        } else if t > 0.86 {
            C_PINK
        } else if t > 0.72 {
            C_AMBER
        } else {
            grad3(t * 0.85)
        };
        painter.rect_filled(seg, 2.0, col);
    }
    let pf = ((peak_db + 60.0) / 60.0).clamp(0.0, 1.0);
    let px = rect.left() + 4.0 + pf * inner_w;
    painter.line_segment([egui::pos2(px, rect.top() + 1.0), egui::pos2(px, rect.bottom() - 1.0)], egui::Stroke::new(2.0, C_WHITE));
}

fn level_bar(ui: &mut egui::Ui, label: &str, db: f32, peak: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(28.0, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(11.5), C_MUTED);
        let vw = 56.0f32;
        let barw = (ui.available_width() - vw - 8.0).max(50.0);
        let (rect, _rr) = ui.allocate_exact_size(egui::vec2(barw, 20.0), egui::Sense::hover());
        seg_meter(ui.painter(), rect, db, peak);
        let (vrect, _vr) = ui.allocate_exact_size(egui::vec2(vw, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(vrect).text(vrect.right_center(), egui::Align2::RIGHT_CENTER, format!("{db:.1}"), egui::FontId::monospace(11.0), C_WHITE);
    });
}

fn gr_bar(ui: &mut egui::Ui, gr_db: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(104.0, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Gain Reduction", egui::FontId::proportional(11.5), C_MUTED);
        let vw = 56.0f32;
        let barw = (ui.available_width() - vw - 8.0).max(50.0);
        let (rect, _rr) = ui.allocate_exact_size(egui::vec2(barw, 20.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, rgba(9, 11, 18, 200));
        painter.rect_stroke(rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 18)), egui::StrokeKind::Inside);
        let segments = 24usize;
        let gap = 2.0f32;
        let inner_w = (rect.width() - 8.0).max(10.0);
        let seg_w = (inner_w - gap * ((segments - 1) as f32)) / (segments as f32);
        let frac = ((-gr_db) / 24.0).clamp(0.0, 1.0);
        let lit = (frac * (segments as f32)) as usize;
        for i in 0..segments {
            let x = rect.left() + 4.0 + (i as f32) * (seg_w + gap);
            let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 4.0), egui::vec2(seg_w, rect.height() - 8.0));
            let t = i as f32 / ((segments - 1) as f32);
            let col = if i < lit { mixc(C_AMBER, C_PINK, t) } else { rgba(255, 255, 255, 13) };
            painter.rect_filled(seg, 2.0, col);
        }
        let (vrect, _vr) = ui.allocate_exact_size(egui::vec2(vw, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(vrect).text(vrect.right_center(), egui::Align2::RIGHT_CENTER, format!("{gr_db:.1}"), egui::FontId::monospace(11.0), C_WHITE);
    });
}

fn aurora_mesh(rect: egui::Rect, t: f64, energy: f32, bypass: f32) -> egui::epaint::Mesh {
    let cols = 44usize;
    let rows = 28usize;
    let base = egui::Color32::from_rgb(7, 8, 12);
    let spheres: [(f64, f64, f64, egui::Color32, f32, f64, f64); 5] = [
        (0.16, 0.22, 0.42, egui::Color32::from_rgb(49, 46, 129), 0.45, 0.11, 0.0),
        (0.84, 0.18, 0.38, egui::Color32::from_rgb(14, 116, 144), 0.38, 0.09, 2.1),
        (0.64, 0.80, 0.46, egui::Color32::from_rgb(88, 28, 135), 0.42, 0.07, 4.0),
        (0.26, 0.86, 0.40, egui::Color32::from_rgb(131, 24, 67), 0.35, 0.13, 1.2),
        (0.94, 0.60, 0.34, egui::Color32::from_rgb(112, 26, 117), 0.30, 0.08, 5.3),
    ];
    let pulse = (0.85 + 0.35 * energy) * (1.0 - bypass * 0.6);
    let mut vertices: Vec<egui::epaint::Vertex> = Vec::with_capacity((cols + 1) * (rows + 1));
    for row in 0..=rows {
        let v = row as f32 / rows as f32;
        for col in 0..=cols {
            let u = col as f32 / cols as f32;
            let pos = egui::pos2(rect.left() + u * rect.width(), rect.top() + v * rect.height());
            let (mut r, mut g, mut b) = (f32::from(base.r()), f32::from(base.g()), f32::from(base.b()));
            for &(bx, by, rad, scol, alpha, speed, phase) in &spheres {
                let cx = bx + 0.08 * (t * speed + phase).sin();
                let cy = by + 0.08 * (t * speed * 0.83 + phase * 1.7).cos();
                let dx = (f64::from(u) - cx) * 1.5;
                let dy = f64::from(v) - cy;
                let wgt = (-(dx * dx + dy * dy) / (2.0 * rad * rad)).exp() as f32 * alpha * pulse;
                let wgt = wgt.clamp(0.0, 0.85);
                r += (f32::from(scol.r()) - r) * wgt;
                g += (f32::from(scol.g()) - g) * wgt;
                b += (f32::from(scol.b()) - b) * wgt;
            }
            if bypass > 0.01 {
                let lum = r * 0.299 + g * 0.587 + b * 0.114;
                r += (lum - r) * bypass * 0.55;
                g += (lum - g) * bypass * 0.55;
                b += (lum - b) * bypass * 0.55;
            }
            vertices.push(egui::epaint::Vertex::untextured(pos, egui::Color32::from_rgb(r as u8, g as u8, b as u8)));
        }
    }
    let mut indices: Vec<u32> = Vec::with_capacity(cols * rows * 6);
    for row in 0..rows {
        for col in 0..cols {
            let a = (row * (cols + 1) + col) as u32;
            let b = a + 1;
            let c = a + (cols + 1) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    egui::epaint::Mesh {
        indices,
        vertices,
        texture_id: egui::epaint::TextureId::default(),
    }
}

fn begin_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, accent: egui::Color32, grad: (egui::Color32, egui::Color32), enabled: bool, switch: Option<&mut bool>, viz: Option<&mut u32>) -> (egui::Ui, bool) {
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, rgba(15, 18, 28, 175));
    if enabled {
        painter.rect_filled(rect.shrink(5.0), 10.0, with_alpha(accent, 15));
    }
    let glare = egui::Rect::from_min_size(egui::pos2(rect.left() + 14.0, rect.top() + 1.0), egui::vec2((rect.width() - 28.0).max(0.0), 1.0));
    painter.rect_filled(glare, 0.5, rgba(255, 255, 255, 34));
    let stroke_col = if enabled { with_alpha(accent, 150) } else { rgba(255, 255, 255, 20) };
    painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    let inner = rect.shrink(12.0);
    let head_rect = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), 20.0));
    let mut head = ui.new_child(egui::UiBuilder::new().max_rect(head_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let mut changed = false;
    let right_w = if switch.is_some() {
        40.0
    } else if viz.is_some() {
        176.0
    } else {
        0.0
    };
    let title_w = (inner.width() - right_w - 8.0).max(40.0);
    let (trect, _tr) = head.allocate_exact_size(egui::vec2(title_w, 20.0), egui::Sense::hover());
    let hp = head.painter();
    hp.rect_filled(egui::Rect::from_min_size(egui::pos2(trect.left(), trect.center().y - 7.0), egui::vec2(3.0, 14.0)), 1.5, accent);
    hp.with_clip_rect(trect).text(egui::pos2(trect.left() + 10.0, trect.center().y), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), C_TEXT);
    let spacer = (head.available_width() - right_w).max(0.0);
    head.add_space(spacer);
    if let Some(v) = viz {
        head.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
        let names = ["\u{0421}\u{043F}\u{0435}\u{043A}\u{0442}\u{0440}", "\u{0412}\u{043E}\u{043B}\u{043D}\u{0430}", "\u{041A}\u{043E}\u{043C}\u{0431}\u{043E}"];
        for (i, name) in names.iter().enumerate() {
            let (seg_rect, seg_resp) = head.allocate_exact_size(egui::vec2(54.0, 19.0), egui::Sense::click());
            let active = (*v as usize) == i;
            let sp = head.painter();
            if active {
                grad_h(&sp, seg_rect, grad.0, grad.1);
                sp.rect_stroke(seg_rect, 6.0, egui::Stroke::new(1.0, with_alpha(grad.1, 200)), egui::StrokeKind::Inside);
            } else {
                sp.rect_filled(seg_rect, 6.0, rgba(255, 255, 255, if seg_resp.hovered() { 24 } else { 12 }));
                sp.rect_stroke(seg_rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 20)), egui::StrokeKind::Inside);
            }
            sp.text(seg_rect.center(), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(10.5), if active { rgba(9, 11, 18, 255) } else { C_SOFT });
            if seg_resp.clicked() && !active {
                *v = i as u32;
                changed = true;
            }
        }
    } else if let Some(s) = switch {
        if module_switch(&mut head, s, grad.0, grad.1) {
            changed = true;
        }
    }
    let body_rect = egui::Rect::from_min_max(egui::pos2(inner.left(), inner.top() + 26.0), inner.max);
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect).layout(egui::Layout::top_down(egui::Align::Min)));
    body.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    (body, changed)
}

fn eq_gain_at(freq: f32, cfg: &Config) -> f32 {
    let ln = freq.max(20.0).ln();
    let mut g = 0.0f32;
    if cfg.low_shelf_enabled {
        let t = ((180.0f32.ln() - ln) / 0.7).clamp(-30.0, 30.0);
        let s = 1.0 / (1.0 + (-t).exp());
        g += cfg.low_shelf_gain_db * s;
    }
    if cfg.mid_enabled {
        let sigma = (0.9 / cfg.mid_q.max(0.3)).clamp(0.25, 1.4);
        let d = ln - cfg.mid_freq.max(50.0).ln();
        g += cfg.mid_gain_db * (-(d * d) / (2.0 * sigma * sigma)).exp();
    }
    if cfg.high_shelf_enabled {
        let t = ((ln - 4500.0f32.ln()) / 0.7).clamp(-30.0, 30.0);
        let s = 1.0 / (1.0 + (-t).exp());
        g += cfg.high_shelf_gain_db * s;
    }
    g
}

fn eq_x(rect: egui::Rect, freq: f32) -> f32 {
    let lo = 40.0f32.ln();
    let hi = 16000.0f32.ln();
    let t = ((freq.max(20.0).ln() - lo) / (hi - lo)).clamp(0.0, 1.0);
    rect.left() + t * rect.width()
}

fn eq_y(rect: egui::Rect, gain: f32) -> f32 {
    rect.center().y - (gain / 15.0) * (rect.height() * 0.5 - 12.0)
}

fn eq_curve(ui: &mut egui::Ui, rect: egui::Rect, cfg: &mut Config) -> bool {
    let mut changed = false;
    let painter = ui.painter();
    painter.rect_filled(rect, 10.0, rgba(9, 11, 18, 205));
    painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 18)), egui::StrokeKind::Inside);
    let zero_y = eq_y(rect, 0.0);
    for gf in [100.0f32, 200.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0] {
        let x = eq_x(rect, gf);
        painter.line_segment([egui::pos2(x, rect.top() + 6.0), egui::pos2(x, rect.bottom() - 14.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 16)));
        let label = if gf >= 1000.0 { format!("{}", (gf / 1000.0) as i32) } else { format!("{gf:.0}") };
        let suffix = if gf >= 1000.0 { "k" } else { "" };
        painter.text(egui::pos2(x, rect.bottom() - 3.0), egui::Align2::CENTER_BOTTOM, format!("{label}{suffix}"), egui::FontId::proportional(9.0), C_MUTED);
    }
    for gg in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = eq_y(rect, gg);
        let alpha = if gg == 0.0 { 46 } else { 18 };
        painter.line_segment([egui::pos2(rect.left() + 4.0, y), egui::pos2(rect.right() - 4.0, y)], egui::Stroke::new(1.0, rgba(255, 255, 255, alpha)));
    }
    let steps = 72usize;
    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let freq = (40.0f32.ln() + t * (16000.0f32.ln() - 40.0f32.ln())).exp();
        pts.push(egui::pos2(rect.left() + t * rect.width(), eq_y(rect, eq_gain_at(freq, cfg))));
    }
    let mut x = rect.left();
    while x < rect.right() - 2.0 {
        let t = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let idx = (t * steps as f32) as usize;
        let y = pts[idx.min(steps)].y;
        let top = y.min(zero_y);
        let h = (y - zero_y).abs().max(1.0);
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, top), egui::vec2(2.5, h)), 1.0, rgba(129, 140, 248, 34));
        x += 2.5;
    }
    for w in 0..pts.len().saturating_sub(1) {
        let t = w as f32 / steps as f32;
        painter.line_segment([pts[w], pts[w + 1]], egui::Stroke::new(5.0, with_alpha(grad3(t * 0.7), 52)));
    }
    for w in 0..pts.len().saturating_sub(1) {
        let t = w as f32 / steps as f32;
        painter.line_segment([pts[w], pts[w + 1]], egui::Stroke::new(2.0, mixc(C_CYAN, C_PINK, t * 0.55)));
    }
    let anchors: [(f32, f32, bool, &str); 3] = [
        (120.0, cfg.low_shelf_gain_db, cfg.low_shelf_enabled, "low"),
        (cfg.mid_freq, cfg.mid_gain_db, cfg.mid_enabled, "mid"),
        (6000.0, cfg.high_shelf_gain_db, cfg.high_shelf_enabled, "high"),
    ];
    for (freq, gain, on, kind) in anchors {
        let center = egui::pos2(eq_x(rect, freq), eq_y(rect, gain));
        let hit = egui::Rect::from_center_size(center, egui::vec2(28.0, 28.0));
        let resp = ui.interact(hit, ui.scope_id().with(("eq_anchor", kind)), egui::Sense::click_and_drag());
        let p = ui.painter();
        let acol = if on { C_CYAN } else { rgba(148, 160, 184, 160) };
        p.circle_filled(center, 11.0, with_alpha(acol, if on { 70 } else { 28 }));
        p.circle_filled(center, 6.5, if on { C_WHITE } else { rgba(148, 160, 184, 200) });
        p.circle_filled(center, 2.6, rgba(9, 11, 18, 230));
        if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let g_new = ((zero_y - pos.y) / (rect.height() * 0.5 - 12.0) * 15.0).clamp(-15.0, 15.0);
                match kind {
                    "low" => {
                        cfg.low_shelf_gain_db = g_new;
                    }
                    "high" => {
                        cfg.high_shelf_gain_db = g_new;
                    }
                    _ => {
                        cfg.mid_gain_db = g_new;
                        let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                        cfg.mid_freq = (2500.0f32.ln() * frac + 400.0f32.ln() * (1.0 - frac)).exp().clamp(400.0, 2500.0);
                    }
                }
                changed = true;
            }
        }
        resp.on_hover_text(match kind {
            "low" => format!("Low: {:+.1} dB \u{00B7} \u{043F}\u{0435}\u{0440}\u{0435}\u{0442}\u{0430}\u{0449}\u{0438}\u{0442}\u{0435}", cfg.low_shelf_gain_db),
            "high" => format!("High: {:+.1} dB \u{00B7} \u{043F}\u{0435}\u{0440}\u{0435}\u{0442}\u{0430}\u{0449}\u{0438}\u{0442}\u{0435}", cfg.high_shelf_gain_db),
            _ => format!("Mid: {:.0} Hz {:+.1} dB \u{00B7} \u{043F}\u{0435}\u{0440}\u{0435}\u{0442}\u{0430}\u{0449}\u{0438}\u{0442}\u{0435}", cfg.mid_freq, cfg.mid_gain_db),
        });
    }
    changed
}

fn draw_spectrum(painter: &egui::Painter, rect: egui::Rect, levels: &[f32], peaks: &[f32], in_levels: &[f32]) {
    painter.rect_filled(rect, 10.0, rgba(8, 10, 16, 190));
    painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 16)), egui::StrokeKind::Inside);
    let n = levels.len();
    if n == 0 || rect.height() < 12.0 {
        return;
    }
    for (freq, label) in [(100.0f32, "100"), (200.0, "200"), (400.0, "400"), (800.0, "800"), (1600.0, "1.6k"), (3200.0, "3.2k"), (6400.0, "6.4k"), (12800.0, "12.8k")] {
        let x = eq_x(rect, freq);
        painter.line_segment([egui::pos2(x, rect.top() + 6.0), egui::pos2(x, rect.bottom() - 16.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 18)));
        painter.text(egui::pos2(x, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(9.0), C_MUTED);
    }
    let gap = 2.0f32;
    let bw = ((rect.width() - 16.0 - gap * ((n - 1) as f32)) / (n as f32)).max(1.0);
    let x0 = rect.left() + 8.0;
    let base_y = rect.bottom() - 16.0;
    let usable_h = (base_y - rect.top() - 8.0).max(8.0);
    for i in 0..n {
        if i < in_levels.len() {
            let ih = in_levels[i].clamp(0.0, 1.0) * usable_h;
            if ih > 1.0 {
                let x = x0 + (i as f32) * (bw + gap);
                painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, base_y - ih), egui::vec2(bw, ih)), 1.5, rgba(167, 139, 250, 84));
            }
        }
    }
    let bass_n = 8usize.min(n);
    let bass = levels[..bass_n].iter().sum::<f32>() / (bass_n as f32).max(1.0);
    let glow_alpha = (30.0 + 70.0 * bass.clamp(0.0, 1.0)) as u8;
    for i in 0..n {
        let lvl = levels[i].clamp(0.0, 1.0);
        let h = lvl * usable_h;
        if h > 2.0 {
            let t = i as f32 / ((n - 1) as f32).max(1.0);
            let x = x0 + (i as f32) * (bw + gap);
            let glow = egui::Rect::from_min_size(egui::pos2(x - 1.5, base_y - h - 2.0), egui::vec2(bw + 3.0, h + 2.0));
            painter.rect_filled(glow, 3.0, with_alpha(grad3(t), glow_alpha));
        }
    }
    let bands = 9usize;
    for i in 0..n {
        let t = i as f32 / ((n - 1) as f32).max(1.0);
        let x = x0 + (i as f32) * (bw + gap);
        let lvl = levels[i].clamp(0.0, 1.0);
        let h = lvl * usable_h;
        if h > 1.0 {
            let seg_h = h / (bands as f32);
            for s in 0..bands {
                let frac = s as f32 / ((bands - 1) as f32).max(1.0);
                let y_top = base_y - (s as f32 + 1.0) * seg_h;
                let seg = egui::Rect::from_min_size(egui::pos2(x, y_top), egui::vec2(bw, seg_h + 0.7));
                let mut col = mixc(rgba(10, 12, 20, 255), grad3(t), 0.32 + 0.68 * frac);
                col = mixc(col, C_WHITE, (frac * frac * 0.25 * lvl).clamp(0.0, 0.3));
                painter.rect_filled(seg, 1.2, with_alpha(col, (110.0 + 145.0 * frac) as u8));
            }
        }
        if i < peaks.len() {
            let ph = peaks[i].clamp(0.0, 1.0) * usable_h;
            if ph > 1.0 {
                let y = base_y - ph;
                painter.line_segment([egui::pos2(x, y), egui::pos2(x + bw, y)], egui::Stroke::new(1.6, rgba(255, 255, 255, 220)));
            }
        }
    }
    painter.line_segment([egui::pos2(rect.left() + 6.0, base_y), egui::pos2(rect.right() - 6.0, base_y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 36)));
}

fn draw_wave(painter: &egui::Painter, rect: egui::Rect, input: &[f32], output: &[f32]) {
    painter.rect_filled(rect, 10.0, rgba(8, 10, 16, 190));
    painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 16)), egui::StrokeKind::Inside);
    let mid = rect.center().y;
    painter.line_segment([egui::pos2(rect.left() + 6.0, mid), egui::pos2(rect.right() - 6.0, mid)], egui::Stroke::new(1.0, rgba(255, 255, 255, 36)));
    mirrored(painter, rect, input, false);
    mirrored(painter, rect, output, true);
}

fn mirrored(painter: &egui::Painter, rect: egui::Rect, data: &[f32], bright: bool) {
    if data.is_empty() {
        return;
    }
    let inner = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.top() + 4.0), egui::vec2((rect.width() - 16.0).max(8.0), (rect.height() - 8.0).max(4.0)));
    let cols = (inner.width() / 2.0) as usize;
    if cols == 0 {
        return;
    }
    let mid = inner.center().y;
    let half_h = (inner.height() * 0.5 - 2.0).max(1.0);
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
        if amp < 0.004 {
            continue;
        }
        let x = inner.left() + (col as f32) * 2.0;
        let y0 = mid - amp * half_h;
        let y1 = mid + amp * half_h;
        let base_col = if bright { grad3(amp) } else { C_PITCH };
        let glow_col = if bright { with_alpha(base_col, 52) } else { rgba(167, 139, 250, 34) };
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x - 1.0, y0), egui::vec2(3.0, (y1 - y0).max(1.0))), 1.0, glow_col);
        let core_col = if bright { with_alpha(base_col, 238) } else { rgba(196, 181, 253, 130) };
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, y0), egui::vec2(1.6, (y1 - y0).max(1.0))), 0.8, core_col);
    }
}
fn install_visuals(ctx: &egui::Context) {
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let v = &mut style.visuals;
    v.panel_fill = egui::Color32::TRANSPARENT;
    v.window_fill = rgba(12, 15, 24, 248);
    v.faint_bg_color = rgba(255, 255, 255, 10);
    v.extreme_bg_color = rgba(255, 255, 255, 12);
    v.selection.bg_fill = rgba(129, 140, 248, 190);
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
    apply_w(&mut v.widgets.inactive, rgba(255, 255, 255, 12), rgba(255, 255, 255, 22), 8);
    apply_w(&mut v.widgets.hovered, rgba(255, 255, 255, 24), rgba(255, 255, 255, 48), 8);
    apply_w(&mut v.widgets.active, rgba(129, 140, 248, 110), rgba(167, 155, 250, 200), 8);
    apply_w(&mut v.widgets.open, rgba(10, 13, 22, 248), rgba(255, 255, 255, 36), 8);
    v.widgets.noninteractive.bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.noninteractive.weak_bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(0.0, egui::Color32::TRANSPARENT);
    ctx.set_style_of(egui::Theme::Dark, style);
}

fn icon_btn(ui: &mut egui::Ui, kind: u8, tip: &str, active: bool, size: egui::Vec2, dot: bool) -> (bool, egui::Rect) {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter();
    let accent = C_CYAN;
    let fill = if active { rgba(56, 189, 248, 40) } else if resp.hovered() { rgba(255, 255, 255, 30) } else { rgba(255, 255, 255, 13) };
    painter.rect_filled(rect, 9.0, fill);
    let stroke_col = if active { with_alpha(accent, 160) } else { rgba(255, 255, 255, 24) };
    painter.rect_stroke(rect, 9.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    let cx = rect.center().x;
    let cy = rect.center().y;
    let col = if active { accent } else { C_SOFT };
    let stroke = egui::Stroke::new(1.8, col);
    let r = (size.x.min(size.y) * 0.28).max(5.0);
    match kind {
        0 => {
            let mut prev: Option<egui::Pos2> = None;
            for i in 0..=12 {
                let a = std::f32::consts::PI * (i as f32) / 12.0;
                let p = egui::pos2(cx + a.cos() * r, cy + 2.0 - a.sin() * r);
                if let Some(q) = prev {
                    painter.line_segment([q, p], stroke);
                }
                prev = Some(p);
            }
            painter.line_segment([egui::pos2(cx - r, cy + 2.0), egui::pos2(cx - r, cy + 6.0)], stroke);
            painter.line_segment([egui::pos2(cx + r, cy + 2.0), egui::pos2(cx + r, cy + 6.0)], stroke);
            let cup_l = egui::Rect::from_min_size(egui::pos2(cx - r - 3.0, cy + 3.0), egui::vec2(6.0, 10.0));
            let cup_r = egui::Rect::from_min_size(egui::pos2(cx + r - 3.0, cy + 3.0), egui::vec2(6.0, 10.0));
            painter.rect_filled(cup_l, 2.5, col);
            painter.rect_filled(cup_r, 2.5, col);
        }
        1 => {
            let mut prev: Option<egui::Pos2> = None;
            let start = egui::pos2(cx + r, cy - 1.0);
            for i in 0..=16 {
                let a = (i as f32) / 16.0 * 4.6;
                let p = egui::pos2(cx + a.cos() * r, cy - 1.0 + a.sin() * r);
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
        _ => {
            painter.line_segment([egui::pos2(cx - 5.0, cy - 5.0), egui::pos2(cx + 5.0, cy + 5.0)], stroke);
            painter.line_segment([egui::pos2(cx + 5.0, cy - 5.0), egui::pos2(cx - 5.0, cy + 5.0)], stroke);
        }
    }
    if dot {
        let dp = egui::pos2(rect.right() - 6.0, rect.top() + 6.0);
        painter.circle_filled(dp, 5.0, rgba(251, 191, 36, 70));
        painter.circle_filled(dp, 3.0, C_AMBER);
    }
    let clicked = resp.clicked();
    resp.on_hover_text(tip.to_owned());
    (clicked, rect)
}

fn device_segment(ui: &mut egui::Ui, id: &str, label: &str, devices: &[String], current: &mut Option<String>, width: f32) -> bool {
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
        let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(width, 12.0), egui::Sense::hover());
        ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(10.5), C_MUTED);
        let full = current.as_deref().unwrap_or("\u{041F}\u{043E} \u{0443}\u{043C}\u{043E}\u{043B}\u{0447}\u{0430}\u{043D}\u{0438}\u{044E}").to_string();
        let shown = truncate_chars(&full, 30);
        let inner = egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .width(width)
            .show_ui(ui, |ui| {
                if ui.selectable_value(current, None, "\u{041F}\u{043E} \u{0443}\u{043C}\u{043E}\u{043B}\u{0447}\u{0430}\u{043D}\u{0438}\u{044E}").changed() {
                    changed = true;
                }
                for name in devices {
                    if ui.selectable_value(current, Some(name.clone()), name.as_str()).changed() {
                        changed = true;
                    }
                }
            });
        inner.response.on_hover_text(full);
    });
    changed
}

impl VoiceApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_visuals(&cc.egui_ctx);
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
            Err(e) => format!("\u{041E}\u{0448}\u{0438}\u{0431}\u{043A}\u{0430} \u{0437}\u{0430}\u{043F}\u{0443}\u{0441}\u{043A}\u{0430}: {e}"),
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
            preset_msg_at: Instant::now(),
            preset_add_open: false,
            fft: FftAnalyzer::new(),
            fft_in: FftAnalyzer::new(),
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
            sp_prev_active: [false; PAD_COUNT],
        }
    }

    fn restart_engine(&mut self) {
        match self.engine.start(self.config.input_device.as_deref(), self.config.output_device.as_deref(), self.config.monitor_device.as_deref()) {
            Ok(s) => {
                self.status_message = s;
                self.needs_restart = false;
            }
            Err(e) => {
                self.status_message = format!("\u{041E}\u{0448}\u{0438}\u{0431}\u{043A}\u{0430} \u{0437}\u{0430}\u{043F}\u{0443}\u{0441}\u{043A}\u{0430}: {e}");
            }
        }
    }

    fn preset_match(&self, cfg: &Config) -> bool {
        let mut cur = self.config.clone();
        cur.input_device = None;
        cur.output_device = None;
        cur.monitor_device = None;
        cur.monitor_enabled = false;
        cur.viz_mode = 0;
        let mut want = cfg.clone();
        want.viz_mode = 0;
        cur == want
    }

    fn active_preset_name(&self) -> Option<String> {
        for (name, cfg) in &self.factory {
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

    fn active_user_preset_idx(&self) -> Option<usize> {
        self.user_presets.iter().position(|p| self.preset_match(&p.config))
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
        self.preset_message = format!("\u{0417}\u{0430}\u{0433}\u{0440}\u{0443}\u{0436}\u{0435}\u{043D} \u{043F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442}: {name}");
        self.preset_msg_at = Instant::now();
    }

    fn save_current_preset(&mut self) {
        let name = self.preset_name.trim().to_string();
        if name.is_empty() {
            self.preset_message = String::from("\u{0412}\u{0432}\u{0435}\u{0434}\u{0438}\u{0442}\u{0435} \u{0438}\u{043C}\u{044F} \u{043F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442}\u{0430}");
            self.preset_msg_at = Instant::now();
            return;
        }
        let mut cfg = self.config.clone();
        cfg.input_device = None;
        cfg.output_device = None;
        cfg.monitor_device = None;
        cfg.monitor_enabled = false;
        let mut message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{0441}\u{043E}\u{0445}\u{0440}\u{0430}\u{043D}\u{0451}\u{043D}: {name}");
        if let Some(existing) = self.user_presets.iter_mut().find(|p| p.name == name) {
            existing.config = cfg;
            message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{043E}\u{0431}\u{043D}\u{043E}\u{0432}\u{043B}\u{0451}\u{043D}: {name}");
        } else {
            self.user_presets.push(UserPreset { name: name.clone(), config: cfg });
        }
        let _ = save_user_presets(&self.user_presets);
        self.preset_message = message;
        self.preset_msg_at = Instant::now();
        self.preset_name.clear();
        self.dirty = true;
    }

    fn delete_user_preset(&mut self, idx: usize) {
        if idx < self.user_presets.len() {
            let removed = self.user_presets.remove(idx);
            let _ = save_user_presets(&self.user_presets);
            self.preset_message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{0443}\u{0434}\u{0430}\u{043B}\u{0451}\u{043D}: {}", removed.name);
            self.preset_msg_at = Instant::now();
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
        for i in 0..PAD_COUNT {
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

    fn draw_aurora(&self, ui: &mut egui::Ui) {
        let rect = ui.ctx().content_rect();
        let t = ui.ctx().input(|i| i.time);
        let mesh = aurora_mesh(rect, t, self.bg_energy, self.bg_bypass);
        ui.painter().with_clip_rect(rect).add(egui::Shape::mesh(Arc::new(mesh)));
    }
}
impl VoiceApp {
    fn header_bar(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(w, 42.0), egui::Sense::hover());
        let ctx = ui.ctx().clone();
        let cy = rect.center().y;
        let active = self.soundpad.active_pads();
        let featured_idx = self.sp_featured.filter(|p| active.contains(p)).or_else(|| active.first().copied());
        let featured_snap = featured_idx.map(|p| self.soundpad.pad_snapshot(p));
        let total_voices = self.soundpad.total_active_voices();
        let in_err = self.engine.in_error.load(Ordering::Relaxed);
        let out_err = self.engine.out_error.load(Ordering::Relaxed);
        let is_vb = self.config.output_device.as_deref().map(is_vbcable_input_device).unwrap_or(false);
        let rate_khz = (self.engine.ui_input_rate.max(1000) / 1000).max(1);
        let (pill_text, pill_col) = if in_err || out_err {
            ("Ошибка потока".to_string(), C_RED)
        } else if !is_vb {
            ("Нет VB-CABLE".to_string(), C_AMBER)
        } else if self.engine.main_ok {
            (format!("{rate_khz} kHz • Активен"), C_MINT)
        } else {
            ("Остановлен".to_string(), C_MUTED)
        };
        let mut tip_lines: Vec<String> = vec![self.status_message.clone()];
        if !self.engine.last_error.is_empty() {
            tip_lines.push(format!("Ошибка: {}", self.engine.last_error));
        }
        if self.needs_restart {
            tip_lines.push(String::from("Изменения устройств вступят в силу после перезапуска движка — кнопка перезапуска справа в строке маршрутизации."));
        }
        if !is_vb {
            tip_lines.push(String::from("Выход в Discord (VB-CABLE) не является CABLE Input: выберите CABLE Input, а на входе в Discord — CABLE Output."));
        }
        if let (Some(out_name), Some(mon_name)) = (&self.config.output_device, &self.config.monitor_device) {
            if out_name == mon_name {
                tip_lines.push(String::from("Прослушка отдельно невозможна: для выхода и прослушки выбран один и тот же endpoint."));
            }
        }
        let dropped_main = self.meters.dropped_main_blocks();
        let dropped_mon = self.meters.dropped_monitor_blocks();
        if dropped_main > 0 || dropped_mon > 0 {
            tip_lines.push(format!("Пропущено блоков: выход {dropped_main}, прослушка {dropped_mon}"));
        }
        if !self.preset_message.is_empty() {
            tip_lines.push(self.preset_message.clone());
        }
        if !self.engine.last_error.is_empty() && self.engine.in_ok && self.engine.out_ok && !in_err && !out_err {
            tip_lines.push(String::from("Некритичная ошибка мониторинга."));
        }
        let tip_text = tip_lines.join("\n");
        let logo = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, cy - 13.0), egui::vec2(26.0, 26.0));
        let title_x = logo.right() + 8.0;
        let tabs_y = cy - 15.0;
        let tab0 = egui::Rect::from_min_size(egui::pos2(title_x + 116.0, tabs_y), egui::vec2(96.0, 30.0));
        let tab1 = egui::Rect::from_min_size(egui::pos2(tab0.right() + 6.0, tabs_y), egui::vec2(96.0, 30.0));
        let left_end = tab1.right();
        let wins_x = rect.right() - 8.0 - (34.0 * 3.0 + 8.0);
        let bypass_rect = egui::Rect::from_min_size(egui::pos2(wins_x - 8.0 - 104.0, cy - 16.0), egui::vec2(104.0, 32.0));
        let pill_rect = egui::Rect::from_min_size(egui::pos2(bypass_rect.left() - 8.0 - 172.0, cy - 13.0), egui::vec2(172.0, 26.0));
        let right_start = pill_rect.left();
        let avail_cap = (right_start - left_end - 16.0).max(120.0);
        let cap_w = avail_cap.clamp(120.0, 360.0);
        let mut cap_x = rect.center().x - cap_w * 0.5;
        if cap_x < left_end + 8.0 {
            cap_x = left_end + 8.0;
        }
        if cap_x + cap_w > right_start - 8.0 {
            cap_x = (right_start - 8.0 - cap_w).max(left_end + 8.0);
        }
        let cap_rect = egui::Rect::from_min_size(egui::pos2(cap_x, cy - 15.0), egui::vec2(cap_w, 30.0));
        let drag_resp = ui.interact(rect, ui.scope_id().with("win_drag"), egui::Sense::click_and_drag());
        let painter = ui.painter();
        painter.rect_filled(rect, 12.0, rgba(15, 18, 28, 190));
        let glare = egui::Rect::from_min_size(egui::pos2(rect.left() + 14.0, rect.top() + 1.0), egui::vec2((rect.width() - 28.0).max(0.0), 1.0));
        painter.rect_filled(glare, 0.5, rgba(255, 255, 255, 34));
        painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 22)), egui::StrokeKind::Inside);
        painter.rect_filled(logo.expand(2.0), 10.0, with_alpha(C_INDIGO, 56));
        painter.rect_filled(logo, 8.0, mixc(C_INDIGO, C_PINK, 0.18));
        painter.rect_stroke(logo, 8.0, egui::Stroke::new(1.0, with_alpha(C_WHITE, 90)), egui::StrokeKind::Inside);
        painter.text(logo.center(), egui::Align2::CENTER_CENTER, "M", egui::FontId::monospace(14.0), C_WHITE);
        painter.text(egui::pos2(title_x, cy), egui::Align2::LEFT_CENTER, "MICGOVORIK", egui::FontId::proportional(14.5), C_WHITE);
        for (idx, label, trect) in [(0u8, "Микрофон", tab0), (1u8, "Саундпад", tab1)] {
            let t_resp = ui.interact(trect, ui.scope_id().with(("tab_btn", idx)), egui::Sense::click());
            let is_active = self.tab == idx;
            let p = ui.painter();
            let fill = if is_active {
                rgba(129, 140, 248, 44)
            } else if t_resp.hovered() {
                rgba(255, 255, 255, 26)
            } else {
                rgba(255, 255, 255, 12)
            };
            p.rect_filled(trect, 9.0, fill);
            p.rect_stroke(trect, 9.0, egui::Stroke::new(1.0, if is_active { with_alpha(C_INDIGO_L, 180) } else { rgba(255, 255, 255, 24) }), egui::StrokeKind::Inside);
            if is_active {
                let bar = egui::Rect::from_min_size(egui::pos2(trect.left() + 12.0, trect.bottom() - 5.0), egui::vec2(trect.width() - 24.0, 3.0));
                let glow = egui::Rect::from_min_size(egui::pos2(bar.left() - 2.0, bar.top() - 1.5), egui::vec2(bar.width() + 4.0, 6.0));
                p.rect_filled(glow, 3.0, rgba(129, 140, 248, 60));
                grad_h(&p, bar, C_CYAN, C_PINK);
            }
            p.text(trect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.5), if is_active { C_WHITE } else { C_SOFT });
            t_resp.clone().on_hover_text(if idx == 0 { "Голосовой DSP: микрофон, эффекты и эквалайзер" } else { "Саундпад: пэды, хоткеи и воспроизведение" });
            if t_resp.clicked() {
                self.tab = idx;
            }
        }
        let cp = ui.painter();
        cp.rect_filled(cap_rect, 15.0, rgba(255, 255, 255, 11));
        cp.rect_stroke(cap_rect, 15.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 20)), egui::StrokeKind::Inside);
        if let Some(snap) = &featured_snap {
            let accent = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
            cp.circle_filled(egui::pos2(cap_rect.left() + 16.0, cap_rect.center().y), 4.0, accent);
            cp.circle_filled(egui::pos2(cap_rect.left() + 16.0, cap_rect.center().y), 8.0, with_alpha(accent, 60));
            let name_rect = egui::Rect::from_min_size(egui::pos2(cap_rect.left() + 26.0, cap_rect.top() + 2.0), egui::vec2(138.0, 26.0));
            cp.with_clip_rect(name_rect).text(name_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&snap.name, 20), egui::FontId::proportional(12.5), C_TEXT);
            let prog_w = (cap_w - 26.0 - 138.0 - 40.0 - 62.0).max(36.0);
            let track = egui::Rect::from_min_size(egui::pos2(cap_rect.left() + 170.0, cap_rect.center().y - 2.0), egui::vec2(prog_w, 4.0));
            cp.rect_filled(track, 2.0, rgba(255, 255, 255, 16));
            let fw = track.width() * snap.progress.clamp(0.0, 1.0);
            if fw > 2.0 {
                grad_h(&cp, egui::Rect::from_min_size(track.min, egui::vec2(fw, 4.0)), C_CYAN, C_PINK);
            }
            let pct_rect = egui::Rect::from_min_size(egui::pos2(track.right() + 6.0, cap_rect.top() + 2.0), egui::vec2(34.0, 26.0));
            cp.with_clip_rect(pct_rect).text(pct_rect.left_center(), egui::Align2::LEFT_CENTER, format!("{:.0}%", snap.progress.clamp(0.0, 1.0) * 100.0), egui::FontId::monospace(11.0), C_MUTED);
            let stop_rect = egui::Rect::from_min_size(egui::pos2(cap_rect.right() - 58.0, cap_rect.center().y - 11.0), egui::vec2(52.0, 22.0));
            let stop_resp = ui.interact(stop_rect, ui.scope_id().with("cap_stop"), egui::Sense::click());
            let sp2 = ui.painter();
            sp2.rect_filled(stop_rect, 11.0, if stop_resp.hovered() { rgba(229, 83, 75, 170) } else { rgba(229, 83, 75, 100) });
            sp2.rect_stroke(stop_rect, 11.0, egui::Stroke::new(1.0, rgba(248, 113, 113, 150)), egui::StrokeKind::Inside);
            sp2.text(stop_rect.center(), egui::Align2::CENTER_CENTER, "Стоп", egui::FontId::proportional(11.5), C_WHITE);
            stop_resp.clone().on_hover_text(format!("Остановить пэд «{}»", snap.name));
            if stop_resp.clicked() {
                self.soundpad.stop_pad(snap.index);
            }
            let others = active.len().saturating_sub(1);
            let cap_tip = if others > 0 {
                format!("Пэд «{}»: {:.0}% · ещё {} · голосов {}", snap.name, snap.progress.clamp(0.0, 1.0) * 100.0, others, total_voices)
            } else {
                format!("Пэд «{}»: {:.0}% · голосов {}", snap.name, snap.progress.clamp(0.0, 1.0) * 100.0, total_voices)
            };
            let cap_hover = ui.interact(cap_rect, ui.scope_id().with("cap_hover"), egui::Sense::hover());
            cap_hover.on_hover_text(cap_tip);
        } else {
            cp.with_clip_rect(cap_rect).text(egui::pos2(cap_rect.left() + 16.0, cap_rect.center().y), egui::Align2::LEFT_CENTER, "Саундпад молчит", egui::FontId::proportional(12.0), C_MUTED);
            let cap_hover = ui.interact(cap_rect, ui.scope_id().with("cap_hover2"), egui::Sense::hover());
            cap_hover.on_hover_text("Саундпад сейчас ничего не играет");
        }
        let pill_resp = ui.interact(pill_rect, ui.scope_id().with("status_pill"), egui::Sense::hover());
        let pp = ui.painter();
        pp.rect_filled(pill_rect, 13.0, with_alpha(pill_col, 34));
        pp.rect_stroke(pill_rect, 13.0, egui::Stroke::new(1.0, with_alpha(pill_col, 170)), egui::StrokeKind::Inside);
        pp.circle_filled(egui::pos2(pill_rect.left() + 13.0, pill_rect.center().y), 6.0, with_alpha(pill_col, 70));
        pp.circle_filled(egui::pos2(pill_rect.left() + 13.0, pill_rect.center().y), 3.5, pill_col);
        pp.with_clip_rect(egui::Rect::from_min_size(egui::pos2(pill_rect.left() + 22.0, pill_rect.top()), egui::vec2(pill_rect.width() - 26.0, pill_rect.height()))).text(egui::pos2(pill_rect.left() + 22.0, pill_rect.center().y), egui::Align2::LEFT_CENTER, truncate_chars(&pill_text, 22), egui::FontId::proportional(12.0), pill_col);
        pill_resp.on_hover_text(tip_text);
        let by_resp = ui.interact(bypass_rect, ui.scope_id().with("bypass_btn"), egui::Sense::click());
        let bp = ui.painter();
        if self.config.bypass {
            grad_h(&bp, bypass_rect, egui::Color32::from_rgb(245, 158, 11), egui::Color32::from_rgb(249, 115, 22));
            bp.rect_stroke(bypass_rect, 9.0, egui::Stroke::new(1.0, rgba(251, 191, 36, 220)), egui::StrokeKind::Inside);
            bp.text(bypass_rect.center(), egui::Align2::CENTER_CENTER, "BYPASS", egui::FontId::proportional(12.5), rgba(26, 14, 2, 255));
        } else {
            bp.rect_filled(bypass_rect, 9.0, if by_resp.hovered() { rgba(255, 255, 255, 28) } else { rgba(255, 255, 255, 13) });
            bp.rect_stroke(bypass_rect, 9.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
            bp.text(bypass_rect.center(), egui::Align2::CENTER_CENTER, "BYPASS", egui::FontId::proportional(12.5), C_SOFT);
        }
        by_resp.clone().on_hover_text("Обход голосового DSP. Финальный лимитер и саундпад продолжают работать");
        if by_resp.clicked() {
            self.config.bypass = !self.config.bypass;
            self.dirty = true;
        }
        for kind in 0..3u8 {
            let wrect = egui::Rect::from_min_size(egui::pos2(wins_x + (kind as f32) * 38.0, cy - 15.0), egui::vec2(34.0, 30.0));
            let w_resp = ui.interact(wrect, ui.scope_id().with(("win_btn", kind)), egui::Sense::click());
            let wp = ui.painter();
            let fill = if kind == 2 && w_resp.hovered() {
                rgba(229, 83, 75, 160)
            } else if w_resp.hovered() {
                rgba(255, 255, 255, 30)
            } else {
                rgba(255, 255, 255, 12)
            };
            wp.rect_filled(wrect, 9.0, fill);
            wp.rect_stroke(wrect, 9.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 24)), egui::StrokeKind::Inside);
            let cx = wrect.center().x;
            let cyy = wrect.center().y;
            let stroke = egui::Stroke::new(1.6, C_SOFT);
            match kind {
                0 => {
                    wp.line_segment([egui::pos2(cx, cyy - 8.0), egui::pos2(cx, cyy + 2.0)], stroke);
                    wp.line_segment([egui::pos2(cx - 4.0, cyy - 2.0), egui::pos2(cx, cyy + 2.0)], stroke);
                    wp.line_segment([egui::pos2(cx + 4.0, cyy - 2.0), egui::pos2(cx, cyy + 2.0)], stroke);
                    let trayr = egui::Rect::from_min_max(egui::pos2(cx - 9.0, cyy + 4.0), egui::pos2(cx + 9.0, cyy + 10.0));
                    wp.rect_stroke(trayr, 2.0, stroke, egui::StrokeKind::Inside);
                }
                1 => {
                    let sq = egui::Rect::from_center_size(egui::pos2(cx, cyy), egui::vec2(13.0, 13.0));
                    wp.rect_stroke(sq, 2.0, stroke, egui::StrokeKind::Inside);
                }
                _ => {
                    wp.line_segment([egui::pos2(cx - 6.0, cyy - 6.0), egui::pos2(cx + 6.0, cyy + 6.0)], stroke);
                    wp.line_segment([egui::pos2(cx + 6.0, cyy - 6.0), egui::pos2(cx - 6.0, cyy + 6.0)], stroke);
                }
            }
            w_resp.clone().on_hover_text(match kind {
                0 => "Свернуть в трей",
                1 => "Развернуть / восстановить",
                _ => "Закрыть (в трей)",
            });
            if w_resp.clicked() {
                match kind {
                    0 => self.hide_to_tray(&ctx),
                    1 => {
                        self.maximized = !self.maximized;
                        let m = self.maximized;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(m));
                    }
                    _ => self.hide_to_tray(&ctx),
                }
            }
        }
        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag_resp.double_clicked() {
            if let Some(p) = drag_resp.interact_pointer_pos() {
                let inside = tab0.contains(p)
                    || tab1.contains(p)
                    || cap_rect.contains(p)
                    || pill_rect.contains(p)
                    || bypass_rect.contains(p)
                    || egui::Rect::from_min_size(egui::pos2(wins_x, cy - 15.0), egui::vec2(110.0, 30.0)).contains(p);
                if !inside {
                    self.maximized = !self.maximized;
                    let m = self.maximized;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(m));
                }
            }
        }
    }

    fn routing_bar(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(w, 44.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 12.0, rgba(15, 18, 28, 175));
        let glare = egui::Rect::from_min_size(egui::pos2(rect.left() + 14.0, rect.top() + 1.0), egui::vec2((rect.width() - 28.0).max(0.0), 1.0));
        painter.rect_filled(glare, 0.5, rgba(255, 255, 255, 30));
        painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 20)), egui::StrokeKind::Inside);
        let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 10.0, rect.top() + 4.0), egui::pos2(rect.right() - 10.0, rect.bottom() - 4.0));
        let msg_fresh = !self.preset_message.is_empty() && self.preset_msg_at.elapsed() < Duration::from_secs(6);
        if !msg_fresh && !self.preset_message.is_empty() {
            self.preset_message.clear();
        }
        let msg_clone = if msg_fresh { self.preset_message.clone() } else { String::new() };
        let active_user = self.active_user_preset_idx();
        let active_name = self.active_preset_name().unwrap_or_else(|| String::from("Пресет"));
        let del_w = if active_user.is_some() { 44.0 } else { 0.0 };
        let msg_w = if msg_fresh { 160.0 } else { 0.0 };
        let right_w = 204.0 + 44.0 + del_w + msg_w;
        let seg_w = ((inner.width() - right_w - 68.0 - 60.0) / 3.0).clamp(120.0, 300.0);
        let mon_now = self.config.monitor_enabled;
        let restart_dot = self.needs_restart;
        let add_open_now = self.preset_add_open;
        let mut dev_changed = false;
        let mut mon_toggle = false;
        let mut restart_clicked = false;
        let mut plus_clicked = false;
        let mut delete_clicked = false;
        let mut pending_f: Option<usize> = None;
        let mut pending_u: Option<usize> = None;
        let plus_rect: Option<egui::Rect>;
        {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing = egui::vec2(10.0, 0.0);
            child.style_mut().spacing.button_padding = egui::vec2(6.0, 2.0);
            if device_segment(&mut child, "in_dev", "Микрофон", &self.input_devices, &mut self.config.input_device, seg_w) {
                dev_changed = true;
            }
            if device_segment(&mut child, "out_dev", "Выход (VB-CABLE)", &self.output_devices, &mut self.config.output_device, seg_w) {
                dev_changed = true;
            }
            if device_segment(&mut child, "mon_dev", "Прослушка", &self.output_devices, &mut self.config.monitor_device, seg_w) {
                dev_changed = true;
            }
            let (mc, _mr) = icon_btn(&mut child, 0, "Прослушка в наушники: слышать обработанный голос", mon_now, egui::vec2(34.0, 34.0), false);
            if mc {
                mon_toggle = true;
            }
            let (rc, _rr) = icon_btn(&mut child, 1, "Обновить список устройств и перезапустить движок", false, egui::vec2(34.0, 34.0), restart_dot);
            if rc {
                restart_clicked = true;
            }
            let spacer = (child.available_width() - right_w).max(0.0);
            child.add_space(spacer);
            if msg_fresh {
                let (mrect, mresp) = child.allocate_exact_size(egui::vec2(150.0, 34.0), egui::Sense::hover());
                child.painter().with_clip_rect(mrect).text(mrect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&msg_clone, 24), egui::FontId::proportional(11.5), C_MUTED);
                mresp.on_hover_text(msg_clone.clone());
            }
            child.vertical(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(204.0, 12.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Пресет", egui::FontId::proportional(10.5), C_MUTED);
                egui::ComboBox::from_id_salt("preset_combo")
                    .selected_text(truncate_chars(&active_name, 26))
                    .width(204.0)
                    .show_ui(ui, |ui| {
                        ui.label(egui::RichText::new("Заводские").size(11.0).color(C_MUTED));
                        for (i, (name, _cfg)) in self.factory.iter().enumerate() {
                            if ui.selectable_label(false, *name).clicked() {
                                pending_f = Some(i);
                            }
                        }
                        ui.separator();
                        ui.label(egui::RichText::new("Мои пресеты").size(11.0).color(C_MUTED));
                        if self.user_presets.is_empty() {
                            ui.label(egui::RichText::new("Пока нет — нажмите +").size(11.5).color(C_MUTED));
                        }
                        for (i, p) in self.user_presets.iter().enumerate() {
                            if ui.selectable_label(false, p.name.as_str()).clicked() {
                                pending_u = Some(i);
                            }
                        }
                    })
                    .response
                    .on_hover_text("Выбрать пресет голосового DSP");
            });
            let (pc, prect) = icon_btn(&mut child, 2, "Сохранить текущий набор как пользовательский пресет", add_open_now, egui::vec2(34.0, 34.0), false);
            if pc {
                plus_clicked = true;
            }
            plus_rect = Some(prect);
            if active_user.is_some() {
                let (dc, _dr) = icon_btn(&mut child, 3, "Удалить активный пользовательский пресет", false, egui::vec2(34.0, 34.0), false);
                if dc {
                    delete_clicked = true;
                }
            }
        }
        if dev_changed {
            self.needs_restart = true;
            self.dirty = true;
        }
        if mon_toggle {
            self.config.monitor_enabled = !self.config.monitor_enabled;
            self.dirty = true;
        }
        if restart_clicked {
            let (ins, outs) = enumerate_devices();
            self.input_devices = ins;
            self.output_devices = outs;
            self.restart_engine();
        }
        if let Some(i) = pending_f {
            if let Some((name, cfg)) = self.factory.get(i).cloned() {
                self.apply_preset(&cfg, name);
            }
        }
        if let Some(i) = pending_u {
            if let Some(p) = self.user_presets.get(i).cloned() {
                self.apply_preset(&p.config, &p.name.clone());
            }
        }
        if delete_clicked {
            if let Some(i) = active_user {
                self.delete_user_preset(i);
            }
        }
        if plus_clicked {
            self.preset_add_open = !self.preset_add_open;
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
                            .fill(rgba(13, 16, 26, 248))
                            .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 28)))
                            .corner_radius(12.0)
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(232.0);
                                ui.label(egui::RichText::new("Новый пресет").size(13.0).strong().color(C_TEXT));
                                ui.add_space(6.0);
                                let resp = ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text("Название пресета").desired_width(232.0));
                                if resp.has_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                                    save_req = true;
                                }
                                if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                                    cancel_req = true;
                                }
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if glass_btn(ui, "Сохранить", egui::vec2(92.0, 26.0), 1, C_INDIGO, true).clicked() {
                                        save_req = true;
                                    }
                                    if glass_btn(ui, "Отмена", egui::vec2(80.0, 26.0), 0, C_INDIGO, true).clicked() {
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
    }
}
impl VoiceApp {
    fn mic_page(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let gap = 10.0f32;
        let total_w = (area.width() - 2.0 * gap).max(300.0);
        let lw = total_w * 0.33;
        let cw = total_w * 0.34;
        let rw = total_w - lw - cw;
        let left_rect = egui::Rect::from_min_size(area.min, egui::vec2(lw, area.height()));
        let center_rect = egui::Rect::from_min_size(egui::pos2(area.left() + lw + gap, area.top()), egui::vec2(cw, area.height()));
        let right_rect = egui::Rect::from_min_size(egui::pos2(area.left() + lw + gap + cw + gap, area.top()), egui::vec2(rw, area.height()));
        self.left_column(ui, left_rect);
        self.center_column(ui, center_rect);
        self.right_column(ui, right_rect);
    }

    fn left_column(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        let card1_h = (rect.height() * 0.54).max(200.0);
        let card2_h = (rect.height() - card1_h - 10.0).max(160.0);
        let r1 = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), card1_h));
        let noise_on = self.config.noise_enabled;
        let (mut body, ch) = begin_card(&mut col, r1, "\u{0412}\u{0445}\u{043E}\u{0434} \u{0438} \u{0448}\u{0443}\u{043C}\u{043E}\u{0434}\u{0430}\u{0432}", C_INDIGO, (C_CYAN, C_INDIGO), noise_on, Some(&mut self.config.noise_enabled), None);
        if ch {
            self.dirty = true;
        }
        let bw = (r1.width() - 24.0).max(60.0);
        let body_h = (card1_h - 50.0).max(120.0);
        let slot = ((body_h - 46.0) / 5.0).clamp(36.0, 64.0);
        if neon_slider(&mut body, "input_gain", &mut self.config.input_gain_db, -12.0..=36.0, 0.0, "Input Gain", "dB", bw, slot, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        let mut mix_pct = self.config.noise_mix * 100.0;
        if neon_slider(&mut body, "noise_mix", &mut mix_pct, 0.0..=100.0, 100.0, "RNNoise Mix", "%", bw, slot, C_CYAN, C_INDIGO) {
            self.config.noise_mix = (mix_pct / 100.0).clamp(0.0, 1.0);
            self.dirty = true;
        }
        if neon_slider(&mut body, "hp_freq", &mut self.config.hp_freq, 40.0..=160.0, 80.0, "High-Pass", "Hz", bw, slot, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        {
            let mut on = self.config.agc_enabled;
            let agc_db = self.agc_display_db;
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                module_switch(ui, &mut on, C_CYAN, C_INDIGO);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(44.0, 19.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "AGC", egui::FontId::proportional(12.0), C_SOFT);
                let aw = ui.available_width();
                let (brect, _br) = ui.allocate_exact_size(egui::vec2(aw.max(40.0), 19.0), egui::Sense::hover());
                let bcol = if agc_db >= 0.0 { C_MINT } else { C_MUTED };
                ui.painter().with_clip_rect(brect).text(brect.right_center(), egui::Align2::RIGHT_CENTER, format!("{agc_db:+.1} \u{0434}\u{0411}"), egui::FontId::monospace(12.0), bcol);
            });
            if on != self.config.agc_enabled {
                self.config.agc_enabled = on;
                self.dirty = true;
            }
        }
        if neon_slider(&mut body, "agc_target", &mut self.config.agc_target_db, -24.0..=-6.0, -14.0, "\u{0426}\u{0435}\u{043B}\u{0435}\u{0432}\u{043E}\u{0439} \u{0443}\u{0440}\u{043E}\u{0432}\u{0435}\u{043D}\u{044C}", "dBFS", bw, slot, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        {
            let mut on = self.config.gate_enabled;
            let lamp_on = self.gate_lamp;
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                module_switch(ui, &mut on, C_CYAN, C_INDIGO);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(84.0, 19.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Noise Gate", egui::FontId::proportional(12.0), C_SOFT);
                let aw = ui.available_width();
                let (brect, _br) = ui.allocate_exact_size(egui::vec2(aw.max(40.0), 19.0), egui::Sense::hover());
                let p = ui.painter();
                let dc = if lamp_on { C_MINT } else { rgba(148, 160, 184, 150) };
                p.circle_filled(egui::pos2(brect.right() - 44.0, brect.center().y), 8.0, with_alpha(dc, if lamp_on { 80 } else { 26 }));
                p.circle_filled(egui::pos2(brect.right() - 44.0, brect.center().y), 4.0, dc);
                p.text(egui::pos2(brect.right() - 34.0, brect.center().y), egui::Align2::LEFT_CENTER, if lamp_on { "GATE" } else { "gate" }, egui::FontId::monospace(10.0), dc);
            });
            if on != self.config.gate_enabled {
                self.config.gate_enabled = on;
                self.dirty = true;
            }
        }
        if neon_slider(&mut body, "gate_thr", &mut self.config.gate_threshold_db, -70.0..=-10.0, -45.0, "Gate Threshold", "dB", bw, slot, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        let r2 = egui::Rect::from_min_size(egui::pos2(rect.left(), r1.bottom() + 10.0), egui::vec2(rect.width(), card2_h));
        let comp_on = self.config.comp_enabled;
        let (mut body2, ch2) = begin_card(&mut col, r2, "\u{041A}\u{043E}\u{043C}\u{043F}\u{0440}\u{0435}\u{0441}\u{0441}\u{043E}\u{0440} \u{0438} \u{043B}\u{0438}\u{043C}\u{0438}\u{0442}\u{0435}\u{0440}", C_INDIGO, (C_CYAN, C_INDIGO), comp_on, Some(&mut self.config.comp_enabled), None);
        if ch2 {
            self.dirty = true;
        }
        let bw2 = (r2.width() - 24.0).max(60.0);
        let body2_h = (card2_h - 50.0).max(120.0);
        let slot2 = ((body2_h - 26.0) / 5.0).clamp(34.0, 56.0);
        if neon_slider(&mut body2, "comp_thr", &mut self.config.comp_threshold_db, -36.0..=0.0, -18.0, "Threshold", "dB", bw2, slot2, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "comp_ratio", &mut self.config.comp_ratio, 1.0..=20.0, 4.0, "Ratio", ":1", bw2, slot2, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "comp_makeup", &mut self.config.comp_makeup_db, 0.0..=24.0, 0.0, "Makeup Gain", "dB", bw2, slot2, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "comp_attack", &mut self.config.comp_attack_ms, 0.1..=100.0, 10.0, "Attack", "ms", bw2, slot2, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "comp_release", &mut self.config.comp_release_ms, 10.0..=1000.0, 150.0, "Release", "ms", bw2, slot2, C_CYAN, C_INDIGO) {
            self.dirty = true;
        }
        body2.add_space(4.0);
        let gr = self.gr_display_db;
        gr_bar(&mut body2, gr);
    }

    fn center_column(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        let top_h = (rect.height() * 0.52).max(200.0);
        let bot_h = (rect.height() - top_h - 10.0).max(180.0);
        let rtop = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), top_h));
        let (mut body, ch) = begin_card(&mut col, rtop, "\u{0421}\u{043F}\u{0435}\u{043A}\u{0442}\u{0440} \u{0438} \u{0443}\u{0440}\u{043E}\u{0432}\u{043D}\u{0438}", C_CYAN, (C_CYAN, C_INDIGO), true, None, Some(&mut self.config.viz_mode));
        if ch {
            self.dirty = true;
        }
        let bw = (rtop.width() - 24.0).max(60.0);
        let body_h = (top_h - 50.0).max(120.0);
        let vu_in = self.vu_in_db;
        let vu_in_p = self.vu_in_peak;
        let vu_out = self.vu_out_db;
        let vu_out_p = self.vu_out_peak;
        level_bar(&mut body, "IN", vu_in, vu_in_p);
        body.add_space(4.0);
        level_bar(&mut body, "OUT", vu_out, vu_out_p);
        body.add_space(8.0);
        let spec_h = (body_h - 48.0).max(60.0);
        let (srect, _sr) = body.allocate_exact_size(egui::vec2(bw, spec_h), egui::Sense::hover());
        match self.config.viz_mode {
            1 => {
                draw_wave(body.painter(), srect, &self.wave_in, &self.wave_out);
            }
            2 => {
                let sh = (srect.height() * 0.58 - 3.0).max(30.0);
                let spec_rect = egui::Rect::from_min_size(srect.min, egui::vec2(srect.width(), sh));
                draw_spectrum(body.painter(), spec_rect, &self.fft.levels, &self.fft.peaks, &self.fft_in.levels);
                let wave_rect = egui::Rect::from_min_size(egui::pos2(srect.left(), spec_rect.bottom() + 6.0), egui::vec2(srect.width(), (srect.height() - sh - 6.0).max(20.0)));
                draw_wave(body.painter(), wave_rect, &self.wave_in, &self.wave_out);
            }
            _ => {
                draw_spectrum(body.painter(), srect, &self.fft.levels, &self.fft.peaks, &self.fft_in.levels);
            }
        }
        let vad_on = self.vad_level > 0.5;
        let _ = vad_on;
        let rbot = egui::Rect::from_min_size(egui::pos2(rect.left(), rtop.bottom() + 10.0), egui::vec2(rect.width(), bot_h));
        let mut eq_on = self.config.low_shelf_enabled || self.config.mid_enabled || self.config.high_shelf_enabled;
        let eq_enabled_now = eq_on;
        let (mut body2, ch2) = begin_card(&mut col, rbot, "3-Band EQ", C_PINK, (C_CYAN, C_PINK), eq_enabled_now, Some(&mut eq_on), None);
        if ch2 {
            self.config.low_shelf_enabled = eq_on;
            self.config.mid_enabled = eq_on;
            self.config.high_shelf_enabled = eq_on;
            self.dirty = true;
        }
        let bw2 = (rbot.width() - 24.0).max(60.0);
        let (crect, _cr) = body2.allocate_exact_size(egui::vec2(bw2, 104.0), egui::Sense::hover());
        if eq_curve(&mut body2, crect, &mut self.config) {
            self.dirty = true;
        }
        body2.add_space(8.0);
        let body2_h = (bot_h - 50.0).max(140.0);
        let slot = ((body2_h - 112.0) / 4.0).clamp(34.0, 48.0);
        if neon_slider(&mut body2, "eq_low", &mut self.config.low_shelf_gain_db, -15.0..=15.0, 0.0, "Low", "dB", bw2, slot, C_CYAN, C_PINK) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "eq_mid_freq", &mut self.config.mid_freq, 400.0..=2500.0, 1000.0, "Mid Freq", "Hz", bw2, slot, C_CYAN, C_PINK) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "eq_mid_gain", &mut self.config.mid_gain_db, -15.0..=15.0, 0.0, "Mid Gain", "dB", bw2, slot, C_CYAN, C_PINK) {
            self.dirty = true;
        }
        if neon_slider(&mut body2, "eq_high", &mut self.config.high_shelf_gain_db, -15.0..=15.0, 0.0, "High", "dB", bw2, slot, C_CYAN, C_PINK) {
            self.dirty = true;
        }
    }

    fn right_column(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        let cw = ((rect.width() - 10.0) * 0.5).max(80.0);
        let chh = ((rect.height() - 10.0) * 0.5).max(100.0);
        let rp = egui::Rect::from_min_size(rect.min, egui::vec2(cw, chh));
        let rs = egui::Rect::from_min_size(egui::pos2(rect.left() + cw + 10.0, rect.top()), egui::vec2(cw, chh));
        let rr = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.top() + chh + 10.0), egui::vec2(cw, chh));
        let rv = egui::Rect::from_min_size(egui::pos2(rect.left() + cw + 10.0, rect.top() + chh + 10.0), egui::vec2(cw, chh));
        let body_h = (chh - 50.0).max(90.0);
        let bw = (cw - 24.0).max(60.0);
        {
            let on = self.config.pitch_enabled;
            let (mut body, chg) = begin_card(&mut col, rp, "\u{041F}\u{0438}\u{0442}\u{0447}-\u{0448}\u{0438}\u{0444}\u{0442}\u{0435}\u{0440}", C_PITCH, (C_PITCH, C_PINK), on, Some(&mut self.config.pitch_enabled), None);
            if chg {
                self.dirty = true;
            }
            let slot = (body_h / 2.0).clamp(36.0, 88.0);
            body.add_space(((body_h - 2.0 * slot) * 0.5).max(0.0));
            if neon_slider(&mut body, "pitch_shift", &mut self.config.pitch_semitones, -12.0..=12.0, 0.0, "\u{0421}\u{0434}\u{0432}\u{0438}\u{0433}", "\u{0441}\u{0442}.", bw, slot, C_PITCH, C_PINK) {
                self.dirty = true;
            }
            let mut pct = self.config.pitch_mix * 100.0;
            if neon_slider(&mut body, "pitch_mix", &mut pct, 0.0..=100.0, 100.0, "Mix", "%", bw, slot, C_PITCH, C_PINK) {
                self.config.pitch_mix = (pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
        }
        {
            let on = self.config.saturation_enabled;
            let (mut body, chg) = begin_card(&mut col, rs, "\u{0421}\u{0430}\u{0442}\u{0443}\u{0440}\u{0430}\u{0446}\u{0438}\u{044F}", C_SAT, (C_AMBER, egui::Color32::from_rgb(249, 115, 22)), on, Some(&mut self.config.saturation_enabled), None);
            if chg {
                self.dirty = true;
            }
            let slot = (body_h / 2.0).clamp(36.0, 88.0);
            body.add_space(((body_h - 2.0 * slot) * 0.5).max(0.0));
            let mut pct = self.config.saturation_drive * 100.0;
            if neon_slider(&mut body, "sat_drive", &mut pct, 0.0..=100.0, 35.0, "Drive", "%", bw, slot, C_AMBER, egui::Color32::from_rgb(249, 115, 22)) {
                self.config.saturation_drive = (pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            let mut pct2 = self.config.saturation_mix * 100.0;
            if neon_slider(&mut body, "sat_mix", &mut pct2, 0.0..=100.0, 60.0, "Mix", "%", bw, slot, C_AMBER, egui::Color32::from_rgb(249, 115, 22)) {
                self.config.saturation_mix = (pct2 / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
        }
        {
            let on = self.config.radio_enabled;
            let (mut body, chg) = begin_card(&mut col, rr, "\u{0420}\u{0430}\u{0446}\u{0438}\u{044F}", C_RADIO, (C_RADIO, C_REVERB), on, Some(&mut self.config.radio_enabled), None);
            if chg {
                self.dirty = true;
            }
            let slot = ((body_h - 32.0) / 2.0).clamp(36.0, 88.0);
            body.add_space(((body_h - (2.0 * slot + 32.0)) * 0.5).max(0.0));
            let mut pct = self.config.radio_drive * 100.0;
            if neon_slider(&mut body, "radio_drive", &mut pct, 0.0..=100.0, 60.0, "Drive", "%", bw, slot, C_RADIO, C_REVERB) {
                self.config.radio_drive = (pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            let mut pct2 = self.config.radio_mix * 100.0;
            if neon_slider(&mut body, "radio_mix", &mut pct2, 0.0..=100.0, 80.0, "Mix", "%", bw, slot, C_RADIO, C_REVERB) {
                self.config.radio_mix = (pct2 / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            let mut noise_on = self.config.radio_noise;
            let mut roger_on = self.config.radio_roger;
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                if glass_btn(ui, "\u{0428}\u{0443}\u{043C}", egui::vec2(82.0, 26.0), if noise_on { 1 } else { 0 }, C_RADIO, true).clicked() {
                    noise_on = !noise_on;
                }
                if glass_btn(ui, "Beep", egui::vec2(82.0, 26.0), if roger_on { 1 } else { 0 }, C_RADIO, true).clicked() {
                    roger_on = !roger_on;
                }
            });
            if noise_on != self.config.radio_noise {
                self.config.radio_noise = noise_on;
                self.dirty = true;
            }
            if roger_on != self.config.radio_roger {
                self.config.radio_roger = roger_on;
                self.dirty = true;
            }
        }
        {
            let on = self.config.reverb_enabled;
            let (mut body, chg) = begin_card(&mut col, rv, "\u{0420}\u{0435}\u{0432}\u{0435}\u{0440}\u{0431}\u{0435}\u{0440}\u{0430}\u{0446}\u{0438}\u{044F}", C_REVERB, (C_REVERB, C_CYAN), on, Some(&mut self.config.reverb_enabled), None);
            if chg {
                self.dirty = true;
            }
            let slot = (body_h / 3.0).clamp(36.0, 88.0);
            body.add_space(((body_h - 3.0 * slot) * 0.5).max(0.0));
            let mut pct = self.config.reverb_room_size * 100.0;
            if neon_slider(&mut body, "reverb_room", &mut pct, 0.0..=100.0, 50.0, "Room Size", "%", bw, slot, C_REVERB, C_CYAN) {
                self.config.reverb_room_size = (pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            let mut pct2 = self.config.reverb_damping * 100.0;
            if neon_slider(&mut body, "reverb_damp", &mut pct2, 0.0..=100.0, 50.0, "Damping", "%", bw, slot, C_REVERB, C_CYAN) {
                self.config.reverb_damping = (pct2 / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            let mut pct3 = self.config.reverb_mix * 100.0;
            if neon_slider(&mut body, "reverb_mix", &mut pct3, 0.0..=100.0, 25.0, "Mix", "%", bw, slot, C_REVERB, C_CYAN) {
                self.config.reverb_mix = (pct3 / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
        }
    }
}
impl VoiceApp {
    fn select_sp_pad(&mut self, index: usize) {
        self.sp_selected = index;
        let snap = self.soundpad.pad_snapshot(index);
        self.sp_name = snap.name;
        self.sp_icon = snap.icon;
    }

    fn soundpad_page(&mut self, ui: &mut egui::Ui) {
        let control = self.soundpad.clone();
        let selected = self.sp_selected;
        let mut name_buf = self.sp_name.clone();
        let mut icon_buf = self.sp_icon.clone();
        let capturing = self.sp_capture;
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
        let area = ui.available_rect_before_wrap();
        let strip_w = area.width();
        let (strip, _sr) = ui.allocate_exact_size(egui::vec2(strip_w, 40.0), egui::Sense::hover());
        {
            let painter = ui.painter();
            painter.rect_filled(strip, 12.0, rgba(15, 18, 28, 175));
            let glare = egui::Rect::from_min_size(egui::pos2(strip.left() + 14.0, strip.top() + 1.0), egui::vec2((strip.width() - 28.0).max(0.0), 1.0));
            painter.rect_filled(glare, 0.5, rgba(255, 255, 255, 30));
            painter.rect_stroke(strip, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 20)), egui::StrokeKind::Inside);
        }
        let msg_text = if !self.sp_message.is_empty() {
            self.sp_message.clone()
        } else if !control.last_error().is_empty() {
            control.last_error()
        } else {
            control.load_error()
        };
        let msg_color = if !self.sp_message.is_empty() || !control.load_error().is_empty() { C_RED } else { C_AMBER };
        let stop_hk = control.config_snapshot().stop_hotkey.unwrap_or_else(|| String::from("нет"));
        let pad_mon_now = control.pad_monitor();
        let any_active = !control.active_pads().is_empty();
        let active_count = control.active_pads().len();
        let total_voices = control.total_active_voices();
        {
            let inner = egui::Rect::from_min_max(egui::pos2(strip.left() + 10.0, strip.top() + 4.0), egui::pos2(strip.right() - 10.0, strip.bottom() - 4.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing = egui::vec2(10.0, 0.0);
            let mut master = control.master_gain_db();
            if neon_slider(&mut child, "sp_master", &mut master, -30.0..=18.0, 0.0, "Master", "dB", 280.0, 32.0, C_CYAN, C_PINK) {
                set_master = Some(master);
            }
            let mut pad_mon = pad_mon_now;
            child.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                module_switch(ui, &mut pad_mon, C_CYAN, C_INDIGO);
                let (lrect, lr) = ui.allocate_exact_size(egui::vec2(150.0, 19.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Пэды в наушниках", egui::FontId::proportional(12.0), C_SOFT);
                lr.on_hover_text("Пэды также звучат в прослушке, независимо от голосового выхода");
            });
            if pad_mon != pad_mon_now {
                set_pad_monitor = Some(pad_mon);
            }
            let (hrect, hr) = child.allocate_exact_size(egui::vec2(196.0, 19.0), egui::Sense::hover());
            child.painter().with_clip_rect(hrect).text(hrect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&format!("Стоп всё: {stop_hk}"), 30), egui::FontId::proportional(11.5), C_SOFT);
            hr.on_hover_text(format!("Стоп всё — хоткей: {stop_hk}"));
            if glass_btn(&mut child, "Захват", egui::vec2(66.0, 24.0), 0, C_INDIGO, true).on_hover_text("Назначить глобальный хоткей для остановки всех пэдов").clicked() {
                capture_target = Some(HotkeyTarget::StopAll);
            }
            if glass_btn(&mut child, "Сброс", egui::vec2(58.0, 24.0), 0, C_INDIGO, true).on_hover_text("Снять хоткей стоп всё").clicked() {
                clear_hotkey = Some(HotkeyTarget::StopAll);
            }
            let right_w = 102.0 + if capturing == Some(HotkeyTarget::StopAll) { 220.0 } else if !msg_text.is_empty() { 232.0 } else { 190.0 };
            let spacer = (child.available_width() - right_w).max(0.0);
            child.add_space(spacer);
            if capturing == Some(HotkeyTarget::StopAll) {
                let (crect, cr2) = child.allocate_exact_size(egui::vec2(210.0, 19.0), egui::Sense::hover());
                child.painter().with_clip_rect(crect).text(crect.left_center(), egui::Align2::LEFT_CENTER, "Нажмите комбинацию (Esc — отмена)…", egui::FontId::proportional(11.5), C_AMBER);
                cr2.clone().on_hover_text("Нажмите комбинацию клавиш для «Стоп всё» (Esc — отмена)");
            } else if !msg_text.is_empty() {
                let (mrect, mr) = child.allocate_exact_size(egui::vec2(196.0, 19.0), egui::Sense::hover());
                child.painter().with_clip_rect(mrect).text(mrect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&msg_text, 36), egui::FontId::proportional(11.5), msg_color);
                mr.on_hover_text(msg_text.clone());
                if glass_btn(&mut child, "×", egui::vec2(26.0, 24.0), 0, C_RED, true).on_hover_text("Сбросить сообщение об ошибке").clicked() {
                    clear_error = true;
                }
            } else {
                let (trect, tr2) = child.allocate_exact_size(egui::vec2(180.0, 19.0), egui::Sense::hover());
                child.painter().with_clip_rect(trect).text(trect.left_center(), egui::Align2::LEFT_CENTER, format!("Активно: {active_count} · голосов: {total_voices}"), egui::FontId::proportional(11.5), C_MUTED);
                tr2.on_hover_text("Активные пэды и суммарное число голосов");
            }
            let stop_resp = glass_btn(&mut child, "Стоп всё", egui::vec2(92.0, 28.0), 2, C_RED, any_active);
            if stop_resp.clicked() {
                stop_all_action = true;
            }
            stop_resp.clone().on_hover_text(if any_active { "Остановить все активные пэды" } else { "Нет активных пэдов" });
        }
        ui.add_space(8.0);
        let avail = ui.available_rect_before_wrap();
        let editor_w = if avail.width() > 950.0 { 380.0 } else { 320.0 };
        let grid_rect = egui::Rect::from_min_size(avail.min, egui::vec2((avail.width() - editor_w - 10.0).max(200.0), avail.height()));
        let editor_rect = egui::Rect::from_min_size(egui::pos2(grid_rect.right() + 10.0, avail.top()), egui::vec2(editor_w, avail.height()));
        {
            let grid_ui = ui.new_child(egui::UiBuilder::new().max_rect(grid_rect).layout(egui::Layout::top_down(egui::Align::Min)));
            let (files_hovered, pointer_inside) = ui.ctx().input(|i| (!i.raw.hovered_files.is_empty(), i.pointer.latest_pos().map(|p| grid_rect.contains(p)).unwrap_or(false)));
            let drop_active = files_hovered && pointer_inside;
            if drop_active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
            }
            let gp = grid_ui.painter();
            let gfill = if drop_active { rgba(129, 140, 248, 42) } else { rgba(255, 255, 255, 8) };
            gp.rect_filled(grid_rect, 12.0, gfill);
            gp.rect_stroke(grid_rect, 12.0, egui::Stroke::new(1.0, if drop_active { C_INDIGO_L } else { rgba(255, 255, 255, 18) }), egui::StrokeKind::Inside);
            let gap = 8.0f32;
            let tile_w = ((grid_rect.width() - 24.0 - 3.0 * gap) / 4.0).max(90.0);
            let tile_h = ((grid_rect.height() - 24.0 - 3.0 * gap) / 4.0).max(90.0);
            for idx in 0..PAD_COUNT {
                let row = idx / 4;
                let col = idx % 4;
                let rect = egui::Rect::from_min_size(
                    egui::pos2(grid_rect.left() + 12.0 + (col as f32) * (tile_w + gap), grid_rect.top() + 12.0 + (row as f32) * (tile_h + gap)),
                    egui::vec2(tile_w, tile_h),
                );
                let snap = control.pad_snapshot(idx);
                let is_selected = idx == selected;
                let tile_resp = grid_ui.interact(rect, grid_ui.scope_id().with(("sp_tile", idx)), egui::Sense::click());
                if tile_resp.clicked() {
                    select_action = Some(idx);
                }
                if tile_resp.double_clicked() && matches!(snap.status, PadStatus::Ready) {
                    play_action = Some(idx);
                }
                let accent = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
                let painter = grid_ui.painter();
                let fill = if is_selected {
                    mixa(rgba(18, 22, 34, 215), with_alpha(accent, 110), 0.38)
                } else {
                    rgba(18, 22, 34, 205)
                };
                painter.rect_filled(rect, 12.0, fill);
                painter.rect_stroke(rect, 12.0, egui::Stroke::new(if is_selected { 1.6 } else { 1.0 }, if is_selected { with_alpha(accent, 210) } else { rgba(255, 255, 255, 20) }), egui::StrokeKind::Inside);
                painter.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 9.0), egui::vec2(42.0, 5.0)), 2.5, accent);
                if snap.playing {
                    painter.circle_filled(egui::pos2(rect.left() + 64.0, rect.top() + 11.5), 3.5, C_MINT);
                }
                if let Some(hk) = &snap.hotkey {
                    let bw2 = ((hk.chars().count() as f32) * 7.0 + 16.0).clamp(30.0, 118.0);
                    let badge = egui::Rect::from_min_size(egui::pos2(rect.right() - 8.0 - bw2, rect.top() + 6.0), egui::vec2(bw2, 19.0));
                    painter.rect_filled(badge, 9.5, rgba(255, 255, 255, 13));
                    painter.rect_stroke(badge, 9.5, egui::Stroke::new(1.0, rgba(255, 255, 255, 24)), egui::StrokeKind::Inside);
                    painter.with_clip_rect(badge).text(badge.center(), egui::Align2::CENTER_CENTER, truncate_chars(hk, 14), egui::FontId::monospace(10.5), C_SOFT);
                }
                let icon_text = if snap.icon.is_empty() { format!("{}", idx + 1) } else { snap.icon.clone() };
                let icon_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 20.0), egui::vec2(56.0, 28.0));
                painter.with_clip_rect(icon_rect).text(icon_rect.left_center(), egui::Align2::LEFT_CENTER, icon_text, egui::FontId::proportional(22.0), accent);
                let name_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 52.0), egui::vec2(rect.width() - 24.0, 18.0));
                painter.with_clip_rect(name_rect).text(name_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&snap.name, 28), egui::FontId::proportional(13.5), C_TEXT);
                let (status_text, status_color) = match &snap.status {
                    PadStatus::Empty => (String::from("Пустой · перетащите файл"), C_MUTED),
                    PadStatus::Loading => (String::from("Загрузка…"), C_AMBER),
                    PadStatus::Ready => {
                        let secs = snap.clip_seconds.map(|s| format!("Готово · {s:.1} с")).unwrap_or_else(|| String::from("Готово"));
                        (secs, C_MINT)
                    }
                    PadStatus::Failed(msg) => (truncate_chars(msg, 32), C_RED),
                };
                let status_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 72.0), egui::vec2(rect.width() - 24.0, 15.0));
                painter.with_clip_rect(status_rect).text(status_rect.left_center(), egui::Align2::LEFT_CENTER, status_text, egui::FontId::proportional(11.5), status_color);
                let mode_text = if snap.mode == PlayMode::Restart { "Restart" } else { "Overlay" };
                let meta = format!("{} · {:+.0} dB", mode_text, snap.gain_db);
                let meta_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 89.0), egui::vec2(rect.width() - 24.0, 14.0));
                painter.with_clip_rect(meta_rect).text(meta_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&meta, 34), egui::FontId::monospace(10.5), C_MUTED);
                if snap.playing || snap.progress > 0.0 || matches!(snap.status, PadStatus::Loading) {
                    if snap.playing {
                        let pct_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.bottom() - 58.0), egui::vec2(110.0, 13.0));
                        painter.with_clip_rect(pct_rect).text(pct_rect.left_center(), egui::Align2::LEFT_CENTER, format!("Играет · {:.0}%", snap.progress.clamp(0.0, 1.0) * 100.0), egui::FontId::monospace(10.5), C_MINT);
                    }
                    let bar = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.bottom() - 42.0), egui::vec2(rect.width() - 24.0, 5.0));
                    painter.rect_filled(bar, 2.5, rgba(255, 255, 255, 14));
                    let fw = bar.width() * snap.progress.clamp(0.0, 1.0);
                    if fw > 2.0 {
                        grad_h(&painter, egui::Rect::from_min_size(bar.min, egui::vec2(fw, 5.0)), accent, mixc(accent, C_WHITE, 0.45));
                    }
                }
                let ready = matches!(snap.status, PadStatus::Ready);
                let play_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.bottom() - 32.0), egui::vec2(76.0, 24.0));
                let play_sense = if ready || snap.playing { egui::Sense::click() } else { egui::Sense::hover() };
                let play_resp = grid_ui.interact(play_rect, grid_ui.scope_id().with(("sp_play", idx)), play_sense);
                let pp2 = grid_ui.painter();
                if snap.playing {
                    pp2.rect_filled(play_rect, 8.0, rgba(229, 83, 75, 150));
                    pp2.rect_stroke(play_rect, 8.0, egui::Stroke::new(1.0, rgba(248, 113, 113, 160)), egui::StrokeKind::Inside);
                    pp2.text(play_rect.center(), egui::Align2::CENTER_CENTER, "Стоп", egui::FontId::proportional(11.5), C_WHITE);
                } else if ready {
                    grad_h(&pp2, play_rect, mixc(accent, C_WHITE, 0.15), accent);
                    pp2.rect_stroke(play_rect, 8.0, egui::Stroke::new(1.0, with_alpha(accent, 200)), egui::StrokeKind::Inside);
                    pp2.text(play_rect.center(), egui::Align2::CENTER_CENTER, "Играть", egui::FontId::proportional(11.5), rgba(9, 11, 18, 255));
                } else if matches!(snap.status, PadStatus::Loading) {
                    pp2.rect_filled(play_rect, 8.0, rgba(255, 255, 255, 10));
                    pp2.rect_stroke(play_rect, 8.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 18)), egui::StrokeKind::Inside);
                    pp2.text(play_rect.center(), egui::Align2::CENTER_CENTER, "Загрузка…", egui::FontId::proportional(11.5), C_AMBER);
                } else {
                    pp2.rect_filled(play_rect, 8.0, rgba(255, 255, 255, 8));
                    pp2.rect_stroke(play_rect, 8.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 14)), egui::StrokeKind::Inside);
                    pp2.text(play_rect.center(), egui::Align2::CENTER_CENTER, "Играть", egui::FontId::proportional(11.5), C_MUTED);
                }
                if play_resp.clicked() {
                    select_action = Some(idx);
                    if snap.playing {
                        stop_action = Some(idx);
                    } else if ready {
                        play_action = Some(idx);
                    }
                }
                play_resp.on_hover_text(if snap.playing {
                    format!("Остановить пэд «{}»", snap.name)
                } else if ready {
                    format!("Играть пэд «{}»", snap.name)
                } else {
                    String::from("Пэд ещё не загружен: перетащите файл или выберите через «Файл…» в инспекторе")
                });
                let edit_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - 62.0, rect.bottom() - 32.0), egui::vec2(50.0, 24.0));
                let edit_resp = grid_ui.interact(edit_rect, grid_ui.scope_id().with(("sp_edit", idx)), egui::Sense::click());
                let ep = grid_ui.painter();
                ep.rect_filled(edit_rect, 8.0, if edit_resp.hovered() { rgba(255, 255, 255, 28) } else { rgba(255, 255, 255, 12) });
                ep.rect_stroke(edit_rect, 8.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 22)), egui::StrokeKind::Inside);
                ep.text(edit_rect.center(), egui::Align2::CENTER_CENTER, "Ред.", egui::FontId::proportional(11.5), C_SOFT);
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
                    format!("Пэд {} · {}\n{}\nХоткей: {}\n{}", idx + 1, snap.name, status_full, snap.hotkey.clone().unwrap_or_else(|| String::from("нет")), path_text)
                };
                tile_resp.on_hover_text(hover_text);
            }
            if drop_active {
                let chip_w = 360.0f32.min(grid_rect.width() - 24.0);
                let chip = egui::Rect::from_center_size(egui::pos2(grid_rect.center().x, grid_rect.top() + 20.0), egui::vec2(chip_w, 26.0));
                let chip_painter = grid_ui.painter();
                chip_painter.rect_filled(chip, 13.0, rgba(13, 16, 26, 240));
                chip_painter.rect_stroke(chip, 13.0, egui::Stroke::new(1.2, C_INDIGO_L), egui::StrokeKind::Inside);
                chip_painter.text(chip.center(), egui::Align2::CENTER_CENTER, "Отпустите, чтобы загрузить в свободные пэды", egui::FontId::proportional(12.0), C_TEXT);
            }
        }
        {
            let snap = control.pad_snapshot(selected);
            let accent = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
            let mut parent = ui.new_child(egui::UiBuilder::new().max_rect(editor_rect).layout(egui::Layout::top_down(egui::Align::Min)));
            let title = format!("Пэд {} — инспектор", selected + 1);
            let (mut body, _ch) = begin_card(&mut parent, editor_rect, &title, accent, (C_CYAN, C_INDIGO), snap.playing, None, None);
            let bw = (editor_rect.width() - 24.0).max(80.0);
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                let (chip_text, chip_color) = match &snap.status {
                    PadStatus::Empty => ("Пустой", C_MUTED),
                    PadStatus::Loading => ("Загрузка…", C_AMBER),
                    PadStatus::Ready => ("Готово", C_MINT),
                    PadStatus::Failed(_) => ("Ошибка", C_RED),
                };
                let (crect, cresp) = ui.allocate_exact_size(egui::vec2(86.0, 20.0), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(crect, 10.0, with_alpha(chip_color, 36));
                p.rect_stroke(crect, 10.0, egui::Stroke::new(1.0, with_alpha(chip_color, 170)), egui::StrokeKind::Inside);
                p.text(crect.center(), egui::Align2::CENTER_CENTER, chip_text, egui::FontId::proportional(11.5), chip_color);
                cresp.on_hover_text(match &snap.status {
                    PadStatus::Failed(msg) => msg.clone(),
                    _ => chip_text.to_owned(),
                });
                let (irec, _ir) = ui.allocate_exact_size(egui::vec2(150.0, 20.0), egui::Sense::hover());
                let mut info = match &snap.status {
                    PadStatus::Ready => snap.clip_seconds.map(|s| format!("{s:.2} с")).unwrap_or_else(|| String::from("Клип готов")),
                    _ => String::new(),
                };
                if let Some(rate) = snap.source_rate {
                    info = format!("{info} · {rate} Hz");
                }
                if let Some(chn) = snap.source_channels {
                    info = format!("{info} · {chn} ch");
                }
                ui.painter().with_clip_rect(irec).text(irec.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&info, 26), egui::FontId::proportional(11.5), C_MUTED);
            });
            body.add_space(2.0);
            if let Some(path) = &snap.path {
                let (prect, presp) = body.allocate_exact_size(egui::vec2(bw, 16.0), egui::Sense::hover());
                body.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&path.display().to_string(), 52), egui::FontId::proportional(11.5), C_MUTED);
                presp.on_hover_text(path.display().to_string());
            } else {
                let (prect, _pr) = body.allocate_exact_size(egui::vec2(bw, 16.0), egui::Sense::hover());
                body.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, "Файл не назначен", egui::FontId::proportional(11.5), C_MUTED);
            }
            if snap.active_voices > 0 {
                let (vrect, _vr) = body.allocate_exact_size(egui::vec2(bw, 16.0), egui::Sense::hover());
                body.painter().with_clip_rect(vrect).text(vrect.left_center(), egui::Align2::LEFT_CENTER, format!("Активных голосов: {}", snap.active_voices), egui::FontId::proportional(11.5), C_MUTED);
            }
            if snap.playing {
                let (bar_rect, _br) = body.allocate_exact_size(egui::vec2(bw, 18.0), egui::Sense::hover());
                let p = body.painter();
                let track = egui::Rect::from_min_size(egui::pos2(bar_rect.left(), bar_rect.center().y - 3.0), egui::vec2(bw, 6.0));
                p.rect_filled(track, 3.0, rgba(255, 255, 255, 14));
                let fw = track.width() * snap.progress.clamp(0.0, 1.0);
                if fw > 2.0 {
                    grad_h(&p, egui::Rect::from_min_size(track.min, egui::vec2(fw, 6.0)), accent, mixc(accent, C_WHITE, 0.4));
                }
            }
            body.add_space(8.0);
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(76.0, 26.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Название", egui::FontId::proportional(12.0), C_SOFT);
                if ui.add(egui::TextEdit::singleline(&mut name_buf).desired_width((bw - 84.0).max(80.0))).lost_focus() {
                    set_name = Some(name_buf.clone());
                }
            });
            body.add_space(6.0);
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(76.0, 26.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Иконка", egui::FontId::proportional(12.0), C_SOFT);
                if ui.add(egui::TextEdit::singleline(&mut icon_buf).desired_width(90.0)).lost_focus() {
                    set_icon = Some(icon_buf.clone());
                }
            });
            body.add_space(6.0);
            body.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(76.0, 26.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Цвет", egui::FontId::proportional(12.0), C_SOFT);
                let palette: [[u8; 3]; 8] = [[56, 189, 248], [167, 139, 250], [82, 217, 168], [251, 191, 36], [248, 113, 113], [244, 114, 182], [45, 212, 191], [148, 163, 184]];
                for (i, c) in palette.iter().enumerate() {
                    let (srect, sresp) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                    let col = egui::Color32::from_rgb(c[0], c[1], c[2]);
                    let p = ui.painter();
                    p.circle_filled(srect.center(), 9.0, col);
                    if snap.color == *c {
                        p.circle_stroke(srect.center(), 11.5, egui::Stroke::new(1.6, C_WHITE));
                    }
                    sresp.clone().on_hover_text("Выбрать этот цвет пэда");
                    if sresp.clicked() {
                        set_color = Some(*c);
                    }
                    let _ = i;
                }
                let mut col = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
                if ui.color_edit_button_srgba(&mut col).on_hover_text("Свой цвет пэда").changed() {
                    set_color = Some([col.r(), col.g(), col.b()]);
                }
            });
            body.add_space(10.0);
            let mut gain = snap.gain_db;
            if neon_slider(&mut body, "sp_gain", &mut gain, -30.0..=18.0, 0.0, "Громкость пэда", "dB", bw, 52.0, accent, mixc(accent, C_WHITE, 0.35)) {
                set_gain = Some(gain);
            }
            body.add_space(8.0);
            {
                let cur_mode = snap.mode;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(108.0, 26.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Режим запуска", egui::FontId::proportional(12.0), C_SOFT);
                    if glass_btn(ui, "Restart", egui::vec2(92.0, 26.0), if cur_mode == PlayMode::Restart { 1 } else { 0 }, accent, true).on_hover_text("Повторный запуск играет сначала").clicked() {
                        set_mode = Some(PlayMode::Restart);
                    }
                    if glass_btn(ui, "Overlay", egui::vec2(92.0, 26.0), if cur_mode == PlayMode::Overlay { 1 } else { 0 }, accent, true).on_hover_text("Поверх текущего, до 8 голосов суммарно").clicked() {
                        set_mode = Some(PlayMode::Overlay);
                    }
                });
            }
            body.add_space(8.0);
            {
                let hk = control.pad_hotkey(HotkeyTarget::Pad(selected)).unwrap_or_else(|| String::from("нет"));
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    let lw2 = (bw - 140.0).max(80.0);
                    let (lrect, lr) = ui.allocate_exact_size(egui::vec2(lw2, 24.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&format!("Хоткей: {hk}"), 30), egui::FontId::proportional(12.0), C_SOFT);
                    lr.on_hover_text(format!("Хоткей пэда {}: {hk}", selected + 1));
                    if glass_btn(ui, "Захват", egui::vec2(66.0, 24.0), 0, accent, true).on_hover_text("Назначить глобальный хоткей этому пэду").clicked() {
                        capture_target = Some(HotkeyTarget::Pad(selected));
                    }
                    if glass_btn(ui, "Сброс", egui::vec2(58.0, 24.0), 0, accent, true).on_hover_text("Снять хоткей пэда").clicked() {
                        clear_hotkey = Some(HotkeyTarget::Pad(selected));
                    }
                });
            }
            if capturing == Some(HotkeyTarget::Pad(selected)) {
                body.add_space(4.0);
                let (crect, _cr) = body.allocate_exact_size(egui::vec2(bw, 16.0), egui::Sense::hover());
                body.painter().with_clip_rect(crect).text(crect.left_center(), egui::Align2::LEFT_CENTER, "Нажмите комбинацию клавиш (Esc — отмена)…", egui::FontId::proportional(11.5), C_AMBER);
            }
            body.add_space(12.0);
            {
                let ready = matches!(snap.status, PadStatus::Ready);
                let voices = snap.active_voices;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    let pr = glass_btn(ui, "Играть", egui::vec2(84.0, 28.0), 1, accent, ready);
                    if pr.clicked() {
                        play_action = Some(selected);
                    }
                    pr.on_hover_text(if ready { "Играть выбранный пэд" } else { "Пэд не готов к запуску" });
                    let sr = glass_btn(ui, "Стоп", egui::vec2(76.0, 28.0), 2, C_RED, voices > 0);
                    if sr.clicked() {
                        stop_action = Some(selected);
                    }
                    sr.on_hover_text("Остановить только выбранный пэд");
                    if glass_btn(ui, "Файл…", egui::vec2(76.0, 28.0), 0, accent, true).on_hover_text("Импортировать или заменить файл выбранного пэда").clicked() {
                        pick_file = true;
                    }
                    if glass_btn(ui, "Удалить", egui::vec2(84.0, 28.0), 0, accent, true).on_hover_text("Удалить клип выбранного пэда").clicked() {
                        clear_selected = true;
                    }
                });
            }
        }
        if let Some(master) = set_master {
            control.set_master_gain_db(master);
        }
        if clear_error {
            control.clear_last_error();
            self.sp_message.clear();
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
        for step in 1..PAD_COUNT {
            let idx = (selected + step) % PAD_COUNT;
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
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::TRANSPARENT).inner_margin(egui::Margin::same(10)))
            .show(ui, |ui| {
                self.draw_aurora(ui);
                self.header_bar(ui);
                ui.add_space(8.0);
                match self.tab {
                    1 => {
                        self.soundpad_page(ui);
                    }
                    _ => {
                        self.routing_bar(ui);
                        ui.add_space(8.0);
                        self.mic_page(ui);
                    }
                }
                self.shared.apply(&self.config);
                if self.dirty && self.last_save.elapsed() >= Duration::from_millis(500) {
                    let _ = save_config(&self.config);
                    self.dirty = false;
                    self.last_save = Instant::now();
                }
            });
        self.draw_resize_handles(&ctx);
    }
}