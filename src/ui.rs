use crate::audio::{enumerate_devices, is_vbcable_input_device, pick_vbcable_input, AudioEngine};
use crate::soundpad::{HotkeyTarget, PadControl, PadStatus, PlayMode, PAD_COUNT};
use crate::state::{
    config_path, factory_presets, linear_to_db, load_config, load_user_presets, save_config,
    save_user_presets, spawn_config_saver, Config, Meters, SharedParams, UserPreset,
};
use crate::tray::{TrayAction, TrayController};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const C_TEXT: egui::Color32 = egui::Color32::from_rgb(232, 237, 247);
const C_SOFT: egui::Color32 = egui::Color32::from_rgb(199, 208, 224);
const C_MUTED: egui::Color32 = egui::Color32::from_rgb(148, 160, 184);
const C_WHITE: egui::Color32 = egui::Color32::from_rgb(241, 245, 249);
const C_CYAN: egui::Color32 = egui::Color32::from_rgb(56, 189, 248);
const C_INDIGO: egui::Color32 = egui::Color32::from_rgb(99, 102, 241);
const C_INDIGO_L: egui::Color32 = egui::Color32::from_rgb(167, 155, 250);
const C_PINK: egui::Color32 = egui::Color32::from_rgb(236, 72, 153);
const C_MINT: egui::Color32 = egui::Color32::from_rgb(16, 185, 129);
const C_AMBER: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
const C_RED: egui::Color32 = egui::Color32::from_rgb(248, 113, 113);
const C_TRACK: egui::Color32 = egui::Color32::from_rgb(30, 35, 48);
const C_ACCENT: egui::Color32 = egui::Color32::from_rgb(56, 189, 248);
const C_CARD: egui::Color32 = egui::Color32::from_rgb(17, 19, 25);
const C_BORDER: egui::Color32 = egui::Color32::from_rgb(30, 34, 45);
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

fn grad3(t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        mixc(C_CYAN, C_INDIGO, t * 2.0)
    } else {
        mixc(C_INDIGO, C_PINK, (t - 0.5) * 2.0)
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
    bg_texture: Option<egui::TextureHandle>,
    saved_config: Config,
    prev_config: Config,
    last_change: Instant,
    last_send: Instant,
    save_tx: std::sync::mpsc::Sender<Config>,
    instant_save: bool,
    fft_accum: f32,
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
const SPECTRUM_BARS: usize = 56;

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
fn make_bg_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let w = 256usize;
    let h = 160usize;
    let mut pixels: Vec<egui::Color32> = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let u = x as f32 / (w - 1) as f32;
            let v = y as f32 / (h - 1) as f32;
            let a = (0.5 + 0.5 * (u * 2.4 + v * 1.3).sin()).powf(1.5) * 0.55;
            let b = (0.5 + 0.5 * (u * 1.2 - v * 2.1 + 1.7).sin()).powf(1.5) * 0.5;
            let mut r = 9.0f32;
            let mut g = 10.0f32;
            let mut bl = 15.0f32;
            r += (19.0 - r) * a;
            g += (23.0 - g) * a;
            bl += (38.0 - bl) * a;
            r += (13.0 - r) * b;
            g += (16.0 - g) * b;
            bl += (23.0 - bl) * b;
            pixels.push(egui::Color32::from_rgb(r as u8, g as u8, bl as u8));
        }
    }
    let image = egui::ColorImage::new([w, h], pixels);
    ctx.load_texture("bg_gradient", image, egui::TextureOptions::LINEAR)
}

fn neon_slider(ui: &mut egui::Ui, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32, c1: egui::Color32, c2: egui::Color32) -> bool {
    let mut changed = false;
    let w = width.max(60.0);
    let slot = slot_h.max(30.0);
    ui.push_id(id, |ui| {
        let (region, _resp) = ui.allocate_exact_size(egui::vec2(w, slot), egui::Sense::hover());
        let painter = ui.painter();
        let clip = painter.with_clip_rect(region);
        clip.text(egui::pos2(region.left(), region.top() + 8.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_MUTED);
        let min = *range.start();
        let max = *range.end();
        let span = (max - min).max(0.001);
        let text = slider_value_text(*value, span, suffix);
        clip.text(egui::pos2(region.right(), region.top() + 8.0), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
        let cy = region.top() + 21.0;
        let track = egui::Rect::from_min_size(egui::pos2(region.left(), cy - 2.0), egui::vec2(w, 4.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left(), region.top() + 13.0), egui::pos2(region.right(), region.top() + slot.min(36.0)));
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
        painter.rect_filled(track, 2.0, C_TRACK);
        let filled_w = track.width() * frac;
        if filled_w > 2.0 {
            let filled = egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 4.0));
            painter.rect_filled(filled, 2.0, C_ACCENT);
        }
        let hx = (track.left() + filled_w).clamp(track.left() + 5.0, track.right() - 5.0);
        let center = egui::pos2(hx, cy);
        painter.circle_filled(egui::pos2(center.x, center.y + 1.0), 5.0, rgba(0, 0, 0, 110));
        painter.circle_filled(center, 5.0, egui::Color32::from_rgb(248, 250, 252));
        painter.circle_stroke(center, 5.0, egui::Stroke::new(1.0, rgba(15, 18, 25, 70)));
        if resp.hovered() {
            painter.rect_stroke(track, 2.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 28)), egui::StrokeKind::Inside);
        }
        if resp.has_focus() {
            painter.rect_stroke(egui::Rect::from_min_size(egui::pos2(region.left() - 2.0, region.top() + 13.0), egui::vec2(w + 4.0, 16.0)), 4.0, egui::Stroke::new(1.0, rgba(56, 189, 248, 110)), egui::StrokeKind::Inside);
        }
        let _ = (c1, c2);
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
    painter.rect_filled(rect, 9.5, rgba(30, 35, 48, 255));
    if anim > 0.02 {
        painter.rect_filled(rect.shrink(1.0), 8.5, with_alpha(C_ACCENT, (anim * 255.0) as u8));
    }
    let stroke_col = if resp.hovered() { rgba(255, 255, 255, 40) } else { rgba(255, 255, 255, 18) };
    painter.rect_stroke(rect, 9.5, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    let kx = rect.left() + 9.0 + anim * (rect.width() - 18.0);
    let kc = egui::pos2(kx, rect.center().y);
    painter.circle_filled(kc, 6.0, egui::Color32::from_rgb(248, 250, 252));
    let _ = (c1, c2);
    changed
}

fn glass_btn(ui: &mut egui::Ui, text: &str, size: egui::Vec2, mode: u8, _accent: egui::Color32, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    let hovered = enabled && resp.hovered();
    let (fill, stroke_col, text_col) = if !enabled {
        (rgba(255, 255, 255, 8), rgba(255, 255, 255, 14), rgba(148, 160, 184, 160))
    } else if mode == 1 {
        (C_ACCENT, with_alpha(C_ACCENT, 220), rgba(9, 11, 18, 255))
    } else if mode == 2 {
        (if hovered { rgba(229, 83, 75, 170) } else { rgba(229, 83, 75, 110) }, rgba(248, 113, 113, 170), C_WHITE)
    } else if hovered {
        (rgba(255, 255, 255, 30), rgba(255, 255, 255, 64), C_WHITE)
    } else {
        (rgba(255, 255, 255, 13), rgba(255, 255, 255, 24), C_SOFT)
    };
    if mode == 1 && enabled {
        painter.rect_filled(rect, 8.0, C_ACCENT);
    } else {
        painter.rect_filled(rect, 8.0, fill);
    }
    painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(12.0), text_col);
    resp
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
            let col = if i < lit { mixc(C_CYAN, C_INDIGO, t) } else { rgba(255, 255, 255, 13) };
            painter.rect_filled(seg, 2.0, col);
        }
        let (vrect, _vr) = ui.allocate_exact_size(egui::vec2(vw, 20.0), egui::Sense::hover());
        ui.painter().with_clip_rect(vrect).text(vrect.right_center(), egui::Align2::RIGHT_CENTER, format!("{gr_db:.1}"), egui::FontId::monospace(11.0), C_WHITE);
    });
}

fn begin_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, _accent: egui::Color32, grad: (egui::Color32, egui::Color32), enabled: bool, switch: Option<&mut bool>, viz: Option<&mut u32>) -> (egui::Ui, bool) {
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, C_CARD);
    painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, C_BORDER), egui::StrokeKind::Inside);
    let inner = rect.shrink(12.0);
    let head_band = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), 26.0));
    painter.with_clip_rect(head_band).rect_filled(head_band, 6.0, egui::Color32::from_rgb(22, 26, 36));
    painter.line_segment([egui::pos2(inner.left(), inner.top() + 26.0), egui::pos2(inner.right(), inner.top() + 26.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 14)));
    let head_rect = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), 26.0));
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
    let led_col = if enabled { _accent } else { egui::Color32::from_rgb(88, 98, 118) };
    if enabled {
        hp.circle_filled(egui::pos2(trect.left() + 6.0, trect.center().y), 6.0, with_alpha(led_col, 70));
    }
    hp.circle_filled(egui::pos2(trect.left() + 6.0, trect.center().y), 3.0, led_col);
    hp.with_clip_rect(trect).text(egui::pos2(trect.left() + 16.0, trect.center().y), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(11.0), C_TEXT);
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
                sp.rect_filled(seg_rect, 6.0, rgba(28, 32, 46, 255));
                sp.rect_stroke(seg_rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
            } else {
                sp.rect_filled(seg_rect, 6.0, rgba(255, 255, 255, if seg_resp.hovered() { 24 } else { 12 }));
                sp.rect_stroke(seg_rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 20)), egui::StrokeKind::Inside);
            }
            sp.text(seg_rect.center(), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(10.5), if active { C_WHITE } else { C_MUTED });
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
    let div_y = inner.top() + 24.0;
    ui.painter().line_segment([egui::pos2(inner.left(), div_y), egui::pos2(inner.right(), div_y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 16)));
    let body_rect = egui::Rect::from_min_max(egui::pos2(inner.left(), inner.top() + 34.0), inner.max);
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
        painter.line_segment([pts[w], pts[w + 1]], egui::Stroke::new(2.0, mixc(C_CYAN, C_INDIGO, t)));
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

fn smooth_bars(src: &[f32]) -> [f32; 56] {
    let mut a = [0.0f32; 56];
    for i in 0..56.min(src.len()) {
        a[i] = src[i].clamp(0.0, 1.0);
    }
    for _ in 0..2 {
        let mut b = a;
        for i in 0usize..56 {
            let p = a[i.saturating_sub(1)];
            let nx = a[(i + 1).min(55)];
            b[i] = 0.25 * p + 0.5 * a[i] + 0.25 * nx;
        }
        a = b;
    }
    a
}

fn draw_spectrum(painter: &egui::Painter, rect: egui::Rect, levels: &[f32], _peaks: &[f32], in_levels: &[f32]) {
    painter.rect_filled(rect, 10.0, rgba(8, 10, 16, 190));
    painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 16)), egui::StrokeKind::Inside);
    if rect.height() < 12.0 {
        return;
    }
    let grid_top = rect.top() + 6.0;
    let grid_bottom = rect.bottom() - 16.0;
    let usable_h = (grid_bottom - grid_top).max(8.0);
    let x0 = rect.left() + 26.0;
    let plot_w = (rect.width() - 34.0).max(20.0);
    for db in [-60.0f32, -40.0, -20.0, 0.0] {
        let frac = ((db + 75.0) / 75.0).clamp(0.0, 1.0);
        let y = grid_bottom - frac * usable_h;
        let alpha = if db == 0.0 { 34 } else { 18 };
        painter.line_segment([egui::pos2(x0, y), egui::pos2(rect.right() - 8.0, y)], egui::Stroke::new(1.0, rgba(255, 255, 255, alpha)));
        painter.text(egui::pos2(rect.left() + 3.0, y), egui::Align2::LEFT_CENTER, format!("{db:.0}"), egui::FontId::proportional(9.0), C_MUTED);
    }
    for (freq, label) in [(100.0f32, "100"), (500.0, "500"), (1000.0, "1k"), (4000.0, "4k"), (12000.0, "12k")] {
        let t = ((freq.ln() - 40.0f32.ln()) / (16000.0f32.ln() - 40.0f32.ln())).clamp(0.0, 1.0);
        let x = x0 + t * plot_w;
        painter.line_segment([egui::pos2(x, grid_top), egui::pos2(x, grid_bottom)], egui::Stroke::new(1.0, rgba(255, 255, 255, 16)));
        painter.text(egui::pos2(x, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(9.0), C_MUTED);
    }
    let sm = smooth_bars(levels);
    let sm_in = smooth_bars(in_levels);
    let gap = 1.5f32;
    let bw = ((plot_w - gap * 55.0) / 56.0).max(1.0);
    let point_at = |idx: usize, arr: &[f32; 56]| -> egui::Pos2 {
        let ci = idx.min(55);
        egui::pos2(x0 + (ci as f32 + 0.5) * (bw + gap), grid_bottom - arr[ci] * usable_h)
    };
    for i in 0..55 {
        painter.line_segment([point_at(i, &sm_in), point_at(i + 1, &sm_in)], egui::Stroke::new(1.5, rgba(167, 139, 250, 100)));
    }
    let c_top = egui::Color32::from_rgb(56, 189, 248);
    let c_bot = egui::Color32::from_rgb(49, 46, 129);
    let slices = 10usize;
    for i in 0..56 {
        let h = sm[i] * usable_h;
        if h < 1.5 {
            continue;
        }
        let x = x0 + (i as f32) * (bw + gap);
        let seg_h = h / slices as f32;
        for s in 0..slices {
            let frac = (s as f32 + 0.5) / slices as f32;
            let col = mixc(c_bot, c_top, frac.powf(1.15));
            let y_top = grid_bottom - (s as f32 + 1.0) * seg_h;
            let seg = egui::Rect::from_min_size(egui::pos2(x, y_top), egui::vec2(bw, seg_h + 0.6));
            if s + 1 == slices {
                painter.rect_filled(seg, egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, with_alpha(col, 240));
            } else {
                painter.rect_filled(seg, 0.0, with_alpha(col, 240));
            }
        }
    }
    for i in 0usize..55 {
        let p0 = point_at(i.saturating_sub(1), &sm);
        let p1 = point_at(i, &sm);
        let p2 = point_at(i + 1, &sm);
        let p3 = point_at((i + 2).min(55), &sm);
        let steps = 4;
        let mut prev_pt = p1;
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5 * ((2.0 * p1.x) + (-p0.x + p2.x) * t + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2 + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5 * ((2.0 * p1.y) + (-p0.y + p2.y) * t + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2 + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            let cur = egui::pos2(x, y);
            painter.line_segment([prev_pt, cur], egui::Stroke::new(1.5, rgba(125, 211, 252, 110)));
            prev_pt = cur;
        }
    }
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


fn vu_y(db: f32, rect: egui::Rect) -> f32 {
    rect.top() + (((3.0 - db) / 63.0).clamp(0.0, 1.0)) * rect.height()
}

fn draw_vu_bridge(painter: &egui::Painter, rect: egui::Rect, in_db: f32, in_peak: f32, out_db: f32, out_peak: f32) {
    let tracks_h = (rect.height() - 16.0).max(40.0);
    let top = rect.top() + 2.0;
    let track_area = egui::Rect::from_min_size(egui::pos2(rect.left(), top), egui::vec2(rect.width(), tracks_h));
    for db in [0.0f32, -6.0, -12.0, -24.0, -48.0, -60.0] {
        let y = vu_y(db, track_area);
        painter.line_segment([egui::pos2(rect.left() + 28.0, y), egui::pos2(rect.left() + 32.0, y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 40)));
        painter.text(egui::pos2(rect.left() + 26.0, y), egui::Align2::RIGHT_CENTER, format!("{db:.0}"), egui::FontId::monospace(9.5), C_MUTED);
    }
    let track_w = 15.0f32;
    let in_x = rect.left() + 38.0;
    let out_x = in_x + 26.0;
    for (x, db, peak) in [(in_x, in_db, in_peak), (out_x, out_db, out_peak)] {
        let track = egui::Rect::from_min_size(egui::pos2(x, top), egui::vec2(track_w, tracks_h));
        painter.rect_filled(track, 3.0, egui::Color32::from_rgb(10, 12, 18));
        painter.rect_stroke(track, 3.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(35, 40, 56)), egui::StrokeKind::Inside);
        let segments = 36usize;
        let seg_h = tracks_h / (segments as f32);
        for i in 0..segments {
            let seg_top = track.bottom() - ((i + 1) as f32) * seg_h;
            let seg = egui::Rect::from_min_size(egui::pos2(x + 1.5, seg_top + 0.75), egui::vec2(track_w - 3.0, (seg_h - 1.5).max(1.0)));
            let center_y = seg_top + seg_h * 0.5;
            let seg_db = 3.0 - ((track_area.bottom() - center_y) / track_area.height()).clamp(0.0, 1.0) * 63.0;
            let lit = seg_db <= db;
            let col = if !lit {
                rgba(255, 255, 255, 10)
            } else if seg_db <= -9.0 {
                egui::Color32::from_rgb(52, 211, 153)
            } else if seg_db <= -3.0 {
                egui::Color32::from_rgb(251, 191, 36)
            } else {
                egui::Color32::from_rgb(248, 113, 113)
            };
            painter.rect_filled(seg, 1.0, col);
        }
        let py = vu_y(peak, track);
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, py - 1.0), egui::vec2(track_w, 2.0)), 1.0, C_WHITE);
    }
    painter.text(egui::pos2(in_x + track_w * 0.5, rect.bottom() - 6.0), egui::Align2::CENTER_CENTER, "IN", egui::FontId::proportional(10.0), C_MUTED);
    painter.text(egui::pos2(out_x + track_w * 0.5, rect.bottom() - 6.0), egui::Align2::CENTER_CENTER, "OUT", egui::FontId::proportional(10.0), C_MUTED);
    painter.text(egui::pos2(rect.right() - 6.0, top + 7.0), egui::Align2::RIGHT_CENTER, format!("{in_db:.1}"), egui::FontId::monospace(10.0), C_WHITE);
    painter.text(egui::pos2(rect.right() - 6.0, top + 20.0), egui::Align2::RIGHT_CENTER, format!("{out_db:.1}"), egui::FontId::monospace(10.0), C_WHITE);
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
        let saved_config = config.clone();
        let prev_config = config.clone();
        let bg_texture = make_bg_texture(&cc.egui_ctx);
        let save_tx = spawn_config_saver();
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
            bg_texture: Some(bg_texture),
            saved_config,
            prev_config,
            last_change: Instant::now(),
            last_send: Instant::now(),
            save_tx,
            instant_save: false,
            fft_accum: 0.0,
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
        self.instant_save = true;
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
        self.engine.drain_sink();
        self.fft_accum += dt;
        if self.fft_accum >= 0.025 {
            let fft_dt = self.fft_accum;
            self.fft_accum = 0.0;
            self.fft.process_with_scratch(&self.wave_out, 48000, fft_dt);
            let in_rate = self.engine.ui_input_rate;
            self.fft_in.process_with_scratch(&self.wave_in, in_rate, fft_dt);
        }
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
                    let _ = self.save_tx.send(self.config.clone());
                    self.saved_config = self.config.clone();
                    self.prev_config = self.config.clone();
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
                    let _ = self.save_tx.send(self.config.clone());
                    self.saved_config = self.config.clone();
                    self.prev_config = self.config.clone();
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

    fn draw_bg(&self, ui: &mut egui::Ui) {
        let rect = ui.ctx().content_rect();
        if let Some(tex) = &self.bg_texture {
            let uv = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1.0, 1.0));
            ui.painter().with_clip_rect(rect).image(tex.id(), rect, uv, egui::Color32::WHITE);
        } else {
            ui.painter().rect_filled(rect, 0.0, egui::Color32::from_rgb(9, 10, 15));
        }
    }
}
impl VoiceApp {
    fn header_bar(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let (rect, _resp) = ui.allocate_exact_size(egui::vec2(w, 44.0), egui::Sense::hover());
        let ctx = ui.ctx().clone();
        let cy = rect.center().y;
        let in_err = self.engine.in_error.load(Ordering::Relaxed);
        let out_err = self.engine.out_error.load(Ordering::Relaxed);
        let is_vb = self.config.output_device.as_deref().map(is_vbcable_input_device).unwrap_or(false);
        let (route_text, route_col) = if self.engine.main_ok {
            ("ROUTE OK", egui::Color32::from_rgb(74, 222, 128))
        } else if in_err || out_err {
            ("ROUTE ERR", C_RED)
        } else if !is_vb {
            ("NO VB-CABLE", C_AMBER)
        } else {
            ("STOPPED", C_MUTED)
        };
        let mut tip_lines: Vec<String> = vec![self.status_message.clone()];
        if !self.engine.last_error.is_empty() {
            tip_lines.push(format!("Ошибка: {}", self.engine.last_error));
        }
        if self.needs_restart {
            tip_lines.push(String::from("Изменения устройств вступят в силу после перезапуска ядра — кнопка в канальной линейке слева."));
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
        let tip_text = tip_lines.join("\n");
        let lcd_col = egui::Color32::from_rgb(30, 36, 51);
        let logo = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, cy - 13.0), egui::vec2(26.0, 26.0));
        let title_x = logo.right() + 9.0;
        let tabs_y = cy - 14.0;
        let tab0 = egui::Rect::from_min_size(egui::pos2(title_x + 134.0, tabs_y), egui::vec2(140.0, 28.0));
        let tab1 = egui::Rect::from_min_size(egui::pos2(tab0.right() + 6.0, tabs_y), egui::vec2(140.0, 28.0));
        let left_end = tab1.right();
        let wins_x = rect.right() - 10.0 - 110.0;
        let bypass_rect = egui::Rect::from_min_size(egui::pos2(wins_x - 8.0 - 96.0, cy - 14.0), egui::vec2(96.0, 28.0));
        let mon_rect = egui::Rect::from_min_size(egui::pos2(bypass_rect.left() - 8.0 - 134.0, cy - 14.0), egui::vec2(134.0, 28.0));
        let right_start = mon_rect.left();
        let avail_cap = (right_start - left_end - 16.0).max(180.0);
        let cap_w = avail_cap.clamp(180.0, 420.0);
        let mut cap_x = rect.center().x - cap_w * 0.5;
        if cap_x < left_end + 8.0 {
            cap_x = left_end + 8.0;
        }
        if cap_x + cap_w > right_start - 8.0 {
            cap_x = (right_start - 8.0 - cap_w).max(left_end + 8.0);
        }
        let cap_rect = egui::Rect::from_min_size(egui::pos2(cap_x, cy - 14.0), egui::vec2(cap_w, 28.0));
        let drag_resp = ui.interact(rect, ui.scope_id().with("win_drag"), egui::Sense::click_and_drag());
        let painter = ui.painter();
        painter.rect_filled(rect, 10.0, egui::Color32::from_rgb(12, 15, 22));
        painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, lcd_col), egui::StrokeKind::Inside);
        painter.line_segment([egui::pos2(rect.left() + 10.0, rect.bottom() - 1.0), egui::pos2(rect.right() - 10.0, rect.bottom() - 1.0)], egui::Stroke::new(1.0, rgba(255, 255, 255, 18)));
        painter.rect_filled(logo, 6.0, egui::Color32::from_rgb(22, 26, 36));
        painter.rect_stroke(logo, 6.0, egui::Stroke::new(1.0, lcd_col), egui::StrokeKind::Inside);
        painter.text(logo.center(), egui::Align2::CENTER_CENTER, "M", egui::FontId::monospace(13.0), C_CYAN);
        painter.text(egui::pos2(title_x, cy), egui::Align2::LEFT_CENTER, "MICGOVORIK STUDIO", egui::FontId::proportional(13.0), C_WHITE);
        for (idx, label, trect) in [(0u8, "[ МИКШЕР И РЭК ]", tab0), (1u8, "[ САУНДПАД ]", tab1)] {
            let t_resp = ui.interact(trect, ui.scope_id().with(("tab_btn", idx)), egui::Sense::click());
            let is_active = self.tab == idx;
            let p = ui.painter();
            let fill = if is_active {
                egui::Color32::from_rgb(27, 33, 48)
            } else if t_resp.hovered() {
                rgba(255, 255, 255, 22)
            } else {
                rgba(255, 255, 255, 10)
            };
            p.rect_filled(trect, 6.0, fill);
            p.rect_stroke(trect, 6.0, egui::Stroke::new(1.0, if is_active { with_alpha(C_CYAN, 150) } else { lcd_col }), egui::StrokeKind::Inside);
            if is_active {
                let bar = egui::Rect::from_min_size(egui::pos2(trect.left() + 10.0, trect.bottom() - 3.0), egui::vec2(trect.width() - 20.0, 2.0));
                p.rect_filled(bar, 1.0, C_CYAN);
            }
            p.text(trect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.5), if is_active { C_WHITE } else { C_MUTED });
            t_resp.clone().on_hover_text(if idx == 0 { "Микшер и рэк эффектов" } else { "Саундпад в стиле драм-машины" });
            if t_resp.clicked() {
                self.tab = idx;
            }
        }
        let lcd_hover = ui.interact(cap_rect, ui.scope_id().with("lcd_hover"), egui::Sense::hover());
        let cp = ui.painter();
        cp.rect_filled(cap_rect, 6.0, egui::Color32::from_rgb(8, 10, 15));
        cp.rect_stroke(cap_rect, 6.0, egui::Stroke::new(1.0, lcd_col), egui::StrokeKind::Inside);
        let dsp_pct = self.meters.dsp_load_percent();
        let queue_ms = self.meters.in_fill_samples() as f32 / 48.0;
        let lcd_text = format!("48.0 kHz · 480 smp · 10 ms · DSP {:.0}% · Q {:.0} ms · {}", dsp_pct, queue_ms, route_text);
        cp.with_clip_rect(cap_rect.shrink(6.0)).text(cap_rect.center(), egui::Align2::CENTER_CENTER, lcd_text, egui::FontId::monospace(10.5), route_col);
        lcd_hover.on_hover_text(tip_text);
        let mon_now = self.config.monitor_enabled;
        let mon_resp = ui.interact(mon_rect, ui.scope_id().with("mon_btn"), egui::Sense::click());
        let mp = ui.painter();
        let mon_fill = if mon_now {
            with_alpha(C_MINT, 46)
        } else if mon_resp.hovered() {
            rgba(255, 255, 255, 28)
        } else {
            rgba(255, 255, 255, 12)
        };
        mp.rect_filled(mon_rect, 6.0, mon_fill);
        mp.rect_stroke(mon_rect, 6.0, egui::Stroke::new(1.0, if mon_now { with_alpha(C_MINT, 180) } else { lcd_col }), egui::StrokeKind::Inside);
        let hx = mon_rect.left() + 16.0;
        let hy = mon_rect.center().y;
        let hcol = if mon_now { C_MINT } else { C_MUTED };
        let hstroke = egui::Stroke::new(1.6, hcol);
        let mut prev: Option<egui::Pos2> = None;
        for i in 0..=12 {
            let a = std::f32::consts::PI * (i as f32) / 12.0;
            let p = egui::pos2(hx + a.cos() * 7.0, hy + 1.0 - a.sin() * 7.0);
            if let Some(q) = prev {
                mp.line_segment([q, p], hstroke);
            }
            prev = Some(p);
        }
        mp.rect_filled(egui::Rect::from_min_size(egui::pos2(hx - 10.0, hy - 1.0), egui::vec2(5.0, 9.0)), 2.0, hcol);
        mp.rect_filled(egui::Rect::from_min_size(egui::pos2(hx + 5.0, hy - 1.0), egui::vec2(5.0, 9.0)), 2.0, hcol);
        mp.with_clip_rect(egui::Rect::from_min_size(egui::pos2(mon_rect.left() + 28.0, mon_rect.top()), egui::vec2(mon_rect.width() - 32.0, mon_rect.height()))).text(egui::pos2(mon_rect.left() + 28.0, mon_rect.center().y), egui::Align2::LEFT_CENTER, "ПРОСЛУШКА", egui::FontId::proportional(11.5), if mon_now { C_MINT } else { C_SOFT });
        if mon_now {
            mp.circle_filled(egui::pos2(mon_rect.right() - 9.0, mon_rect.top() + 9.0), 3.0, C_MINT);
        }
        mon_resp.clone().on_hover_text("Слышать обработанный голос в наушниках прослушки");
        if mon_resp.clicked() {
            self.config.monitor_enabled = !self.config.monitor_enabled;
            self.dirty = true;
            self.instant_save = true;
        }
        let by_resp = ui.interact(bypass_rect, ui.scope_id().with("bypass_btn"), egui::Sense::click());
        let bp = ui.painter();
        if self.config.bypass {
            bp.rect_filled(bypass_rect, 6.0, C_AMBER);
            bp.rect_stroke(bypass_rect, 6.0, egui::Stroke::new(1.0, with_alpha(C_AMBER, 220)), egui::StrokeKind::Inside);
            bp.text(bypass_rect.center(), egui::Align2::CENTER_CENTER, "BYPASS", egui::FontId::proportional(12.0), rgba(9, 11, 18, 255));
        } else {
            bp.rect_filled(bypass_rect, 6.0, if by_resp.hovered() { rgba(255, 255, 255, 28) } else { rgba(255, 255, 255, 13) });
            bp.rect_stroke(bypass_rect, 6.0, egui::Stroke::new(1.0, lcd_col), egui::StrokeKind::Inside);
            bp.text(bypass_rect.center(), egui::Align2::CENTER_CENTER, "BYPASS", egui::FontId::proportional(12.0), C_SOFT);
        }
        by_resp.clone().on_hover_text("Обход голосового DSP. Финальный лимитер и саундпад продолжают работать");
        if by_resp.clicked() {
            self.config.bypass = !self.config.bypass;
            self.dirty = true;
            self.instant_save = true;
        }
        for kind in 0..3u8 {
            let wrect = egui::Rect::from_min_size(egui::pos2(wins_x + (kind as f32) * 38.0, cy - 14.0), egui::vec2(34.0, 28.0));
            let w_resp = ui.interact(wrect, ui.scope_id().with(("win_btn", kind)), egui::Sense::click());
            let wp = ui.painter();
            let fill = if kind == 2 && w_resp.hovered() {
                rgba(229, 83, 75, 160)
            } else if w_resp.hovered() {
                rgba(255, 255, 255, 30)
            } else {
                rgba(255, 255, 255, 12)
            };
            wp.rect_filled(wrect, 6.0, fill);
            wp.rect_stroke(wrect, 6.0, egui::Stroke::new(1.0, lcd_col), egui::StrokeKind::Inside);
            let cx = wrect.center().x;
            let cyy = wrect.center().y;
            let stroke = egui::Stroke::new(1.2, C_SOFT);
            match kind {
                0 => {
                    wp.line_segment([egui::pos2(cx - 6.0, cyy), egui::pos2(cx + 6.0, cyy)], stroke);
                }
                1 => {
                    let sq = egui::Rect::from_center_size(egui::pos2(cx, cyy), egui::vec2(12.0, 12.0));
                    wp.rect_stroke(sq, 2.0, stroke, egui::StrokeKind::Inside);
                }
                _ => {
                    wp.line_segment([egui::pos2(cx - 6.0, cyy - 6.0), egui::pos2(cx + 6.0, cyy + 6.0)], stroke);
                    wp.line_segment([egui::pos2(cx - 5.0, cyy + 5.0), egui::pos2(cx + 5.0, cyy - 5.0)], stroke);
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
                    || mon_rect.contains(p)
                    || bypass_rect.contains(p)
                    || egui::Rect::from_min_size(egui::pos2(wins_x, cy - 14.0), egui::vec2(110.0, 28.0)).contains(p);
                if !inside {
                    self.maximized = !self.maximized;
                    let m = self.maximized;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(m));
                }
            }
        }
    }

    fn routing_bar(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 10.0, egui::Color32::from_rgb(17, 20, 28));
        painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 36, 51)), egui::StrokeKind::Inside);
        let inner = rect.shrink(10.0);
        let msg_fresh = !self.preset_message.is_empty() && self.preset_msg_at.elapsed() < Duration::from_secs(6);
        if !msg_fresh && !self.preset_message.is_empty() {
            self.preset_message.clear();
        }
        let active_user = self.active_user_preset_idx();
        let active_name = self.active_preset_name().unwrap_or_else(|| String::from("Пресет"));
        let seg_w = inner.width();
        let combo_w = inner.width() - 38.0 - if active_user.is_some() { 38.0 } else { 0.0 };
        let mut dev_changed = false;
        let mut restart_clicked = false;
        let mut plus_clicked = false;
        let mut delete_clicked = false;
        let mut pending_f: Option<usize> = None;
        let mut pending_u: Option<usize> = None;
        let mut plus_rect: Option<egui::Rect> = None;
        {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            child.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let (hrect, _hr) = child.allocate_exact_size(egui::vec2(inner.width(), 18.0), egui::Sense::hover());
            child.painter().with_clip_rect(hrect).text(hrect.left_center(), egui::Align2::LEFT_CENTER, "КАНАЛЬНАЯ ЛИНЕЙКА", egui::FontId::proportional(11.0), C_MUTED);
            child.add_space(6.0);
            if device_segment(&mut child, "in_dev", "INPUT: Микрофон", &self.input_devices, &mut self.config.input_device, seg_w) {
                dev_changed = true;
            }
            child.add_space(8.0);
            if device_segment(&mut child, "out_dev", "OUTPUT: VB-CABLE", &self.output_devices, &mut self.config.output_device, seg_w) {
                dev_changed = true;
            }
            child.add_space(8.0);
            if device_segment(&mut child, "mon_dev", "MONITOR: Наушники", &self.output_devices, &mut self.config.monitor_device, seg_w) {
                dev_changed = true;
            }
            child.add_space(10.0);
            let rresp = glass_btn(&mut child, "ПЕРЕЗАПУСК ЯДРА", egui::vec2(inner.width(), 28.0), 0, C_INDIGO, true);
            if rresp.clicked() {
                restart_clicked = true;
            }
            if self.needs_restart {
                let p = child.painter();
                let dp = egui::pos2(rresp.rect.right() - 9.0, rresp.rect.top() + 8.0);
                p.circle_filled(dp, 5.0, rgba(251, 191, 36, 60));
                p.circle_filled(dp, 3.0, C_AMBER);
            }
            rresp.on_hover_text("Обновить список устройств и перезапустить аудио-ядро");
            child.add_space(12.0);
            let meter_h = (inner.height() - 372.0).clamp(110.0, 400.0);
            let (mrect, _mr) = child.allocate_exact_size(egui::vec2(inner.width(), meter_h), egui::Sense::hover());
            draw_vu_bridge(child.painter(), mrect, self.vu_in_db, self.vu_in_peak, self.vu_out_db, self.vu_out_peak);
            child.add_space(6.0);
            let gr = self.gr_display_db;
            gr_bar(&mut child, gr);
            child.add_space(4.0);
            let (vrect, vr) = child.allocate_exact_size(egui::vec2(inner.width(), 20.0), egui::Sense::hover());
            let vp = child.painter();
            let lamp_on = self.gate_lamp;
            let lamp_col = if lamp_on { C_MINT } else { egui::Color32::from_rgb(88, 98, 118) };
            if lamp_on {
                vp.circle_filled(egui::pos2(vrect.left() + 6.0, vrect.center().y), 7.0, with_alpha(lamp_col, 70));
            }
            vp.circle_filled(egui::pos2(vrect.left() + 6.0, vrect.center().y), 3.5, lamp_col);
            vp.text(egui::pos2(vrect.left() + 16.0, vrect.center().y), egui::Align2::LEFT_CENTER, "GATE", egui::FontId::monospace(10.5), lamp_col);
            let vad_pct = self.vad_level.clamp(0.0, 1.0) * 100.0;
            let agc_db = self.agc_display_db;
            vp.with_clip_rect(vrect).text(vrect.right_center(), egui::Align2::RIGHT_CENTER, format!("VAD {:.0}% · AGC {:+.1} dB", vad_pct, agc_db), egui::FontId::monospace(10.5), C_MUTED);
            vr.on_hover_text(format!("Voice Activity Detection: {:.0}% · AGC gain {:+.1} dB", vad_pct, agc_db));
            let rest = child.available_height();
            if rest > 58.0 {
                child.add_space(rest - 50.0);
            }
            let (prect, _pr) = child.allocate_exact_size(egui::vec2(inner.width(), 12.0), egui::Sense::hover());
            child.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, "ПРЕСЕТ", egui::FontId::proportional(10.5), C_MUTED);
            child.add_space(3.0);
            child.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                egui::ComboBox::from_id_salt("preset_combo")
                    .selected_text(truncate_chars(&active_name, 20))
                    .width(combo_w)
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
                let (pc, prect2) = icon_btn(ui, 2, "Сохранить текущий набор как пользовательский пресет", self.preset_add_open, egui::vec2(30.0, 30.0), false);
                if pc {
                    plus_clicked = true;
                }
                plus_rect = Some(prect2);
                if active_user.is_some() {
                    let (dc, _dr) = icon_btn(ui, 3, "Удалить активный пользовательский пресет", false, egui::vec2(30.0, 30.0), false);
                    if dc {
                        delete_clicked = true;
                    }
                }
            });
        }
        if dev_changed {
            self.needs_restart = true;
            self.dirty = true;
            self.instant_save = true;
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
                let py = (anchor.top() - 132.0).max(8.0);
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
        let strip_w = (area.width() * 0.22).clamp(215.0, 260.0);
        let strip_rect = egui::Rect::from_min_size(area.min, egui::vec2(strip_w, area.height()));
        self.routing_bar(ui, strip_rect);
        let rack_area = egui::Rect::from_min_max(
            egui::pos2(area.left() + strip_w + gap, area.top()),
            egui::pos2(area.right(), area.bottom()),
        );
        let an_h = (area.height() * 0.24).clamp(130.0, 190.0);
        let an_rect = egui::Rect::from_min_size(rack_area.min, egui::vec2(rack_area.width(), an_h));
        let an_painter = ui.painter();
        an_painter.rect_filled(an_rect, 10.0, egui::Color32::from_rgb(11, 14, 20));
        an_painter.rect_stroke(an_rect, 10.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 36, 51)), egui::StrokeKind::Inside);
        let mut viz_changed = false;
        {
            let head_rect = egui::Rect::from_min_size(egui::pos2(an_rect.left() + 12.0, an_rect.top() + 6.0), egui::vec2(an_rect.width() - 24.0, 20.0));
            let mut head = ui.new_child(egui::UiBuilder::new().max_rect(head_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
            head.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
            let (trect, _tr) = head.allocate_exact_size(egui::vec2(210.0, 18.0), egui::Sense::hover());
            head.painter().with_clip_rect(trect).text(trect.left_center(), egui::Align2::LEFT_CENTER, "АНАЛИЗАТОР СПЕКТРА", egui::FontId::proportional(11.0), C_MUTED);
            let spacer = (head.available_width() - 186.0).max(0.0);
            head.add_space(spacer);
            let names = ["Спектр", "Волна", "Оба"];
            for (i, name) in names.iter().enumerate() {
                let (seg_rect, seg_resp) = head.allocate_exact_size(egui::vec2(58.0, 18.0), egui::Sense::click());
                let active = (self.config.viz_mode as usize) == i;
                let sp = head.painter();
                if active {
                    sp.rect_filled(seg_rect, 5.0, egui::Color32::from_rgb(27, 33, 48));
                    sp.rect_stroke(seg_rect, 5.0, egui::Stroke::new(1.0, with_alpha(C_CYAN, 140)), egui::StrokeKind::Inside);
                } else {
                    sp.rect_filled(seg_rect, 5.0, rgba(255, 255, 255, if seg_resp.hovered() { 24 } else { 12 }));
                    sp.rect_stroke(seg_rect, 5.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 20)), egui::StrokeKind::Inside);
                }
                sp.text(seg_rect.center(), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(10.5), if active { C_WHITE } else { C_MUTED });
                if seg_resp.clicked() && !active {
                    self.config.viz_mode = i as u32;
                    viz_changed = true;
                }
            }
        }
        if viz_changed {
            self.dirty = true;
            self.instant_save = true;
        }
        let plot = egui::Rect::from_min_max(
            egui::pos2(an_rect.left() + 12.0, an_rect.top() + 32.0),
            egui::pos2(an_rect.right() - 12.0, an_rect.bottom() - 22.0),
        );
        let painter = ui.painter();
        painter.rect_filled(plot, 6.0, egui::Color32::from_rgb(8, 10, 15));
        painter.rect_stroke(plot, 6.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(26, 31, 44)), egui::StrokeKind::Inside);
        for (freq, _label) in [(20.0f32, "20"), (50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10000.0, "10k"), (20000.0, "20k")] {
            let frac = ((freq / 20.0).ln() / (1000.0f32).ln()).clamp(0.0, 1.0);
            let x = plot.left() + frac * plot.width();
            painter.line_segment([egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())], egui::Stroke::new(1.0, rgba(255, 255, 255, 11)));
        }
        for db in [-12.0f32, -24.0, -36.0, -48.0] {
            let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
            let y = plot.bottom() - frac * plot.height();
            painter.line_segment([egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 10)));
            painter.text(egui::pos2(plot.left() + 3.0, y - 6.0), egui::Align2::LEFT_CENTER, format!("{db:.0}"), egui::FontId::monospace(8.5), rgba(148, 160, 184, 170));
        }
        match self.config.viz_mode {
            1 => {
                draw_wave(painter, plot, &self.wave_in, &self.wave_out);
            }
            2 => {
                let sh = (plot.height() * 0.58 - 3.0).max(30.0);
                let spec_rect = egui::Rect::from_min_size(plot.min, egui::vec2(plot.width(), sh));
                draw_spectrum(painter, spec_rect, &self.fft.levels, &self.fft.peaks, &self.fft_in.levels);
                let wave_rect = egui::Rect::from_min_size(egui::pos2(plot.left(), spec_rect.bottom() + 6.0), egui::vec2(plot.width(), (plot.height() - sh - 6.0).max(20.0)));
                draw_wave(painter, wave_rect, &self.wave_in, &self.wave_out);
            }
            _ => {
                draw_spectrum(painter, plot, &self.fft.levels, &self.fft.peaks, &self.fft_in.levels);
            }
        }
        let rack_rect = egui::Rect::from_min_max(
            egui::pos2(rack_area.left(), an_rect.bottom() + gap),
            egui::pos2(rack_area.right(), rack_area.bottom()),
        );
        self.rack_row(ui, rack_rect);
    }

    fn rack_row(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let arrow_w = 16.0f32;
        let mw = ((rect.width() - 6.0 * arrow_w) / 7.0).max(70.0);
        let ap = ui.painter();
        for i in 0..6 {
            let ax = rect.left() + (i as f32) * (mw + arrow_w) + mw + arrow_w * 0.5;
            ap.text(egui::pos2(ax, rect.top() + 20.0), egui::Align2::CENTER_CENTER, "›", egui::FontId::proportional(18.0), C_MUTED);
        }
        let bw = (mw - 24.0).max(50.0);
        let mh = rect.height();
        let mut x = rect.left();
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let on = self.config.noise_enabled;
            let (mut body, ch) = begin_card(ui, r, "GAIN", C_CYAN, (C_CYAN, C_INDIGO), on, Some(&mut self.config.noise_enabled), None);
            if ch {
                self.dirty = true;
                self.instant_save = true;
            }
            let slot = ((mh - 130.0) / 5.0).clamp(34.0, 56.0);
            if neon_slider(&mut body, "input_gain", &mut self.config.input_gain_db, -12.0..=36.0, 0.0, "Gain", "dB", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            let mut mix_pct = self.config.noise_mix * 100.0;
            if neon_slider(&mut body, "noise_mix", &mut mix_pct, 0.0..=100.0, 100.0, "RN Mix", "%", bw, slot, C_CYAN, C_INDIGO) {
                self.config.noise_mix = (mix_pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            if neon_slider(&mut body, "hp_freq", &mut self.config.hp_freq, 40.0..=160.0, 80.0, "HP", "Hz", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            {
                let mut on2 = self.config.agc_enabled;
                let agc_db = self.agc_display_db;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut on2, C_CYAN, C_INDIGO);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(36.0, 19.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "AGC", egui::FontId::proportional(11.5), C_SOFT);
                    let _ = agc_db;
                });
                if on2 != self.config.agc_enabled {
                    self.config.agc_enabled = on2;
                    self.dirty = true;
                    self.instant_save = true;
                }
            }
            if neon_slider(&mut body, "agc_target", &mut self.config.agc_target_db, -24.0..=-6.0, -14.0, "AGC Tgt", "dB", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            {
                let mut on2 = self.config.gate_enabled;
                let lamp_on = self.gate_lamp;
                body.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                    module_switch(ui, &mut on2, C_CYAN, C_INDIGO);
                    let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(64.0, 19.0), egui::Sense::hover());
                    ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Gate", egui::FontId::proportional(11.5), C_SOFT);
                    let aw = ui.available_width();
                    let (brect, _br) = ui.allocate_exact_size(egui::vec2(aw.max(30.0), 19.0), egui::Sense::hover());
                    let p = ui.painter();
                    let dc = if lamp_on { C_MINT } else { rgba(148, 160, 184, 150) };
                    if lamp_on {
                        p.circle_filled(egui::pos2(brect.right() - 6.0, brect.center().y), 7.0, with_alpha(dc, 70));
                    }
                    p.circle_filled(egui::pos2(brect.right() - 6.0, brect.center().y), 3.5, dc);
                });
                if on2 != self.config.gate_enabled {
                    self.config.gate_enabled = on2;
                    self.dirty = true;
                    self.instant_save = true;
                }
            }
            if neon_slider(&mut body, "gate_thr", &mut self.config.gate_threshold_db, -70.0..=-10.0, -45.0, "Gate", "dB", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
        }
        x += mw + arrow_w;
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let mut eq_on = self.config.low_shelf_enabled || self.config.mid_enabled || self.config.high_shelf_enabled;
            let eq_led = eq_on;
            let (mut body, ch2) = begin_card(ui, r, "EQ", C_PINK, (C_CYAN, C_PINK), eq_led, Some(&mut eq_on), None);
            if ch2 {
                self.config.low_shelf_enabled = eq_on;
                self.config.mid_enabled = eq_on;
                self.config.high_shelf_enabled = eq_on;
                self.dirty = true;
                self.instant_save = true;
            }
            let (crect, _cr) = body.allocate_exact_size(egui::vec2(bw, 100.0), egui::Sense::hover());
            if eq_curve(&mut body, crect, &mut self.config) {
                self.dirty = true;
            }
            body.add_space(8.0);
            let slot = ((mh - 170.0) / 4.0).clamp(34.0, 48.0);
            if neon_slider(&mut body, "eq_low", &mut self.config.low_shelf_gain_db, -15.0..=15.0, 0.0, "Low", "dB", bw, slot, C_CYAN, C_PINK) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "eq_mid_freq", &mut self.config.mid_freq, 400.0..=2500.0, 1000.0, "Mid F", "Hz", bw, slot, C_CYAN, C_PINK) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "eq_mid_gain", &mut self.config.mid_gain_db, -15.0..=15.0, 0.0, "Mid G", "dB", bw, slot, C_CYAN, C_PINK) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "eq_high", &mut self.config.high_shelf_gain_db, -15.0..=15.0, 0.0, "High", "dB", bw, slot, C_CYAN, C_PINK) {
                self.dirty = true;
            }
        }
        x += mw + arrow_w;
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let on = self.config.comp_enabled;
            let (mut body, ch) = begin_card(ui, r, "COMP", C_INDIGO, (C_CYAN, C_INDIGO), on, Some(&mut self.config.comp_enabled), None);
            if ch {
                self.dirty = true;
                self.instant_save = true;
            }
            let slot = ((mh - 150.0) / 5.0).clamp(34.0, 54.0);
            if neon_slider(&mut body, "comp_thr", &mut self.config.comp_threshold_db, -36.0..=0.0, -18.0, "Thr", "dB", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "comp_ratio", &mut self.config.comp_ratio, 1.0..=20.0, 4.0, "Ratio", ":1", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "comp_makeup", &mut self.config.comp_makeup_db, 0.0..=24.0, 0.0, "Makeup", "dB", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "comp_attack", &mut self.config.comp_attack_ms, 0.1..=100.0, 10.0, "Attack", "ms", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            if neon_slider(&mut body, "comp_release", &mut self.config.comp_release_ms, 10.0..=1000.0, 150.0, "Release", "ms", bw, slot, C_CYAN, C_INDIGO) {
                self.dirty = true;
            }
            body.add_space(4.0);
            let gr = self.gr_display_db;
            gr_bar(&mut body, gr);
        }
        x += mw + arrow_w;
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let on = self.config.pitch_enabled;
            let (mut body, ch) = begin_card(ui, r, "PITCH", C_PITCH, (C_PITCH, C_PINK), on, Some(&mut self.config.pitch_enabled), None);
            if ch {
                self.dirty = true;
                self.instant_save = true;
            }
            let slot = 44.0;
            if neon_slider(&mut body, "pitch_shift", &mut self.config.pitch_semitones, -12.0..=12.0, 0.0, "Сдвиг", "ст.", bw, slot, C_PITCH, C_PINK) {
                self.dirty = true;
            }
            let mut pct = self.config.pitch_mix * 100.0;
            if neon_slider(&mut body, "pitch_mix", &mut pct, 0.0..=100.0, 100.0, "Mix", "%", bw, slot, C_PITCH, C_PINK) {
                self.config.pitch_mix = (pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            body.add_space(8.0);
            let semi = self.config.pitch_semitones;
            let (srect, _sr) = body.allocate_exact_size(egui::vec2(bw, 18.0), egui::Sense::hover());
            body.painter().with_clip_rect(srect).text(srect.center(), egui::Align2::CENTER_CENTER, format!("{semi:+.1} semitones"), egui::FontId::monospace(11.0), C_PITCH);
        }
        x += mw + arrow_w;
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let on = self.config.saturation_enabled;
            let (mut body, ch) = begin_card(ui, r, "SAT", C_SAT, (C_AMBER, egui::Color32::from_rgb(249, 115, 22)), on, Some(&mut self.config.saturation_enabled), None);
            if ch {
                self.dirty = true;
                self.instant_save = true;
            }
            let slot = 44.0;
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
        x += mw + arrow_w;
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let on = self.config.radio_enabled;
            let (mut body, ch) = begin_card(ui, r, "RADIO", C_RADIO, (C_RADIO, C_REVERB), on, Some(&mut self.config.radio_enabled), None);
            if ch {
                self.dirty = true;
                self.instant_save = true;
            }
            let slot = 44.0;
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
            if glass_btn(&mut body, "Шум", egui::vec2(bw, 26.0), if noise_on { 1 } else { 0 }, C_RADIO, true).clicked() {
                noise_on = !noise_on;
            }
            body.add_space(6.0);
            if glass_btn(&mut body, "Beep", egui::vec2(bw, 26.0), if roger_on { 1 } else { 0 }, C_RADIO, true).clicked() {
                roger_on = !roger_on;
            }
            if noise_on != self.config.radio_noise {
                self.config.radio_noise = noise_on;
                self.dirty = true;
                self.instant_save = true;
            }
            if roger_on != self.config.radio_roger {
                self.config.radio_roger = roger_on;
                self.dirty = true;
                self.instant_save = true;
            }
        }
        x += mw + arrow_w;
        {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(mw, mh));
            let on = self.config.reverb_enabled;
            let (mut body, ch) = begin_card(ui, r, "REVERB", C_REVERB, (C_REVERB, C_CYAN), on, Some(&mut self.config.reverb_enabled), None);
            if ch {
                self.dirty = true;
                self.instant_save = true;
            }
            let slot = 44.0;
            let mut pct = self.config.reverb_room_size * 100.0;
            if neon_slider(&mut body, "reverb_room", &mut pct, 0.0..=100.0, 50.0, "Room", "%", bw, slot, C_REVERB, C_CYAN) {
                self.config.reverb_room_size = (pct / 100.0).clamp(0.0, 1.0);
                self.dirty = true;
            }
            let mut pct2 = self.config.reverb_damping * 100.0;
            if neon_slider(&mut body, "reverb_damp", &mut pct2, 0.0..=100.0, 50.0, "Damp", "%", bw, slot, C_REVERB, C_CYAN) {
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
            let (hrect, hr) = child.allocate_exact_size(egui::vec2(150.0, 19.0), egui::Sense::hover());
            child.painter().with_clip_rect(hrect).text(hrect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&format!("Стоп всё: {stop_hk}"), 24), egui::FontId::proportional(11.5), C_SOFT);
            hr.on_hover_text(format!("Стоп всё — хоткей: {stop_hk}"));
            if glass_btn(&mut child, "Захват", egui::vec2(66.0, 24.0), 0, C_INDIGO, true).on_hover_text("Назначить глобальный хоткей для остановки всех пэдов").clicked() {
                capture_target = Some(HotkeyTarget::StopAll);
            }
            if glass_btn(&mut child, "Сброс", egui::vec2(58.0, 24.0), 0, C_INDIGO, true).on_hover_text("Снять хоткей стоп всё").clicked() {
                clear_hotkey = Some(HotkeyTarget::StopAll);
            }
            if glass_btn(&mut child, "Сбросить на стандартные", egui::vec2(168.0, 24.0), 0, C_INDIGO, true).on_hover_text("Вернуть встроенные звуки в пэды 1–8").clicked() {
                control.reset_builtins();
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
                if tile_resp.secondary_clicked() {
                    select_action = Some(idx);
                } else if tile_resp.clicked() {
                    select_action = Some(idx);
                    if snap.playing {
                        stop_action = Some(idx);
                    } else if matches!(snap.status, PadStatus::Ready) {
                        play_action = Some(idx);
                    }
                }
                let accent = egui::Color32::from_rgb(snap.color[0], snap.color[1], snap.color[2]);
                let painter = grid_ui.painter();
                let fill = if is_selected { rgba(21, 25, 36, 242) } else { C_CARD };
                painter.rect_filled(rect, 12.0, fill);
                painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, if is_selected { rgba(56, 189, 248, 130) } else { C_BORDER }), egui::StrokeKind::Inside);
                if snap.playing {
                    painter.rect_stroke(rect.shrink(2.5), 10.0, egui::Stroke::new(2.0, with_alpha(accent, 220)), egui::StrokeKind::Inside);
                }
                let is_empty_pad = snap.path.is_none() && matches!(snap.status, PadStatus::Empty);
                if !is_empty_pad { if let Some(hk) = &snap.hotkey {
                    let bw2 = ((hk.chars().count() as f32) * 7.0 + 16.0).clamp(30.0, 118.0);
                    let badge = egui::Rect::from_min_size(egui::pos2(rect.right() - 8.0 - bw2, rect.top() + 38.0), egui::vec2(bw2, 19.0));
                    painter.rect_filled(badge, 9.5, rgba(255, 255, 255, 13));
                    painter.rect_stroke(badge, 9.5, egui::Stroke::new(1.0, rgba(255, 255, 255, 24)), egui::StrokeKind::Inside);
                    painter.with_clip_rect(badge).text(badge.center(), egui::Align2::CENTER_CENTER, truncate_chars(hk, 14), egui::FontId::monospace(10.5), C_SOFT);
                }
                }
                if is_empty_pad {
                    let icon_text = if snap.icon.is_empty() { format!("{}", idx + 1) } else { snap.icon.clone() };
                    let icon_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 12.0), egui::vec2(56.0, 28.0));
                    painter.with_clip_rect(icon_rect).text(icon_rect.left_center(), egui::Align2::LEFT_CENTER, icon_text, egui::FontId::proportional(22.0), C_TEXT);
                    painter.text(rect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(30.0), rgba(255, 255, 255, 36));
                } else {
                let icon_text = if snap.icon.is_empty() { format!("{}", idx + 1) } else { snap.icon.clone() };
                let icon_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 20.0), egui::vec2(56.0, 28.0));
                painter.with_clip_rect(icon_rect).text(icon_rect.left_center(), egui::Align2::LEFT_CENTER, icon_text, egui::FontId::proportional(22.0), C_TEXT);
                painter.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 52.0), egui::vec2(3.0, 24.0)), 1.5, accent);
                let name_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 24.0, rect.top() + 52.0), egui::vec2((rect.width() - 36.0).max(20.0), 18.0));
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
                let status_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 24.0, rect.top() + 72.0), egui::vec2((rect.width() - 36.0).max(20.0), 15.0));
                painter.with_clip_rect(status_rect).text(status_rect.left_center(), egui::Align2::LEFT_CENTER, status_text, egui::FontId::proportional(11.5), status_color);
                let mode_text = if snap.mode == PlayMode::Restart { "Restart" } else { "Overlay" };
                let meta = format!("{} · {:+.0} dB", mode_text, snap.gain_db);
                let meta_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 24.0, rect.top() + 89.0), egui::vec2((rect.width() - 36.0).max(20.0), 14.0));
                painter.with_clip_rect(meta_rect).text(meta_rect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&meta, 34), egui::FontId::monospace(10.5), C_MUTED);
                }
                if snap.index < 9 && snap.hotkey.is_none() {
                    let num_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - 66.0, rect.bottom() - 36.0), egui::vec2(54.0, 14.0));
                    painter.with_clip_rect(num_rect).text(num_rect.right_center(), egui::Align2::RIGHT_CENTER, format!("NUM {}", snap.index + 1), egui::FontId::monospace(10.0), C_MUTED);
                }
                if snap.playing || snap.progress > 0.0 || matches!(snap.status, PadStatus::Loading) {
                    if snap.playing {
                        let pct_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 24.0, rect.bottom() - 38.0), egui::vec2(110.0, 13.0));
                        painter.with_clip_rect(pct_rect).text(pct_rect.left_center(), egui::Align2::LEFT_CENTER, format!("Играет · {:.0}%", snap.progress.clamp(0.0, 1.0) * 100.0), egui::FontId::monospace(10.5), C_MINT);
                    }
                    let bar = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.bottom() - 22.0), egui::vec2(rect.width() - 24.0, 6.0));
                    painter.rect_filled(bar, 2.0, rgba(255, 255, 255, 14));
                    let fw = bar.width() * snap.progress.clamp(0.0, 1.0);
                    if fw > 2.0 {
                        painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(fw, 6.0)), 2.0, accent);
                    }
                }

                if !is_empty_pad {
                let gear_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - 32.0, rect.top() + 8.0), egui::vec2(24.0, 24.0));
                let gear_resp = grid_ui.interact(gear_rect, grid_ui.scope_id().with(("sp_gear", idx)), egui::Sense::click());
                let gp2 = grid_ui.painter();
                let gcol = if gear_resp.hovered() { C_WHITE } else { C_MUTED };
                let gc = gear_rect.center();
                gp2.circle_stroke(gc, 5.0, egui::Stroke::new(1.2, gcol));
                for k in 0..6 {
                    let a = (k as f32) * std::f32::consts::PI / 3.0;
                    let p1 = egui::pos2(gc.x + a.cos() * 6.5, gc.y + a.sin() * 6.5);
                    let p2 = egui::pos2(gc.x + a.cos() * 8.5, gc.y + a.sin() * 8.5);
                    gp2.line_segment([p1, p2], egui::Stroke::new(1.2, gcol));
                }
                gp2.circle_filled(gc, 1.6, gcol);
                gear_resp.clone().on_hover_text("Настройки пэда (правая кнопка по пэду)");
                if gear_resp.clicked() {
                    select_action = Some(idx);
                }
                }
                let hover_text = {
                    let path_text = snap.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| String::from("файл не назначен"));
                    let status_full = match &snap.status {
                        PadStatus::Empty => String::from("Пустой"),
                        PadStatus::Loading => String::from("Загрузка…"),
                        PadStatus::Ready => String::from("Готово"),
                        PadStatus::Failed(msg) => msg.clone(),
                    };
                    format!("Пэд {} · {}\n{}\nХоткей: {}\n{}\nКлик — играть/стоп · ПКМ или шестерёнка — настройки", idx + 1, snap.name, status_full, snap.hotkey.clone().unwrap_or_else(|| String::from("нет")), path_text)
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
                if path.to_string_lossy().starts_with("builtin:") {
                    body.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, "Встроенный звук", egui::FontId::proportional(11.5), C_MUTED);
                } else {
                    body.painter().with_clip_rect(prect).text(prect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&path.display().to_string(), 52), egui::FontId::proportional(11.5), C_MUTED);
                    presp.on_hover_text(path.display().to_string());
                }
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
                    p.rect_filled(egui::Rect::from_min_size(track.min, egui::vec2(fw, 6.0)), 3.0, accent);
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
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(76.0, 26.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Цвет", egui::FontId::proportional(12.0), C_SOFT);
                let palette: [[u8; 3]; 8] = [[56, 189, 248], [167, 139, 250], [82, 217, 168], [251, 191, 36], [248, 113, 113], [244, 114, 182], [45, 212, 191], [148, 163, 184]];
                for (i, c) in palette.iter().enumerate() {
                    let (srect, sresp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                    let col = egui::Color32::from_rgb(c[0], c[1], c[2]);
                    let p = ui.painter();
                    p.circle_filled(srect.center(), 7.0, col);
                    if snap.color == *c {
                        p.circle_stroke(srect.center(), 9.0, egui::Stroke::new(1.6, C_WHITE));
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
            if self.config != self.saved_config {
                if self.save_tx.send(self.config.clone()).is_ok() {
                    self.saved_config = self.config.clone();
                    self.last_send = Instant::now();
                }
                self.dirty = false;
                self.last_save = Instant::now();
            }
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
                self.draw_bg(ui);
                self.header_bar(ui);
                ui.add_space(8.0);
                match self.tab {
                    1 => {
                        self.soundpad_page(ui);
                    }
                    _ => {
                        self.mic_page(ui);
                    }
                }
                self.shared.apply(&self.config);
                if self.config != self.prev_config {
                    self.prev_config = self.config.clone();
                    self.last_change = Instant::now();
                }
                if self.config != self.saved_config {
                    self.dirty = true;
                    let debounce_due = self.last_change.elapsed() >= Duration::from_millis(400);
                    let throttle_due = self.last_send.elapsed() >= Duration::from_millis(1000);
                    if self.instant_save || (debounce_due && throttle_due) {
                        if self.save_tx.send(self.config.clone()).is_ok() {
                            self.saved_config = self.config.clone();
                            self.last_send = Instant::now();
                        }
                        self.instant_save = false;
                        self.dirty = false;
                        self.last_save = Instant::now();
                    }
                } else {
                    self.instant_save = false;
                    self.dirty = false;
                }
            });
        self.draw_resize_handles(&ctx);
    }
}