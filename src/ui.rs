use crate::audio::{enumerate_devices, pick_vbcable_input, AudioEngine};
use crate::soundpad::{HotkeyTarget, PadControl, PadStatus, PlayMode, SoundpadConfig, PAD_COUNT};
use crate::state::{
    autostart_in_tray_enabled, cascade_db, config_path, eq_coefficients, factory_presets, linear_to_db, load_config, load_user_presets,
    save_config, save_user_presets, set_autostart_in_tray, spawn_config_saver, Config, Meters, MicProfile, PresetCategory, SharedParams, UserPreset,
};
use crate::tray::{TrayAction, TrayController};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const C_TEXT: egui::Color32 = egui::Color32::from_rgb(232, 237, 247);
const C_SOFT: egui::Color32 = egui::Color32::from_rgb(199, 208, 224);
const C_MUTED: egui::Color32 = egui::Color32::from_rgb(148, 160, 184);
const C_WHITE: egui::Color32 = egui::Color32::from_rgb(241, 245, 249);
static SHOW_WINDOW_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

enum MyinstMsg {
    Results(Vec<(String, String)>),
    PreviewReady(std::sync::Arc<Vec<f32>>),
    Saved(std::path::PathBuf),
    Failed(String),
}
const C_CYAN: egui::Color32 = egui::Color32::from_rgb(56, 189, 248);
const C_INDIGO: egui::Color32 = egui::Color32::from_rgb(99, 102, 241);
const C_INDIGO_L: egui::Color32 = egui::Color32::from_rgb(167, 155, 250);
const C_PINK: egui::Color32 = egui::Color32::from_rgb(236, 72, 153);
const C_MINT: egui::Color32 = egui::Color32::from_rgb(16, 185, 129);
const C_AMBER: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
const C_RED: egui::Color32 = egui::Color32::from_rgb(248, 113, 113);
const C_PITCH: egui::Color32 = egui::Color32::from_rgb(167, 139, 250);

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
    factory: Vec<(&'static str, Config, PresetCategory)>,
    user_presets: Vec<UserPreset>,
    preset_name: String,
    preset_message: String,
    preset_msg_at: Instant,
    preset_add_open: bool,
    preset_sel: Option<(bool, usize)>,
    preset_tab: PresetCategory,
    preset_capture: Option<String>,
    preset_ctx: Option<(bool, usize)>,
    preset_ctx_pos: egui::Pos2,
    fft: FftAnalyzer,
    fft_in: FftAnalyzer,
    tray: Option<TrayController>,
    tray_hidden: bool,
    exit_requested: bool,
    last_tray_mode: u8,
    last_tray_bypass: bool,
    vu_in_peak: f32,
    vu_out_peak: f32,
    vu_in_peak_timer: f32,
    vu_out_peak_timer: f32,
    bg_texture: Option<egui::TextureHandle>,
    grain_texture: Option<egui::TextureHandle>,
    aurora_warm: f32,
    aurora_phase: f64,
    rack_open: bool,
    sp_ctx_pad: Option<usize>,
    sp_ctx_pos: egui::Pos2,
    calib_prev_status: u32,
    calib_error_text: String,
    calib_info_text: String,
    probe_auto: bool,
    probe_auto_started: bool,
    myinst_open: bool,
    myinst_query: String,
    myinst_results: Vec<(String, String)>,
    myinst_loading: bool,
    myinst_preview_url: Option<String>,
    myinst_preview_until: Option<Instant>,
    myinst_status: String,
    myinst_rx: Option<std::sync::mpsc::Receiver<MyinstMsg>>,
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
    last_poll: Option<Instant>,
    sp_featured: Option<usize>,
    sp_prev_active: [bool; PAD_COUNT],
    tray_command: Arc<AtomicU8>,
    exit_deadline: Option<Instant>,
    last_window_pos: Option<[f32; 2]>,
    window_pos_at: Option<Instant>,
    autostart_tray: bool,
    sp_pad_rects: [Option<egui::Rect>; PAD_COUNT],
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
    let h = 256usize;
    let mut pixels: Vec<egui::Color32> = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 / (w - 1) as f32) - 0.5;
            let dy = (y as f32 / (h - 1) as f32) - 0.5;
            let d2 = dx * dx + dy * dy;
            let a = (-d2 * 9.0).exp() * 255.0;
            pixels.push(egui::Color32::from_rgba_unmultiplied(255, 255, 255, a.min(255.0) as u8));
        }
    }
    let image = egui::ColorImage::new([w, h], pixels);
    ctx.load_texture("aurora_radial", image, egui::TextureOptions::LINEAR)
}

fn make_grain_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let w = 128usize;
    let h = 128usize;
    let mut pixels: Vec<egui::Color32> = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let mut s = ((x as u32).wrapping_mul(2654435761)) ^ ((y as u32).wrapping_mul(2246822519));
            s ^= s >> 13;
            s = s.wrapping_mul(1274126177);
            s ^= s >> 16;
            let v = s % 1000;
            let a = (v % 15) as u8;
            if v > 500 {
                pixels.push(egui::Color32::from_rgba_unmultiplied(255, 255, 255, a));
            } else {
                pixels.push(egui::Color32::from_rgba_unmultiplied(0, 0, 0, a));
            }
        }
    }
    let image = egui::ColorImage::new([w, h], pixels);
    ctx.load_texture("fine_grain", image, egui::TextureOptions::LINEAR)
}

fn neon_slider(ui: &mut egui::Ui, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32) -> bool {
    let mut changed = false;
    let w = width.max(60.0);
    let slot = slot_h.max(30.0);
    ui.push_id(id, |ui| {
        let (region, _resp) = ui.allocate_exact_size(egui::vec2(w, slot), egui::Sense::hover());
        let painter = ui.painter();
        let clip = painter.with_clip_rect(region);
        clip.text(egui::pos2(region.left(), region.top() + 8.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_SOFT);
        let min = *range.start();
        let max = *range.end();
        let span = (max - min).max(0.001);
        let text = slider_value_text(*value, span, suffix);
        clip.text(egui::pos2(region.right(), region.top() + 8.0), egui::Align2::RIGHT_CENTER, &text, egui::FontId::monospace(12.0), C_WHITE);
        let cy = region.top() + 22.0;
        let track = egui::Rect::from_min_size(egui::pos2(region.left(), cy - 2.0), egui::vec2(w, 4.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left(), region.top() + 12.0), egui::pos2(region.right(), region.top() + slot.min(38.0)));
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
        let painter = ui.painter();
        painter.rect_filled(track, 2.0, rgba(255, 255, 255, 45));
        let filled_w = track.width() * frac;
        if filled_w > 2.0 {
            let filled = egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 4.0));
            painter.rect_filled(filled, 2.0, egui::Color32::WHITE);
        }
        let hx = (track.left() + filled_w).clamp(track.left() + 6.0, track.right() - 6.0);
        let kr = if resp.hovered() || resp.has_focus() { 7.0 } else { 6.0 };
        painter.circle_filled(egui::pos2(hx, cy + 1.0), kr, rgba(0, 0, 0, 90));
        painter.circle_filled(egui::pos2(hx, cy), kr, egui::Color32::WHITE);
        if resp.hovered() { resp.on_hover_text(format!("{label}: {text} · Ctrl+колесо — точная настройка · двойной клик — сброс")); }
    });
    changed
}

fn high_pass_slider(ui: &mut egui::Ui, value: &mut f32, width: f32, slot_h: f32) -> bool {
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
        clip.text(egui::pos2(region.left(), region.top() + 8.0), egui::Align2::LEFT_CENTER, "High-Pass", egui::FontId::proportional(12.0), C_SOFT);
        let text = format!("{value:.0} Hz");
        clip.text(egui::pos2(region.right(), region.top() + 8.0), egui::Align2::RIGHT_CENTER, &text, egui::FontId::proportional(12.0), C_WHITE);
        let cy = region.top() + 22.0;
        let track = egui::Rect::from_min_size(egui::pos2(region.left(), cy - 2.0), egui::vec2(w, 4.0));
        let hit = egui::Rect::from_min_max(egui::pos2(region.left(), region.top() + 12.0), egui::pos2(region.right(), region.top() + slot.min(38.0)));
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
        painter.rect_filled(track, 2.0, rgba(255, 255, 255, 45));
        let filled_w = track.width() * frac;
        if filled_w > 2.0 {
            let filled = egui::Rect::from_min_size(track.min, egui::vec2(filled_w, 4.0));
            painter.rect_filled(filled, 2.0, egui::Color32::WHITE);
        }
        let hx = (track.left() + filled_w).clamp(track.left() + 6.0, track.right() - 6.0);
        let kr = if resp.hovered() { 7.0 } else { 6.0 };
        painter.circle_filled(egui::pos2(hx, cy + 1.0), kr, rgba(0, 0, 0, 90));
        painter.circle_filled(egui::pos2(hx, cy), kr, egui::Color32::WHITE);
        if resp.hovered() {
            resp.on_hover_text(format!("High-Pass: {value:.0} Hz · Ctrl+колесо — настройка · двойной клик — сброс"));
        }
    });
    changed
}

fn cfg_slider(ui: &mut egui::Ui, dirty: &mut bool, id: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, suffix: &str, width: f32, slot_h: f32) {
    if neon_slider(ui, id, value, range, default, label, suffix, width, slot_h) { *dirty = true; }
}

fn module_switch(ui: &mut egui::Ui, value: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(38.0, 21.0), egui::Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *value = !*value;
        changed = true;
    }
    let anim = ui.ctx().animate_bool(resp.id, *value);
    let painter = ui.painter();
    let track_col = mixc(rgba(255, 255, 255, 38), rgba(94, 158, 255, 46), anim);
    painter.rect_filled(rect, 10.5, track_col);
    if anim > 0.05 {
        painter.rect_stroke(rect, 10.5, egui::Stroke::new(1.0, with_alpha(egui::Color32::from_rgb(94, 158, 255), (anim * 255.0) as u8)), egui::StrokeKind::Inside);
    }
    let kx = rect.left() + 10.5 + anim * (rect.width() - 21.0);
    let kc = egui::pos2(kx, rect.center().y);
    let knob_col = mixc(egui::Color32::WHITE, egui::Color32::from_rgb(168, 203, 255), anim);
    painter.circle_filled(kc, 7.0, knob_col);
    changed
}

fn glass_btn(ui: &mut egui::Ui, text: &str, size: egui::Vec2, mode: u8, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    let hovered = enabled && resp.hovered();
    let (fill, stroke_col, text_col) = if !enabled {
        (rgba(255, 255, 255, 8), rgba(255, 255, 255, 20), rgba(255, 255, 255, 110))
    } else if mode == 1 {
        (rgba(94, 158, 255, 46), egui::Color32::from_rgb(94, 158, 255), egui::Color32::from_rgb(168, 203, 255))
    } else if mode == 2 {
        (rgba(255, 90, 90, 40), egui::Color32::from_rgb(255, 90, 90), egui::Color32::from_rgb(255, 158, 158))
    } else if hovered {
        (rgba(255, 255, 255, 26), rgba(255, 255, 255, 60), C_WHITE)
    } else {
        (rgba(255, 255, 255, 13), rgba(255, 255, 255, 30), C_WHITE)
    };
    painter.rect_filled(rect, 8.0, fill);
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

fn begin_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, _accent: egui::Color32, enabled: bool, switch: Option<&mut bool>, viz: Option<&mut u32>) -> (egui::Ui, bool) {
    let pointer = ui.ctx().input(|i| i.pointer.latest_pos());
    let hovered = pointer.map(|p| rect.contains(p)).unwrap_or(false);
    let painter = ui.painter();
    let fill = if hovered {
        egui::Color32::from_rgba_unmultiplied(30, 34, 46, 215)
    } else {
        egui::Color32::from_rgba_unmultiplied(18, 20, 26, 199)
    };
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(rect, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 10)), egui::StrokeKind::Inside);
    let segs = 28usize;
    let gx0 = rect.left() + 12.0;
    let gw = (rect.width() - 24.0).max(10.0);
    let seg_w = gw / (segs as f32);
    for i in 0..segs {
        let t = (i as f32 + 0.5) / (segs as f32);
        let center_a = (std::f32::consts::PI * t).sin().powf(1.4);
        let mut boost = 0.75f32;
        if let Some(pp) = pointer {
            let dx = (gx0 + t * gw - pp.x) / 110.0;
            boost = 0.55 + 0.65 * (-(dx * dx)).exp();
        }
        let base_a = if hovered { 150.0 } else { 80.0 };
        let a = (center_a * base_a * boost).clamp(0.0, 200.0) as u8;
        if a > 2 {
            painter.rect_filled(egui::Rect::from_min_size(egui::pos2(gx0 + (i as f32) * seg_w, rect.top() + 1.0), egui::vec2(seg_w + 1.0, 1.0)), 0.5, egui::Color32::from_rgba_unmultiplied(255, 255, 255, a));
        }
    }
    let inner = rect.shrink(12.0);
    let head_rect = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), 24.0));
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
    let led_col = if enabled { _accent } else { rgba(255, 255, 255, 70) };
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
                sp.rect_filled(seg_rect, 8.0, rgba(94, 158, 255, 46));
                sp.rect_stroke(seg_rect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(94, 158, 255)), egui::StrokeKind::Inside);
            } else {
                sp.rect_filled(seg_rect, 8.0, rgba(255, 255, 255, if seg_resp.hovered() { 28 } else { 18 }));
            }
            sp.text(seg_rect.center(), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(10.5), if active { egui::Color32::from_rgb(168, 203, 255) } else { C_SOFT });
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
    let div_y = inner.top() + 30.0;
    ui.painter().line_segment([egui::pos2(inner.left(), div_y), egui::pos2(inner.right(), div_y)], egui::Stroke::new(1.0, rgba(255, 255, 255, 10)));
    let body_rect = egui::Rect::from_min_max(egui::pos2(inner.left(), inner.top() + 38.0), inner.max);
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect).layout(egui::Layout::top_down(egui::Align::Min)));
    body.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    (body, changed)
}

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

fn draw_silk_spectrum(painter: &egui::Painter, rect: egui::Rect, levels: &[f32], in_levels: &[f32], dim: f32, gr_db: f32, alpha_scale: f32) {
    if rect.height() < 14.0 || rect.width() < 30.0 {
        return;
    }
    let sm = smooth_bars(levels);
    let sm_in = smooth_bars(in_levels);
    let x0 = rect.left() + 4.0;
    let w = rect.width() - 8.0;
    let bottom = rect.bottom() - 4.0;
    let top = rect.top() + 6.0;
    let usable = (bottom - top).max(10.0);
    let pt = |i: usize, arr: &[f32; 56]| -> egui::Pos2 {
        let ci = i.min(55);
        egui::pos2(x0 + w * (ci as f32) / 55.0, bottom - arr[ci].clamp(0.0, 1.0) * usable * 0.94 - 1.0)
    };
    let dim = dim.clamp(0.15, 1.0);
    let a_fill = ((95.0 * dim * alpha_scale) as u8).max(1);
    let slices = 6usize;
    for i in 0..55 {
        let p0 = pt(i, &sm);
        let p1 = pt(i + 1, &sm);
        let step_w = (p1.x - p0.x).max(0.5);
        let top_y = p0.y.min(p1.y);
        let h = (bottom - top_y).max(1.0);
        let seg_h = h / (slices as f32);
        for s in 0..slices {
            let frac = (s as f32) / (slices as f32);
            let alpha = (f32::from(a_fill) * (1.0 - frac * 0.85)) as u8;
            let y = top_y + seg_h * (s as f32);
            painter.rect_filled(egui::Rect::from_min_size(egui::pos2(p0.x, y), egui::vec2(step_w + 0.7, seg_h + 0.7)), 0.0, egui::Color32::from_rgba_unmultiplied(94, 158, 255, alpha));
        }
    }
    let gr_mix = if gr_db < -1.0 { ((-gr_db) / 12.0).clamp(0.0, 1.0) } else { 0.0 };
    for i in 0..55 {
        let p0 = pt(i, &sm);
        let p1 = pt(i + 1, &sm);
        let lvl = sm[i].max(sm[(i + 1).min(55)]).clamp(0.0, 1.0);
        let warm = gr_mix * lvl;
        let base = egui::Color32::from_rgb(232, 240, 255);
        let warm_col = egui::Color32::from_rgb(255, 176, 120);
        let mixed = mixc(base, warm_col, warm);
        let main_a = (255.0 * dim * alpha_scale) as u8;
        let col = egui::Color32::from_rgba_unmultiplied(mixed.r(), mixed.g(), mixed.b(), main_a);
        painter.line_segment([p0, p1], egui::Stroke::new(6.0, with_alpha(col, ((f32::from(main_a) * 0.32) as u8).max(1))));
        painter.line_segment([p0, p1], egui::Stroke::new(2.0, col));
        let ip0 = pt(i, &sm_in);
        let ip1 = pt(i + 1, &sm_in);
        painter.line_segment([ip0, ip1], egui::Stroke::new(1.2, egui::Color32::from_rgba_unmultiplied(255, 255, 255, (70.0 * dim * alpha_scale) as u8)));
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

fn mixer_strip(ui: &mut egui::Ui, rect: egui::Rect, id: &str, label: &str, value: &mut f32, min: f32, max: f32, def: f32, left_kind: u8, left_on: bool) -> (bool, bool) {
    let mut changed = false;
    let mut left_clicked = false;
    let left_w = if left_kind == 0 { 34.0 } else { 58.0 };
    let painter = ui.painter();
    painter.rect_filled(rect, 17.0, rgba(255, 255, 255, 10));
    painter.rect_stroke(rect, 17.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 12)), egui::StrokeKind::Inside);
    let span = (max - min).max(0.001);
    let frac = ((*value - min) / span).clamp(0.0, 1.0);
    let fill_w = rect.width() * frac;
    if fill_w > 18.0 {
        let frect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + fill_w, rect.bottom()));
        painter.with_clip_rect(rect).rect_filled(frect, 17.0, rgba(255, 255, 255, 38));
    }
    let cy = rect.center().y;
    let left_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 5.0, cy - 12.0), egui::vec2(left_w, 24.0));
    let lresp = ui.interact(left_rect, ui.scope_id().with((id, "left")), egui::Sense::click());
    if left_kind == 0 {
        let col = if left_on { egui::Color32::from_rgb(248, 113, 113) } else { C_SOFT };
        line_icon(&painter, left_rect.center(), 7, col);
        if left_on {
            painter.line_segment([left_rect.center() + egui::vec2(-8.0, 8.0), left_rect.center() + egui::vec2(9.0, -8.0)], egui::Stroke::new(1.5, col));
        }
    } else {
        let (pill_fill, pill_stroke, pill_text) = if left_kind == 2 {
            (rgba(255, 90, 90, 40), egui::Color32::from_rgb(255, 90, 90), egui::Color32::from_rgb(255, 158, 158))
        } else if left_on {
            (rgba(94, 158, 255, 46), egui::Color32::from_rgb(94, 158, 255), egui::Color32::from_rgb(168, 203, 255))
        } else if lresp.hovered() {
            (rgba(255, 255, 255, 26), rgba(255, 255, 255, 60), C_MUTED)
        } else {
            (rgba(255, 255, 255, 13), rgba(255, 255, 255, 30), C_MUTED)
        };
        painter.rect_filled(left_rect, 8.0, pill_fill);
        painter.rect_stroke(left_rect, 8.0, egui::Stroke::new(1.0, pill_stroke), egui::StrokeKind::Inside);
        if left_kind == 1 {
            painter.text(left_rect.center(), egui::Align2::CENTER_CENTER, if left_on { "ON" } else { "OFF" }, egui::FontId::proportional(10.0), pill_text);
        } else {
            line_icon(&painter, egui::pos2(left_rect.left() + 9.0, cy), 8, pill_text);
            painter.text(egui::pos2(left_rect.left() + 18.0, cy), egui::Align2::LEFT_CENTER, "СТОП", egui::FontId::proportional(9.5), pill_text);
        }
    }
    if lresp.clicked() {
        left_clicked = true;
    }
    let main_left = left_rect.right() + 10.0;
    let main_rect = egui::Rect::from_min_size(egui::pos2(main_left, rect.top() + 2.0), egui::vec2((rect.right() - 8.0 - main_left).max(20.0), rect.height() - 4.0));
    let resp = ui.interact(main_rect, ui.scope_id().with(id), egui::Sense::click_and_drag());
    if resp.double_clicked() {
        if *value != def {
            *value = def;
            changed = true;
        }
    } else if resp.clicked() || resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let f = ((pos.x - main_rect.left()) / main_rect.width()).clamp(0.0, 1.0);
            let nv = min + f * span;
            if nv != *value {
                *value = nv;
                changed = true;
            }
        }
    }
    if resp.hovered() && ui.ctx().input(|i| i.modifiers.ctrl) {
        let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.001 {
            let dir = if scroll_y < 0.0 { 1.0 } else { -1.0 };
            let nv = (*value + dir * span * 0.02).clamp(min, max);
            if nv != *value {
                *value = nv;
                changed = true;
            }
            ui.ctx().input_mut(|i| { i.smooth_scroll_delta = egui::Vec2::ZERO; i.events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. })); });
        }
    }
    let lp = ui.painter();
    lp.with_clip_rect(main_rect).text(egui::pos2(main_left + 2.0, cy), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), C_WHITE);
    lp.text(egui::pos2(rect.right() - 12.0, cy), egui::Align2::RIGHT_CENTER, format!("{value:+.1} дБ"), egui::FontId::monospace(12.0), C_WHITE);
    if resp.hovered() { resp.on_hover_text(format!("{label}: {value:+.1} дБ · тянется мышью · Ctrl+колесо · двойной клик — сброс")); }
    (changed, left_clicked)
}

fn clipped_cell<R>(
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

fn device_combo(ui: &mut egui::Ui, salt: &str, current: &mut Option<String>, devices: &[String], fallback: &str, prefix: &str, width: f32) -> bool {
    let mut changed = false;
    let full = current.clone().unwrap_or_else(|| String::from(fallback));
    let full = full.replace(['\r', '\n'], " ");
    let combo_w = width.min(300.0).max(1.0);
    ui.spacing_mut().combo_width = combo_w;
    let name_chars = (((combo_w - 22.0) / 6.0) as usize).clamp(3, 48);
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

fn myinst_url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn myinst_fetch(url: &str) -> Result<String, String> {
    ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MicGovorik")
        .set("Accept-Language", "en-US,en;q=0.8")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("Ошибка сети: {e}"))?
        .into_string()
        .map_err(|e| format!("Ошибка чтения ответа: {e}"))
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">")
}

fn parse_myinstants(html: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = html[pos..].find("play('/media/sounds/") {
        let start = pos + rel + "play('/media/sounds/".len();
        let Some(end_rel) = html[start..].find('\u{27}') else {
            break;
        };
        let path = &html[start..start + end_rel];
        pos = start + end_rel + 1;
        if !path.ends_with(".mp3") {
            continue;
        }
        let url = format!("https://myinstants.com/media/sounds/{path}");
        let mut name = String::new();
        if let Some(li_rel) = html[pos..].find("instant-link") {
            let li = pos + li_rel;
            if let Some(gt_rel) = html[li..].find('>') {
                let text_start = li + gt_rel + 1;
                if let Some(lt) = html[text_start..].find('<') {
                    name = html[text_start..text_start + lt].trim().to_string();
                }
            }
        }
        if name.is_empty() {
            name = path.trim_end_matches(".mp3").replace('-', " ");
        }
        let name = decode_html_entities(&name);
        if !out.iter().any(|(_, u)| u == &url) {
            out.push((name, url));
        }
        if out.len() >= 30 {
            break;
        }
    }
    if out.is_empty() {
        let mut pos2 = 0usize;
        while let Some(rel) = html[pos2..].find("data-url=\"") {
            let start = pos2 + rel + "data-url=\"".len();
            let Some(end_rel) = html[start..].find('"') else {
                break;
            };
            let url = &html[start..start + end_rel];
            pos2 = start + end_rel + 1;
            if !url.contains(".mp3") {
                continue;
            }
            let mut name = String::new();
            if let Some(bi) = html[..start].rfind("instant-link__title\">") {
                let ns = bi + "instant-link__title\">".len();
                if let Some(ne) = html[ns..].find('<') {
                    name = html[ns..ns + ne].trim().to_string();
                }
            }
            if name.is_empty() {
                name = url.rsplit('/').next().unwrap_or("sound").trim_end_matches(".mp3").to_string();
            }
            let name = decode_html_entities(&name);
            if !out.iter().any(|(_, u)| u == url) {
                out.push((name, url.to_string()));
            }
            if out.len() >= 30 {
                break;
            }
        }
    }
    out
}

fn myinst_download(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let resp = ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MicGovorik")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| format!("Ошибка сети: {e}"))?;
    let mut bytes: Vec<u8> = Vec::new();
    resp.into_reader().take((limit + 1) as u64).read_to_end(&mut bytes).map_err(|e| format!("Ошибка загрузки: {e}"))?;
    if bytes.len() > limit {
        return Err(String::from("Файл слишком большой"));
    }
    Ok(bytes)
}

fn sounds_dir_path() -> std::path::PathBuf {
    crate::state::sounds_dir_path()
}


fn line_icon(painter: &egui::Painter, center: egui::Pos2, kind: u8, col: egui::Color32) {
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


impl VoiceApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_visuals(&cc.egui_ctx);
        {
            let ctx2 = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                if let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:18741") {
                    for stream in listener.incoming() {
                        match stream {
                            Ok(_s) => {
                                SHOW_WINDOW_FLAG.store(true, Ordering::Relaxed);
                                ctx2.request_repaint();
                            }
                            Err(_) => break,
                        }
                    }
                }
            });
        }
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
        if config.soundpad_pads.iter().all(|p| p.path.is_none()) {
            let legacy_path = config_path().with_file_name("soundpad.json");
            if let Ok(text) = std::fs::read_to_string(&legacy_path) {
                if let Ok(legacy) = serde_json::from_str::<SoundpadConfig>(&text) {
                    let legacy = legacy.sanitized();
                    if legacy.pads.iter().any(|p| p.path.is_some()) {
                        config.soundpad_pads = legacy.pads;
                        config.soundpad_master_gain_db = legacy.master_gain_db;
                        config.soundpad_pad_monitor = legacy.pad_monitor;
                        config.soundpad_stop_hotkey = legacy.stop_hotkey;
                        let _ = save_config(&config);
                    }
                }
            }
        }
        let shared = Arc::new(SharedParams::new(&config));
        let meters = Arc::new(Meters::new());
        let mut engine = AudioEngine::new(shared.clone(), meters.clone());
        let soundpad = PadControl::with_config(
            Some(cc.egui_ctx.clone()),
            SoundpadConfig {
                pads: config.soundpad_pads.clone(),
                master_gain_db: config.soundpad_master_gain_db,
                pad_monitor: config.soundpad_pad_monitor,
                stop_hotkey: config.soundpad_stop_hotkey.clone(),
            },
            true,
        );
        let _ = soundpad.register_preset_hotkeys(&config.preset_hotkeys);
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
        crate::tray::capture_main_hwnd();
        let tray_command = Arc::new(AtomicU8::new(0));
        let tray = TrayController::new(cc.egui_ctx.clone(), tray_command.clone());
        let snap0 = soundpad.pad_snapshot(0);
        let sp_name0 = snap0.name.clone();
        let sp_icon0 = snap0.icon.clone();
        let saved_config = config.clone();
        let prev_config = config.clone();
        let bg_texture = make_bg_texture(&cc.egui_ctx);
        let grain_texture = make_grain_texture(&cc.egui_ctx);
        let probe_auto = std::env::args().any(|a| a == "--probe");
        let start_hidden = std::env::args().any(|a| a == "--tray") || config.start_in_tray;
        let rack_open0 = config.rack_open;
        let window_pos0 = config.window_pos;
        let autostart_tray0 = autostart_in_tray_enabled();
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
            preset_sel: None,
            preset_tab: PresetCategory::Voice,
            preset_capture: None,
            preset_ctx: None,
            preset_ctx_pos: egui::Pos2::ZERO,
            fft: FftAnalyzer::new(),
            fft_in: FftAnalyzer::new(),
            tray,
            tray_command,
            tray_hidden: start_hidden,
            exit_requested: false,
            last_tray_mode: 0,
            last_tray_bypass: false,
            vu_in_peak: -60.0,
            vu_out_peak: -60.0,
            vu_in_peak_timer: 0.0,
            vu_out_peak_timer: 0.0,
            bg_texture: Some(bg_texture),
            grain_texture: Some(grain_texture),
            aurora_warm: 0.0,
            aurora_phase: 0.0,
            rack_open: rack_open0,
            sp_ctx_pad: None,
            sp_ctx_pos: egui::Pos2::ZERO,
            calib_prev_status: 0,
            calib_error_text: String::new(),
            calib_info_text: String::new(),
            probe_auto,
            probe_auto_started: false,
            myinst_open: false,
            myinst_query: String::new(),
            myinst_results: Vec::new(),
            myinst_loading: false,
            myinst_preview_url: None,
            myinst_preview_until: None,
            myinst_status: String::new(),
            myinst_rx: None,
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
            last_poll: None,
            sp_featured: None,
            sp_prev_active: [false; PAD_COUNT],
            exit_deadline: None,
            last_window_pos: window_pos0,
            window_pos_at: None,
            autostart_tray: autostart_tray0,
            sp_pad_rects: [None; PAD_COUNT],
        }
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.instant_save = true;
    }

    fn queue_save(&mut self) {
        let cfg = self.config.clone();
        if self.save_tx.send(cfg).is_ok() {
            self.saved_config = self.config.clone();
            self.last_send = Instant::now();
        }
    }

    fn eq_macro(&mut self, which: u8) {
        let gains = match which {
            0 => [0.0, 0.0, 0.0, 0.0, 0.0],
            1 => [3.0, -4.0, 2.0, 4.0, -3.0],
            2 => [-3.0, -6.0, 0.0, 2.0, 0.0],
            _ => [-1.0, -3.0, 2.0, 5.0, 3.0],
        };
        self.config.low_shelf_gain_db = gains[0];
        self.config.lowmid_gain_db = gains[1];
        self.config.mid_gain_db = gains[2];
        self.config.presence_gain_db = gains[3];
        self.config.high_shelf_gain_db = gains[4];
        if which != 0 {
            self.config.low_shelf_enabled = true;
            self.config.lowmid_enabled = true;
            self.config.mid_enabled = true;
            self.config.presence_enabled = true;
            self.config.high_shelf_enabled = true;
        }
        self.dirty = true;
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
        let mut exp = cfg.clone();
        if self.config.mic_profile.calibrated && self.config.mic_profile.lock_to_presets {
            let p = &self.config.mic_profile;
            exp.input_gain_db = p.input_gain_db;
            exp.gate_threshold_db = p.gate_open_db;
            exp.noise_mix = p.rnnoise_mix;
            exp.hp_freq = exp.hp_freq.clamp(40.0, 160.0).max(p.high_pass_hz);
        }
        let cfg = &exp;
        let c = &self.config;
        !cfg.monitor_enabled && c.bypass == cfg.bypass && (c.input_gain_db - cfg.input_gain_db.clamp(-24.0, 36.0)).abs() <= 0.05 && c.noise_enabled == cfg.noise_enabled &&
            (c.noise_mix - cfg.noise_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.hp_enabled == cfg.hp_enabled && (c.hp_freq - cfg.hp_freq.clamp(40.0, 160.0)).abs() <= 0.05 &&
            c.agc_enabled == cfg.agc_enabled && (c.agc_target_db - cfg.agc_target_db.clamp(-24.0, -6.0)).abs() <= 0.05 && c.low_shelf_enabled == cfg.low_shelf_enabled &&
            (c.low_shelf_gain_db - cfg.low_shelf_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && c.mid_enabled == cfg.mid_enabled &&
            (c.mid_freq - cfg.mid_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.mid_gain_db - cfg.mid_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 &&
            (c.mid_q - cfg.mid_q.clamp(0.15, 12.0)).abs() <= 0.05 && c.high_shelf_enabled == cfg.high_shelf_enabled &&
            (c.high_shelf_gain_db - cfg.high_shelf_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && c.gate_enabled == cfg.gate_enabled &&
            (c.gate_threshold_db - cfg.gate_threshold_db.clamp(-70.0, -10.0)).abs() <= 0.05 && (c.gate_attack_ms - cfg.gate_attack_ms.clamp(0.1, 100.0)).abs() <= 0.05 &&
            (c.gate_release_ms - cfg.gate_release_ms.clamp(10.0, 1000.0)).abs() <= 0.05 && c.comp_enabled == cfg.comp_enabled &&
            (c.comp_threshold_db - cfg.comp_threshold_db.clamp(-36.0, 0.0)).abs() <= 0.05 && (c.comp_ratio - cfg.comp_ratio.clamp(1.0, 20.0)).abs() <= 0.05 &&
            (c.comp_attack_ms - cfg.comp_attack_ms.clamp(0.1, 100.0)).abs() <= 0.05 && (c.comp_release_ms - cfg.comp_release_ms.clamp(10.0, 1000.0)).abs() <= 0.05 &&
            (c.comp_makeup_db - cfg.comp_makeup_db.clamp(0.0, 24.0)).abs() <= 0.05 && c.pitch_enabled == cfg.pitch_enabled &&
            (c.pitch_semitones - cfg.pitch_semitones.clamp(-12.0, 12.0)).abs() <= 0.05 && (c.pitch_mix - cfg.pitch_mix.clamp(0.0, 1.0)).abs() <= 0.01 &&
            c.saturation_enabled == cfg.saturation_enabled && (c.saturation_drive - cfg.saturation_drive.clamp(0.0, 1.0)).abs() <= 0.01 &&
            (c.saturation_mix - cfg.saturation_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.radio_enabled == cfg.radio_enabled && (c.radio_drive - cfg.radio_drive.clamp(0.0, 1.0)).abs() <= 0.01 &&
            (c.radio_mix - cfg.radio_mix.clamp(0.0, 1.0)).abs() <= 0.01 && c.radio_noise == cfg.radio_noise && c.radio_roger == cfg.radio_roger && c.reverb_enabled == cfg.reverb_enabled &&
            (c.reverb_room_size - cfg.reverb_room_size.clamp(0.0, 1.0)).abs() <= 0.01 && (c.reverb_damping - cfg.reverb_damping.clamp(0.0, 1.0)).abs() <= 0.01 &&
            (c.reverb_mix - cfg.reverb_mix.clamp(0.0, 1.0)).abs() <= 0.01 && (c.output_gain_db - cfg.output_gain_db.clamp(-30.0, 12.0)).abs() <= 0.05 &&
            (c.monitor_gain_db - cfg.monitor_gain_db.clamp(-30.0, 12.0)).abs() <= 0.05 && c.voice_muted == cfg.voice_muted && c.pad_muted == cfg.pad_muted && c.lowmid_enabled == cfg.lowmid_enabled && c.presence_enabled == cfg.presence_enabled && (c.lowmid_freq - cfg.lowmid_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.lowmid_gain_db - cfg.lowmid_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && (c.lowmid_q - cfg.lowmid_q.clamp(0.15, 12.0)).abs() <= 0.05 && (c.presence_freq - cfg.presence_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.presence_gain_db - cfg.presence_gain_db.clamp(-18.0, 18.0)).abs() <= 0.05 && (c.presence_q - cfg.presence_q.clamp(0.15, 12.0)).abs() <= 0.05 && (c.low_shelf_freq - cfg.low_shelf_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.low_shelf_s - cfg.low_shelf_s.clamp(0.1, 1.0)).abs() <= 0.05 && (c.high_shelf_freq - cfg.high_shelf_freq.clamp(20.0, 20_000.0)).abs() <= 0.05 && (c.high_shelf_s - cfg.high_shelf_s.clamp(0.1, 1.0)).abs() <= 0.05
    }

    fn active_preset_name(&self) -> Option<String> {
        if let Some((is_factory, idx)) = self.preset_sel {
            let found = if is_factory {
                self.factory.get(idx).map(|(n, c, _)| (*n, c))
            } else {
                self.user_presets.get(idx).map(|p| (p.name.as_str(), &p.config))
            };
            if let Some((name, cfg)) = found {
                if self.preset_match(cfg) {
                    return Some(name.to_string());
                }
            }
        }
        for (name, cfg, _) in &self.factory {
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


    fn find_preset_by_name(&self, name: &str) -> Option<(String, bool, usize, Config, PresetCategory)> {
        for (i, (n, cfg, cat)) in self.factory.iter().enumerate() {
            if *n == name {
                return Some((String::from(*n), true, i, cfg.clone(), *cat));
            }
        }
        for (i, p) in self.user_presets.iter().enumerate() {
            if p.name == name {
                return Some((p.name.clone(), false, i, p.config.clone(), p.category));
            }
        }
        None
    }

    fn preset_category_of(&self, is_factory: bool, idx: usize) -> Option<PresetCategory> {
        if is_factory {
            self.factory.get(idx).map(|(_, _, cat)| *cat)
        } else {
            self.user_presets.get(idx).map(|p| p.category)
        }
    }

    fn sync_preset_hotkeys(&mut self) {
        if let Err(e) = self.soundpad.register_preset_hotkeys(&self.config.preset_hotkeys) {
            self.preset_message = e;
            self.preset_msg_at = Instant::now();
        }
    }

    fn apply_default_voice_preset(&mut self) {
        let base_name = self.config.default_voice_preset.clone().unwrap_or_else(|| String::from("Ровный"));
        let found = self.find_preset_by_name(&base_name).or_else(|| self.find_preset_by_name("Ровный"));
        if let Some((name, is_factory, idx, cfg, _category)) = found {
            self.apply_preset(&cfg, &name);
            self.preset_sel = Some((is_factory, idx));
        }
    }

    fn activate_preset(&mut self, is_factory: bool, idx: usize, cfg: &Config, name: &str, category: PresetCategory) {
        let is_active = self.preset_sel == Some((is_factory, idx)) || self.preset_match(cfg);
        if category == PresetCategory::Fun && is_active {
            self.apply_default_voice_preset();
            return;
        }
        self.apply_preset(cfg, name);
        self.preset_sel = Some((is_factory, idx));
        if category == PresetCategory::Voice {
            self.config.default_voice_preset = Some(name.to_string());
            self.touch();
        }
    }

    fn activate_preset_by_name(&mut self, name: &str) {
        if let Some((preset_name, is_factory, idx, cfg, category)) = self.find_preset_by_name(name) {
            self.activate_preset(is_factory, idx, &cfg, &preset_name, category);
        }
    }

    fn apply_preset(&mut self, cfg: &Config, name: &str) {
        let input_device = self.config.input_device.take();
        let output_device = self.config.output_device.take();
        let monitor_device = self.config.monitor_device.take();
        let monitor_enabled = self.config.monitor_enabled;
        let mic_profile = self.config.mic_profile.clone();
        let saved_window_pos = self.config.window_pos;
        let saved_rack_open = self.config.rack_open;
        let saved_start_in_tray = self.config.start_in_tray;
        let saved_default_voice = self.config.default_voice_preset.clone();
        let saved_preset_hotkeys = self.config.preset_hotkeys.clone();
        self.config = cfg.clone().sanitized();
        self.config.input_device = input_device;
        self.config.output_device = output_device;
        self.config.monitor_device = monitor_device;
        self.config.monitor_enabled = monitor_enabled;
        self.config.mic_profile = mic_profile.clone();
        self.config.window_pos = saved_window_pos;
        self.config.rack_open = saved_rack_open;
        self.config.start_in_tray = saved_start_in_tray;
        self.config.default_voice_preset = saved_default_voice;
        self.config.preset_hotkeys = saved_preset_hotkeys;
        self.sync_soundpad_to_config();
        if mic_profile.calibrated && mic_profile.lock_to_presets {
            self.config.input_gain_db = mic_profile.input_gain_db.clamp(-24.0, 36.0);
            self.config.gate_threshold_db = mic_profile.gate_open_db.clamp(-70.0, -10.0);
            self.config.noise_mix = mic_profile.rnnoise_mix.clamp(0.0, 1.0);
            self.config.hp_freq = self.config.hp_freq.max(mic_profile.high_pass_hz.clamp(20.0, 500.0));
            self.config.denoiser = mic_profile.denoiser;
        }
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
        cfg.mic_profile = MicProfile::default();
        cfg.window_pos = None;
        cfg.rack_open = false;
        cfg.start_in_tray = false;
        cfg.preset_hotkeys.clear();
        cfg.soundpad_pads = (0..PAD_COUNT).map(crate::soundpad::default_pad).collect();
        cfg.soundpad_master_gain_db = 0.0;
        cfg.soundpad_pad_monitor = false;
        cfg.soundpad_stop_hotkey = None;
        cfg.default_voice_preset = None;
        let mut message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{0441}\u{043E}\u{0445}\u{0440}\u{0430}\u{043D}\u{0451}\u{043D}: {name}");
        if let Some(existing) = self.user_presets.iter_mut().find(|p| p.name == name) {
            existing.config = cfg;
            existing.category = self.preset_tab;
            message = format!("\u{041F}\u{0440}\u{0435}\u{0441}\u{0435}\u{0442} \u{043E}\u{0431}\u{043D}\u{043E}\u{0432}\u{043B}\u{0451}\u{043D}: {name}");
        } else {
            self.user_presets.push(UserPreset { name: name.clone(), config: cfg, category: self.preset_tab });
        }
        let _ = save_user_presets(&self.user_presets);
        self.preset_message = message;
        self.preset_msg_at = Instant::now();
        self.preset_name.clear();
        self.dirty = true;
    }


    fn poll(&mut self, focused: bool) {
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

    fn update_featured(&mut self) {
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
                tray.set_mode();
            }
        }
    }

    fn sync_soundpad_to_config(&mut self) {
        let snap = self.soundpad.config_snapshot();
        self.config.soundpad_pads = snap.pads;
        self.config.soundpad_master_gain_db = snap.master_gain_db;
        self.config.soundpad_pad_monitor = snap.pad_monitor;
        self.config.soundpad_stop_hotkey = snap.stop_hotkey;
    }

    fn persist_now(&mut self) {
        self.sync_soundpad_to_config();
        let _ = save_config(&self.config);
        let _ = self.save_tx.send(self.config.clone());
        self.saved_config = self.config.clone();
        self.prev_config = self.config.clone();
        self.dirty = false;
        self.instant_save = false;
        self.last_save = Instant::now();
    }

    fn capture_window_pos(&mut self, ctx: &egui::Context) {
        if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
            let p = [rect.min.x, rect.min.y];
            if p[0].is_finite() && p[1].is_finite() {
                self.config.window_pos = Some(p);
                self.last_window_pos = Some(p);
            }
        }
        self.config.rack_open = self.rack_open;
    }

    fn track_window_pos(&mut self, ctx: &egui::Context) {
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

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.capture_window_pos(ctx);
        self.persist_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        self.tray_hidden = true;
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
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

    fn poll_tray(&mut self, ctx: &egui::Context) {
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
        let rect = ui.available_rect_before_wrap();
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(16, 17, 21));
        if let Some(tex) = &self.bg_texture {
            let energy = ((self.vu_in_db + 55.0) / 35.0).clamp(0.0, 1.0);
            let warm = self.aurora_warm.clamp(0.0, 1.0);
            let phase = self.aurora_phase as f32;
            let cyan = egui::Color32::from_rgb(94, 158, 255);
            let coral = egui::Color32::from_rgb(255, 107, 74);
            let voice_col = mixc(cyan, coral, warm);
            let max_dim = rect.width().max(rect.height());
            let spots: [(egui::Pos2, f32, egui::Color32, f32); 5] = [
                (egui::pos2(rect.left() + rect.width() * (0.32 + 0.05 * (phase * 0.9).sin()), rect.top() + rect.height() * (0.40 + 0.04 * (phase * 0.7 + 1.3).cos())), (0.34 + 0.13 * energy) * max_dim, voice_col, 0.34 + 0.30 * energy),
                (egui::pos2(rect.left() + rect.width() * (0.86 + 0.04 * (phase * 0.5 + 2.0).sin()), rect.top() + rect.height() * 0.06), 0.44 * max_dim, egui::Color32::from_rgb(99, 102, 241), 0.36),
                (egui::pos2(rect.left() + rect.width() * 0.94, rect.top() + rect.height() * (0.88 + 0.03 * (phase * 0.6).cos())), 0.36 * max_dim, coral, 0.10 + 0.42 * warm),
                (egui::pos2(rect.left() + rect.width() * 0.04, rect.top() + rect.height() * (0.92 + 0.03 * (phase * 0.8 + 0.7).sin())), 0.40 * max_dim, egui::Color32::from_rgb(139, 92, 246), 0.26),
                (egui::pos2(rect.left() + rect.width() * (0.68 + 0.05 * (phase * 0.4 + 4.0).cos()), rect.top() + rect.height() * 0.62), 0.30 * max_dim, egui::Color32::from_rgb(45, 212, 191), 0.18),
            ];
            let mut mesh = egui::epaint::Mesh { vertices: Vec::with_capacity(20), indices: Vec::with_capacity(30), ..Default::default() };
            for (center, radius, col, alpha) in spots {
                let base = mesh.vertices.len() as u32;
                let tint = egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), (alpha.clamp(0.0, 1.0) * 255.0) as u8);
                let corners = [
                    (egui::pos2(center.x - radius, center.y - radius), egui::Pos2::ZERO),
                    (egui::pos2(center.x + radius, center.y - radius), egui::pos2(1.0, 0.0)),
                    (egui::pos2(center.x + radius, center.y + radius), egui::pos2(1.0, 1.0)),
                    (egui::pos2(center.x - radius, center.y + radius), egui::pos2(0.0, 1.0)),
                ];
                for (pos, uv) in corners {
                    mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: tint });
                }
                mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
            mesh.texture_id = tex.id();
            painter.add(egui::Shape::Mesh(mesh.into()));
        }
        if let Some(grain) = &self.grain_texture {
            let ts = 128.0f32;
            let mut ty = rect.top();
            while ty < rect.bottom() {
                let mut tx = rect.left();
                while tx < rect.right() {
                    let tile = egui::Rect::from_min_size(egui::pos2(tx, ty), egui::vec2(ts.min(rect.right() - tx), ts.min(rect.bottom() - ty)));
                    painter.image(grain.id(), tile, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(tile.width() / ts, tile.height() / ts)), egui::Color32::WHITE);
                    tx += ts;
                }
                ty += ts;
            }
        }
    }

    fn header_bar(&mut self, ui: &mut egui::Ui) {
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
        let gap = 4.0 * scale;
        let button_widths = [34.0 * scale, 44.0 * scale, 46.0 * scale, 76.0 * scale];
        let buttons_total: f32 = button_widths.iter().sum();
        let selector_width = ((width - buttons_total - 5.0 * gap) * 0.5).max(0.0);
        let mut dev_changed = false;
        let mut mon_clicked = false;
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
        let rack_btn_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[1], row_h));
        x += button_widths[1] + gap;
        let tray_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[2], row_h));
        x += button_widths[2] + gap;
        let close_rect = egui::Rect::from_min_size(egui::pos2(x, top_y), egui::vec2(button_widths[3], row_h));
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
            if device_combo(child, "hdr_out_dev", &mut self.config.output_device, &self.output_devices, "VB-CABLE", "Выход: ", selector_width) {
                dev_changed = true;
            }
        });
        if clipped_cell(ui, phones_rect, "header_headphones", |child| {
            let (rect, resp) = child.allocate_exact_size(phones_rect.size(), egui::Sense::click());
            let painter = child.painter();
            let fill = if mon_now {
                rgba(94, 158, 255, 46)
            } else if resp.hovered() {
                rgba(255, 255, 255, 26)
            } else {
                rgba(255, 255, 255, 13)
            };
            painter.rect_filled(rect, 8.0, fill);
            let stroke_col = if mon_now { egui::Color32::from_rgb(94, 158, 255) } else { rgba(255, 255, 255, 30) };
            painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
            let icon_col = if mon_now { egui::Color32::from_rgb(168, 203, 255) } else { C_SOFT };
            line_icon(&painter, rect.center(), 0, icon_col);
            resp.clone().on_hover_text("Прослушка в наушниках");
            resp.clicked()
        }) {
            mon_clicked = true;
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
            self.needs_restart = true;
            self.touch();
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
            let sz = if self.rack_open { egui::vec2(920.0, 620.0) } else { egui::vec2(460.0, 580.0) };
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
        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }
}

impl VoiceApp {
    fn desk_page(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        col.spacing_mut().item_spacing.y = 0.0;
        let ui = &mut col;
        let hero_h = (rect.height() * 0.18).clamp(88.0, 132.0);
        let (hero, _hero_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), hero_h), egui::Sense::hover());
        {
            let (_body, _ch) = begin_card(ui, hero, "Спектр", C_CYAN, true, None, None);
        }
        let hero_body = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(hero.left() + 12.0, hero.top() + 38.0), egui::pos2(hero.right() - 12.0, hero.bottom() - 12.0))).layout(egui::Layout::top_down(egui::Align::Min)));
        if self.gr_display_db < -0.4 {
            let bp = ui.painter();
            let brect = egui::Rect::from_min_size(egui::pos2(hero.right() - 104.0, hero.top() + 12.0), egui::vec2(92.0, 20.0));
            bp.rect_filled(brect, 10.0, rgba(255, 107, 74, 52));
            bp.text(brect.center(), egui::Align2::CENTER_CENTER, format!("GR {:.1} dB", self.gr_display_db), egui::FontId::monospace(10.5), egui::Color32::from_rgb(255, 176, 120));
        }
        let dim = if self.config.gate_enabled && !self.gate_lamp && self.vad_level < 0.3 { 0.45 } else { 1.0 };
        draw_silk_spectrum(hero_body.painter(), hero_body.max_rect(), &self.fft.levels, &self.fft_in.levels, dim, self.gr_display_db, 1.0);
        ui.add_space(12.0);
        {
            let (lrect, _lrect_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 24.0), egui::Sense::hover());
            ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "ПРЕСЕТЫ", egui::FontId::proportional(10.5), C_MUTED);
            let tab_w = 58.0;
            let tab_x = lrect.left() + 56.0;
            for (tab, tab_name) in [(PresetCategory::Voice, "Голос"), (PresetCategory::Fun, "Рофл")] {
                let tab_offset = if tab == PresetCategory::Voice { 0.0 } else { tab_w + 6.0 };
                let trect = egui::Rect::from_min_size(egui::pos2(tab_x + tab_offset, lrect.top() + 1.0), egui::vec2(tab_w, 22.0));
                let tresp = ui.interact(trect, ui.scope_id().with(("preset_tab", tab_name)), egui::Sense::click());
                let tp = ui.painter();
                let is_on = self.preset_tab == tab;
                let tab_fill = if is_on {
                    rgba(94, 158, 255, 46)
                } else if tresp.hovered() {
                    rgba(255, 255, 255, 28)
                } else {
                    rgba(255, 255, 255, 14)
                };
                tp.rect_filled(trect, 7.0, tab_fill);
                if is_on {
                    tp.rect_stroke(trect, 7.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(94, 158, 255)), egui::StrokeKind::Inside);
                }
                tp.text(trect.center(), egui::Align2::CENTER_CENTER, tab_name, egui::FontId::proportional(11.0), if is_on { egui::Color32::from_rgb(168, 203, 255) } else { C_WHITE });
                if tresp.clicked() {
                    self.preset_tab = tab;
                }
            }
            let fresh = !self.preset_message.is_empty() && self.preset_msg_at.elapsed() < Duration::from_secs(6);
            if fresh {
                ui.painter().with_clip_rect(lrect).text(lrect.right_center(), egui::Align2::RIGHT_CENTER, truncate_chars(&self.preset_message, 34), egui::FontId::proportional(10.5), C_MUTED);
            } else {
                self.preset_message.clear();
                if let Some(active_name) = self.active_preset_name() {
                    ui.painter().with_clip_rect(lrect).text(lrect.right_center(), egui::Align2::RIGHT_CENTER, truncate_chars(&active_name, 30), egui::FontId::proportional(10.5), C_MUTED);
                }
            }
        }
        ui.add_space(6.0);
        let mut pending_f: Option<usize> = None;
        let mut pending_u: Option<usize> = None;
        let mut pending_ctx: Option<(bool, usize, egui::Pos2)> = None;
        let mut plus_clicked = false;
        let mut plus_rect: Option<egui::Rect> = None;
        {
            let active_fun = match self.preset_sel {
                Some((f, i)) => self.preset_category_of(f, i) == Some(PresetCategory::Fun),
                None => match self.active_preset_name() {
                    Some(n) => self.find_preset_by_name(&n).map(|(_, _, _, _, c)| c) == Some(PresetCategory::Fun),
                    None => false,
                },
            };
            let mut items: Vec<(std::borrow::Cow<'static, str>, bool, usize, f32, bool)> = Vec::new();
            for (i, (name, cfg, cat)) in self.factory.iter().enumerate() {
                if *cat != self.preset_tab {
                    continue;
                }
                let mut label = truncate_chars(name, 14);
                if let Some(hk) = self.config.preset_hotkeys.get(*name) {
                    let key_name = hk.rsplit('+').next().unwrap_or(hk).to_uppercase();
                    label = format!("{label} · {key_name}");
                }
                if *cat == PresetCategory::Voice && active_fun && self.config.default_voice_preset.as_deref() == Some(*name) {
                    label = format!("{label} •");
                }
                let cw = ((label.chars().count() as f32) * 6.4 + 14.0).clamp(44.0, 150.0);
                items.push((std::borrow::Cow::Owned(label), true, i, cw, self.preset_sel == Some((true, i)) || (self.preset_sel.is_none() && self.preset_match(cfg))));
            }
            for (i, p) in self.user_presets.iter().enumerate() {
                if p.category != self.preset_tab {
                    continue;
                }
                let mut label = truncate_chars(&p.name, 16);
                if let Some(hk) = self.config.preset_hotkeys.get(&p.name) {
                    let key_name = hk.rsplit('+').next().unwrap_or(hk).to_uppercase();
                    label = format!("{label} · {key_name}");
                }
                if p.category == PresetCategory::Voice && active_fun && self.config.default_voice_preset.as_deref() == Some(p.name.as_str()) {
                    label = format!("{label} •");
                }
                let cw = ((label.chars().count() as f32) * 6.4 + 14.0).clamp(44.0, 150.0);
                items.push((std::borrow::Cow::Owned(label), false, i, cw, self.preset_sel == Some((false, i)) || (self.preset_sel.is_none() && self.preset_match(&p.config))));
            }
            ui.spacing_mut().button_padding.x = 7.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                ui.spacing_mut().button_padding.x = 7.0;
                for (label, is_factory, idx, cw, active) in &items {
                    let (crect, cresp) = ui.allocate_exact_size(egui::vec2(*cw, 26.0), egui::Sense::click());
                    let cp = ui.painter();
                    let fill = if *active {
                        rgba(94, 158, 255, 46)
                    } else if cresp.hovered() {
                        rgba(255, 255, 255, 28)
                    } else {
                        rgba(255, 255, 255, 18)
                    };
                    cp.rect_filled(crect, 8.0, fill);
                    if *active {
                        cp.rect_stroke(crect, 8.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(94, 158, 255)), egui::StrokeKind::Inside);
                    }
                    cp.with_clip_rect(crect.shrink(4.0)).text(crect.center(), egui::Align2::CENTER_CENTER, &**label, egui::FontId::proportional(11.5), if *active { egui::Color32::from_rgb(168, 203, 255) } else { C_WHITE });
                    if cresp.hovered() { cresp.clone().on_hover_text(&**label); }
                    if cresp.clicked() {
                        if *is_factory {
                            pending_f = Some(*idx);
                        } else {
                            pending_u = Some(*idx);
                        }
                    }
                    if cresp.secondary_clicked() {
                        pending_ctx = Some((*is_factory, *idx, egui::pos2(crect.left(), crect.bottom() + 4.0)));
                    }
                }
                let (prect, presp) = ui.allocate_exact_size(egui::vec2(38.0, 26.0), egui::Sense::click());
                let pp = ui.painter();
                pp.rect_filled(prect, 8.0, if presp.hovered() { rgba(255, 255, 255, 28) } else { rgba(255, 255, 255, 18) });
                pp.text(prect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(14.0), C_WHITE);
                if presp.hovered() { presp.clone().on_hover_text("Сохранить текущий набор как пользовательский пресет"); }
                if presp.clicked() {
                    plus_clicked = true;
                }
                plus_rect = Some(prect);
            });
        }
        if let Some(i) = pending_f {
            if let Some((name, cfg, cat)) = self.factory.get(i).cloned() {
                self.activate_preset(true, i, &cfg, name, cat);
            }
        }
        if let Some(i) = pending_u {
            if let Some(p) = self.user_presets.get(i).cloned() {
                self.activate_preset(false, i, &p.config, &p.name.clone(), p.category);
            }
        }
        if let Some((ctx_factory, ctx_idx, ctx_pos)) = pending_ctx {
            self.preset_ctx = Some((ctx_factory, ctx_idx));
            self.preset_ctx_pos = ctx_pos;
        }
        if plus_clicked {
            self.preset_add_open = !self.preset_add_open;
        }
        if let Some((ctx_factory, ctx_idx)) = self.preset_ctx {
            let ctx_info = if ctx_factory {
                self.factory.get(ctx_idx).map(|(n, _, c)| (String::from(*n), *c))
            } else {
                self.user_presets.get(ctx_idx).map(|p| (p.name.clone(), p.category))
            };
            if let Some((ctx_name, ctx_cat)) = ctx_info {
                if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) && self.preset_capture.is_none() {
                    self.preset_ctx = None;
                } else {
                    let mut assign_req = false;
                    let mut clear_req = false;
                    let mut base_req = false;
                    let mut close_req = false;
                    let capturing = self.preset_capture.as_deref() == Some(ctx_name.as_str());
                    egui::Area::new(egui::Id::NULL.with("preset_ctx_menu"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(self.preset_ctx_pos)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::new()
                                .fill(rgba(24, 24, 28, 250))
                                .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 20)))
                                .corner_radius(12.0)
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(196.0);
                                    ui.label(egui::RichText::new(&ctx_name).size(12.0).strong().color(C_WHITE));
                                    ui.add_space(8.0);
                                    if capturing {
                                        ui.label(egui::RichText::new("Нажмите комбинацию (Esc — отмена)…").size(11.0).color(C_AMBER));
                                    } else {
                                        if glass_btn(ui, "Назначить хоткей", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                            assign_req = true;
                                        }
                                        ui.add_space(6.0);
                                        if glass_btn(ui, "Сбросить хоткей", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                            clear_req = true;
                                        }
                                        if ctx_cat == PresetCategory::Voice {
                                            ui.add_space(6.0);
                                            if glass_btn(ui, "Сделать базовым", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                                base_req = true;
                                            }
                                        }
                                    }
                                    ui.add_space(8.0);
                                    if glass_btn(ui, "Закрыть", egui::vec2(196.0, 26.0), 0, true).clicked() {
                                        close_req = true;
                                    }
                                });
                        });
                    if assign_req {
                        self.preset_capture = Some(ctx_name.clone());
                    }
                    if clear_req {
                        self.config.preset_hotkeys.remove(&ctx_name);
                        self.sync_preset_hotkeys();
                        self.touch();
                        self.preset_ctx = None;
                    }
                    if base_req {
                        self.config.default_voice_preset = Some(ctx_name.clone());
                        self.touch();
                        self.preset_ctx = None;
                    }
                    if close_req {
                        self.preset_ctx = None;
                    }
                }
            } else {
                self.preset_ctx = None;
            }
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
                            .fill(rgba(24, 24, 28, 250))
                            .stroke(egui::Stroke::new(1.0, rgba(255, 255, 255, 20)))
                            .corner_radius(14.0)
                            .inner_margin(egui::Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(232.0);
                                ui.label(egui::RichText::new("Новый пресет").size(13.0).strong().color(C_WHITE));
                                ui.add_space(8.0);
                                let resp = ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text("Название пресета").desired_width(232.0));
                                if resp.has_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                                    save_req = true;
                                }
                                if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                                    cancel_req = true;
                                }
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if glass_btn(ui, "Сохранить", egui::vec2(92.0, 28.0), 1, true).clicked() {
                                        save_req = true;
                                    }
                                    if glass_btn(ui, "Отмена", egui::vec2(80.0, 28.0), 0, true).clicked() {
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
        ui.add_space(12.0);
        {
            let (srect, _srect_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 30.0), egui::Sense::hover());
            let mut og = self.config.output_gain_db;
            let (ch, left) = mixer_strip(ui, srect, "mix_voice", "Голос (Out)", &mut og, -30.0, 12.0, 0.0, 0, self.config.voice_muted);
            if ch {
                self.config.output_gain_db = og;
                self.dirty = true;
            }
            if left {
                self.config.voice_muted = !self.config.voice_muted;
                self.touch();
            }
        }
        ui.add_space(6.0);
        {
            let (mrow, _mrow_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 24.0), egui::Sense::hover());
            let mut mchild = ui.new_child(egui::UiBuilder::new().max_rect(mrow).layout(egui::Layout::left_to_right(egui::Align::Center)));
            mchild.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            mchild.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let (icon_rect, _icon_resp) = mchild.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
            let mp = mchild.painter();
            line_icon(&mp, icon_rect.center(), 0, C_MUTED);
            let combo_w = (mrow.width() - 30.0).min(300.0).max(60.0);
            if device_combo(&mut mchild, "mix_monitor_dev", &mut self.config.monitor_device, &self.output_devices, "Наушники", "Прослушка: ", combo_w) {
                self.needs_restart = true;
                self.touch();
            }
        }
        ui.add_space(6.0);
        {
            let (srect, _srect_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 30.0), egui::Sense::hover());
            let mut mg = self.config.monitor_gain_db;
            let (ch, left) = mixer_strip(ui, srect, "mix_monitor", "Прослушка", &mut mg, -30.0, 12.0, 0.0, 1, self.config.monitor_enabled);
            if ch {
                self.config.monitor_gain_db = mg;
                self.dirty = true;
            }
            if left {
                self.config.monitor_enabled = !self.config.monitor_enabled;
                self.engine.set_monitor_enabled(self.config.monitor_enabled);
                if self.config.monitor_enabled && !self.engine.mon_ok {
                    self.needs_restart = true;
                }
                self.touch();
            }
        }
        ui.add_space(6.0);
        {
            let (srect, _srect_resp) = ui.allocate_exact_size(egui::vec2(rect.width(), 30.0), egui::Sense::hover());
            let mut pg = self.soundpad.master_gain_db();
            let (ch, left) = mixer_strip(ui, srect, "mix_pad", "Саундпад", &mut pg, -30.0, 18.0, 0.0, 2, false);
            if ch {
                self.soundpad.set_master_gain_db(pg);
            }
            if left {
                self.soundpad.stop_all();
            }
        }
        ui.add_space(6.0);
        {
            let (mrect, _mresp) = ui.allocate_exact_size(egui::vec2(rect.width(), 26.0), egui::Sense::hover());
            let mut mchild = ui.new_child(egui::UiBuilder::new().max_rect(mrect).layout(egui::Layout::left_to_right(egui::Align::Center)));
            mchild.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            let bw = ((mrect.width() - 16.0) / 3.0).max(52.0);
            if glass_btn(&mut mchild, "MIC", egui::vec2(bw, 24.0), if self.config.voice_muted { 2 } else { 0 }, true).clicked() {
                self.config.voice_muted = !self.config.voice_muted;
                self.touch();
            }
            if glass_btn(&mut mchild, "PAD", egui::vec2(bw, 24.0), if self.config.pad_muted { 2 } else { 0 }, true).clicked() {
                self.config.pad_muted = !self.config.pad_muted;
                if self.config.pad_muted {
                    self.soundpad.stop_all();
                }
                self.touch();
            }
            if glass_btn(&mut mchild, "■ ALL", egui::vec2(bw, 24.0), if self.config.voice_muted && self.config.pad_muted { 2 } else { 0 }, true).clicked() {
                if self.config.voice_muted && self.config.pad_muted {
                    self.config.voice_muted = false;
                    self.config.pad_muted = false;
                } else {
                    self.config.voice_muted = true;
                    self.config.pad_muted = true;
                    self.soundpad.stop_all();
                }
                self.touch();
            }
        }
        ui.add_space(6.0);
        {
            let mut autostart = self.autostart_tray;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                module_switch(ui, &mut autostart);
                let (lrect, _lr) = ui.allocate_exact_size(egui::vec2(280.0, 21.0), egui::Sense::hover());
                ui.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Запускать с Windows (в трей)", egui::FontId::proportional(12.5), C_WHITE);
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
        }
        ui.add_space(12.0);
        let control = self.soundpad.clone();
        let selected = self.sp_selected;
        let mut select_action: Option<usize> = None;
        let mut play_action: Option<usize> = None;
        let mut stop_action: Option<usize> = None;
        let mut ctx_open: Option<(usize, egui::Pos2)> = None;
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
            gp.rect_filled(grid_rect, 12.0, rgba(255, 255, 255, 8));
            gp.rect_stroke(grid_rect, 12.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 10)), egui::StrokeKind::Inside);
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
            let tile_resp = ui.interact(trect, ui.scope_id().with(("desk_tile", idx)), egui::Sense::click());
            if tile_resp.secondary_clicked() {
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
            let painter = ui.painter();
            let is_empty_early = snap.path.is_none() && matches!(snap.status, PadStatus::Empty);
            let fill = if is_empty_early { rgba(255, 255, 255, 5) } else if is_selected { rgba(255, 255, 255, 20) } else { rgba(255, 255, 255, 13) };
            painter.rect_filled(trect, 10.0, fill);
            painter.rect_stroke(trect, 10.0, egui::Stroke::new(1.0, if is_empty_early { rgba(255, 255, 255, 8) } else if is_selected { rgba(255, 255, 255, 170) } else { rgba(255, 255, 255, 12) }), egui::StrokeKind::Inside);
            if snap.playing {
                painter.rect_stroke(trect.shrink(2.5), 8.0, egui::Stroke::new(2.0, with_alpha(accent, 220)), egui::StrokeKind::Inside);
            }
            let is_empty_pad = snap.path.is_none() && matches!(snap.status, PadStatus::Empty);
            if is_empty_pad {
                let icon_text = if snap.icon.is_empty() { format!("{}", idx + 1) } else { snap.icon.clone() };
                let nrect = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.top() + 6.0), egui::vec2(40.0, 16.0));
                painter.with_clip_rect(nrect).text(nrect.left_center(), egui::Align2::LEFT_CENTER, icon_text, egui::FontId::proportional(12.0), rgba(255, 255, 255, 110));
                painter.text(trect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(20.0), rgba(255, 255, 255, 18));
            } else {
                let name_text = if snap.icon.is_empty() { format!("{} {}", idx + 1, snap.name) } else { format!("{} {}", snap.icon, snap.name) };
                let wchars = ((tile_w - 16.0) / 6.2).max(6.0) as usize;
                let nrect = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.top() + 5.0), egui::vec2(tile_w - 16.0, 15.0));
                painter.with_clip_rect(nrect).text(nrect.left_center(), egui::Align2::LEFT_CENTER, truncate_chars(&name_text, wchars), egui::FontId::proportional(11.5), C_TEXT);
                if tile_h >= 54.0 {
                    let (status_text, status_color) = match &snap.status {
                        PadStatus::Empty => (String::from("Пустой"), C_MUTED),
                        PadStatus::Loading => (String::from("Загрузка…"), C_AMBER),
                        PadStatus::Ready => {
                            let secs = snap.clip_seconds.map(|s| format!("Готово · {s:.1} с")).unwrap_or_else(|| String::from("Готово"));
                            (secs, C_MINT)
                        }
                        PadStatus::Failed(msg) => (truncate_chars(msg, 26), C_RED),
                    };
                    let srect2 = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.top() + 22.0), egui::vec2(tile_w - 16.0, 13.0));
                    painter.with_clip_rect(srect2).text(srect2.left_center(), egui::Align2::LEFT_CENTER, status_text, egui::FontId::proportional(10.0), status_color);
                    let mode_text = if snap.mode == PlayMode::Restart { "Restart" } else { "Overlay" };
                    let mrect2 = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.top() + 37.0), egui::vec2(tile_w - 16.0, 12.0));
                    painter.with_clip_rect(mrect2).text(mrect2.left_center(), egui::Align2::LEFT_CENTER, format!("{} · {:+.0} dB", mode_text, snap.gain_db), egui::FontId::monospace(9.5), C_MUTED);
                }
            }
            if snap.choke_group > 0 {
                let gbadge = egui::Rect::from_min_size(egui::pos2(trect.right() - 34.0, trect.top() + 6.0), egui::vec2(28.0, 14.0));
                painter.rect_filled(gbadge, 7.0, rgba(56, 189, 248, 46));
                painter.with_clip_rect(gbadge).text(gbadge.center(), egui::Align2::CENTER_CENTER, format!("G{}", snap.choke_group), egui::FontId::monospace(9.0), C_TEXT);
            }
            let hk_opt = control.pad_hotkey(HotkeyTarget::Pad(idx));
            if let Some(hk) = &hk_opt {
                let bw2 = ((hk.chars().count() as f32) * 6.0 + 14.0).clamp(26.0, 110.0);
                let badge = egui::Rect::from_min_size(egui::pos2(trect.right() - 6.0 - bw2, trect.bottom() - 22.0), egui::vec2(bw2, 15.0));
                painter.rect_filled(badge, 7.5, rgba(255, 255, 255, 18));
                painter.with_clip_rect(badge).text(badge.center(), egui::Align2::CENTER_CENTER, truncate_chars(hk, 12), egui::FontId::monospace(9.0), C_SOFT);
            } else if idx < 9 && tile_h >= 54.0 {
                let nrect = egui::Rect::from_min_size(egui::pos2(trect.right() - 48.0, trect.bottom() - 20.0), egui::vec2(42.0, 12.0));
                painter.with_clip_rect(nrect).text(nrect.right_center(), egui::Align2::RIGHT_CENTER, format!("NUM {}", snap.index + 1), egui::FontId::monospace(8.5), C_MUTED);
            }
            if snap.playing || snap.progress > 0.0 || matches!(snap.status, PadStatus::Loading) {
                let bar = egui::Rect::from_min_size(egui::pos2(trect.left() + 8.0, trect.bottom() - 11.0), egui::vec2(tile_w - 16.0, 4.0));
                painter.rect_filled(bar, 2.0, rgba(255, 255, 255, 14));
                let fw = bar.width() * snap.progress.clamp(0.0, 1.0);
                if fw > 2.0 {
                    painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(fw, 4.0)), 2.0, accent);
                }
            }
            if tile_resp.hovered() { let hover_text = {
                let path_text = snap.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| String::from("файл не назначен"));
                let status_full = match &snap.status {
                    PadStatus::Empty => String::from("Пустой"),
                    PadStatus::Loading => String::from("Загрузка…"),
                    PadStatus::Ready => String::from("Готово"),
                    PadStatus::Failed(msg) => msg.clone(),
                };
                format!("Пэд {} · {}\n{}\nХоткей: {}\n{}\nКлик — играть/стоп · ПКМ — настройки", idx + 1, snap.name, status_full, snap.hotkey.clone().unwrap_or_else(|| String::from("нет")), path_text)
            };
            tile_resp.on_hover_text(hover_text); }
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

    fn rack_page(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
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
        });
    }
}

impl VoiceApp {
    fn myinst_search_screen(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let clip = ui.clip_rect().intersect(rect);
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("myinst_search_body")
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        body.set_clip_rect(clip);
        body.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        body.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let input_w = (rect.width() - 76.0 - 34.0 - 16.0).max(120.0);
        let mut search_req = false;
        let mut close_req = false;
        let mut preview_req: Option<String> = None;
        let mut save_req: Option<(String, String)> = None;
        body.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.myinst_query)
                    .hint_text("Запрос, например: airhorn")
                    .desired_width(input_w),
            );
            if resp.has_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                search_req = true;
            }
            if glass_btn(ui, "Найти", egui::vec2(76.0, 28.0), 1, true).clicked() {
                search_req = true;
            }
            if glass_btn(ui, "×", egui::vec2(34.0, 28.0), 0, true).on_hover_text("Назад к пэдам").clicked() {
                close_req = true;
            }
        });
        if !self.myinst_status.is_empty() {
            let status = self.myinst_status.clone();
            body.add_sized(
                egui::vec2(body.available_width(), 18.0),
                egui::Label::new(status).wrap_mode(egui::TextWrapMode::Truncate),
            );
        }
        body.separator();
        let remaining_height = body.available_height().max(0.0);
        let total_rows = self.myinst_results.len();
        egui::ScrollArea::vertical()
            .id_salt("myinstants_results")
            .auto_shrink([false, false])
            .max_height(remaining_height)
            .show_rows(&mut body, 34.0, total_rows, |ui, visible_rows| {
                for idx in visible_rows {
                    let Some((name, url)) = self.myinst_results.get(idx) else {
                        continue;
                    };
                    let width = ui.available_width();
                    let (row, _row_resp) = ui.allocate_exact_size(egui::vec2(width, 34.0), egui::Sense::hover());
                    let gap = 4.0;
                    let play_width = 34.0;
                    let add_width = 68.0;
                    let add_rect = egui::Rect::from_min_size(
                        egui::pos2(row.right() - add_width, row.top()),
                        egui::vec2(add_width, row.height()),
                    );
                    let play_rect = egui::Rect::from_min_size(
                        egui::pos2(add_rect.left() - gap - play_width, row.top()),
                        egui::vec2(play_width, row.height()),
                    );
                    let title_rect = egui::Rect::from_min_size(
                        egui::pos2(row.left(), row.top()),
                        egui::vec2((play_rect.left() - gap - row.left()).max(0.0), row.height()),
                    );
                    clipped_cell(ui, title_rect, ("search_title", idx), |child| {
                        let clean = name.replace(['\r', '\n'], " ");
                        let resp = child.add_sized(
                            title_rect.size(),
                            egui::Label::new(clean).wrap_mode(egui::TextWrapMode::Truncate),
                        );
                        resp.on_hover_text(name.clone());
                    });
                    let playing = self.myinst_preview_url.as_deref() == Some(url.as_str())
                        && self.myinst_preview_until.map(|tt| tt > Instant::now()).unwrap_or(false);
                    let play_clicked = clipped_cell(ui, play_rect, ("search_play", idx), |child| {
                        let (prect, presp) = child.allocate_exact_size(play_rect.size(), egui::Sense::click());
                        let pp = child.painter();
                        pp.rect_filled(prect, 8.0, if presp.hovered() { rgba(255, 255, 255, 26) } else { rgba(255, 255, 255, 13) });
                        pp.rect_stroke(prect, 8.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
                        if playing {
                            pp.rect_filled(egui::Rect::from_center_size(prect.center(), egui::vec2(9.0, 9.0)), 1.5, C_WHITE);
                        } else {
                            let c = prect.center();
                            pp.add(egui::Shape::convex_polygon(
                                vec![egui::pos2(c.x - 4.0, c.y - 6.0), egui::pos2(c.x - 4.0, c.y + 6.0), egui::pos2(c.x + 6.0, c.y)],
                                C_WHITE,
                                egui::Stroke::NONE,
                            ));
                        }
                        presp.clone().on_hover_text("Предпрослушка без сохранения на диск");
                        presp.clicked()
                    });
                    let add_clicked = clipped_cell(ui, add_rect, ("search_add", idx), |child| {
                        glass_btn(child, "+ Пэд", add_rect.size(), 1, true)
                            .on_hover_text("Скачать в папку sounds и загрузить в свободный пэд")
                            .clicked()
                    });
                    if play_clicked {
                        preview_req = Some(url.clone());
                    } else if add_clicked {
                        save_req = Some((name.clone(), url.clone()));
                    }
                }
            });
        if search_req {
            self.launch_myinst_search();
        }
        if let Some(url) = preview_req {
            self.launch_myinst_preview(url);
        }
        if let Some((name, url)) = save_req {
            self.launch_myinst_save(url, name);
        }
        if close_req {
            self.myinst_open = false;
        }
    }

    fn launch_myinst_search(&mut self) {
        if self.myinst_loading {
            return;
        }
        let q = self.myinst_query.trim().to_string();
        let url = if q.is_empty() {
            String::from("https://myinstants.com/en/index/us/")
        } else {
            format!("https://myinstants.com/en/search/?name={}", myinst_url_encode(&q))
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_loading = true;
        self.myinst_status = String::from("Загрузка с MyInstants…");
        std::thread::spawn(move || {
            let msg = match myinst_fetch(&url) {
                Ok(html) => MyinstMsg::Results(parse_myinstants(&html)),
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    fn launch_myinst_preview(&mut self, url: String) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_status = String::from("Загрузка превью…");
        self.myinst_preview_url = Some(url.clone());
        self.myinst_preview_until = None;
        std::thread::spawn(move || {
            let msg = match myinst_download(&url, 16 * 1024 * 1024) {
                Ok(bytes) => match crate::soundpad::decode_bytes(bytes, "mp3") {
                    Ok(clip) => MyinstMsg::PreviewReady(clip.samples),
                    Err(e) => MyinstMsg::Failed(format!("Не удалось декодировать звук: {e}")),
                },
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    fn launch_myinst_save(&mut self, url: String, name: String) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_status = format!("Скачивание «{name}»…");
        std::thread::spawn(move || {
            let msg = (|| -> Result<std::path::PathBuf, String> {
                let bytes = myinst_download(&url, 64 * 1024 * 1024)?;
                let dir = sounds_dir_path();
                std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку sounds: {e}"))?;
                let mut path = crate::soundpad::managed_download_path(&name, &bytes);
                let base = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sound").to_string();
                let mut n = 1u32;
                while path.exists() {
                    path = dir.join(format!("{base}_{n}.mp3"));
                    n += 1;
                }
                std::fs::write(&path, &bytes).map_err(|e| format!("Не удалось сохранить файл: {e}"))?;
                Ok(path)
            })();
            let msg = match msg {
                Ok(path) => MyinstMsg::Saved(path),
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    fn poll_myinst(&mut self) {
        let mut msgs: Vec<MyinstMsg> = Vec::new();
        if let Some(rx) = &self.myinst_rx {
            while let Ok(m) = rx.try_recv() {
                msgs.push(m);
            }
        }
        for msg in msgs {
            match msg {
                MyinstMsg::Results(list) => {
                    self.myinst_results = list;
                    self.myinst_loading = false;
                    self.myinst_preview_url = None;
                    self.myinst_preview_until = None;
                    self.myinst_status = format!("Найдено: {}", self.myinst_results.len());
                }
                MyinstMsg::PreviewReady(samples) => {
                    let secs = samples.len() as f32 / 48000.0;
                    self.soundpad.preview(samples);
                    self.myinst_status = String::from("Предпрослушка…");
                    self.myinst_preview_until = Some(Instant::now() + Duration::from_secs_f32(secs));
                }
                MyinstMsg::Saved(path) => {
                    let mut target: Option<usize> = None;
                    for i in 0..PAD_COUNT {
                        let s = self.soundpad.pad_snapshot(i);
                        if matches!(s.status, PadStatus::Empty) && s.path.is_none() {
                            target = Some(i);
                            break;
                        }
                    }
                    match target {
                        Some(p) => match self.soundpad.import_file(p, path.clone()) {
                            Ok(()) => {
                                self.myinst_status = format!("Сохранено в пэд {}", p + 1);
                                self.select_sp_pad(p);
                            }
                            Err(e) => {
                                self.myinst_status = e;
                            }
                        },
                        None => {
                            self.myinst_status = String::from("Нет свободных пэдов — очистите один из пэдов");
                        }
                    }
                }
                MyinstMsg::Failed(e) => {
                    self.myinst_loading = false;
                    self.myinst_preview_until = None;
                    self.myinst_status = e;
                }
            }
        }
    }

    fn capture_combo(ctx: &egui::Context) -> (Option<String>, bool) {
        ctx.input(|i| {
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
        })
    }

    fn select_sp_pad(&mut self, index: usize) {
        self.sp_selected = index;
        let snap = self.soundpad.pad_snapshot(index);
        self.sp_name = snap.name;
        self.sp_icon = snap.icon;
    }


    fn soundpad_input(&mut self, ctx: &egui::Context) {
        if self.sp_capture.is_some() {
            let captured = Self::capture_combo(ctx);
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
        if self.preset_capture.is_some() {
            let captured = Self::capture_combo(ctx);
            if captured.1 {
                self.preset_capture = None;
            } else if let Some(text) = captured.0 {
                if let Some(name) = self.preset_capture.take() {
                    self.config.preset_hotkeys.retain(|n, t| n == &name || t != &text);
                    let canonical = crate::soundpad::normalize_hotkey(&text).unwrap_or(text);
                    self.config.preset_hotkeys.insert(name, canonical);
                    self.sync_preset_hotkeys();
                    self.touch();
                    self.preset_ctx = None;
                }
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| { let p = f.path().to_path_buf(); if p.as_os_str().is_empty() { None } else { Some(p) } }).collect::<Vec<_>>());
        let dropped: Vec<std::path::PathBuf> = dropped.into_iter().filter(|p| {
            p.extension().and_then(|e| e.to_str()).map(|e| matches!(e.to_ascii_lowercase().as_str(), "mp3" | "wav" | "ogg" | "flac")).unwrap_or(false)
        }).collect();
        if dropped.is_empty() {
            self.sp_message = String::from("Поддерживаются только файлы .mp3, .wav, .ogg и .flac");
            return;
        }
        let single = dropped.len() == 1;
        let pad_under = ctx.input(|i| i.pointer.latest_pos()).and_then(|pos| {
            self.sp_pad_rects.iter().position(|r| r.map(|rect| rect.contains(pos)).unwrap_or(false))
        });
        let selected = self.sp_selected;
        let mut free_pads: Vec<usize> = Vec::new();
        for idx in 0..PAD_COUNT {
            let snap = self.soundpad.pad_snapshot(idx);
            if matches!(snap.status, PadStatus::Empty) && snap.path.is_none() {
                free_pads.push(idx);
            }
        }
        let mut assigned_first: Option<usize> = None;
        let mut skipped = 0usize;
        for (_fi, path) in dropped.into_iter().enumerate() {
            let target = if single {
                if let Some(under) = pad_under {
                    Some(under)
                } else if let Some(free) = free_pads.first().copied() {
                    Some(free)
                } else {
                    Some(selected)
                }
            } else if let Some(free) = free_pads.first().copied() {
                Some(free)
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
        if SHOW_WINDOW_FLAG.swap(false, Ordering::Relaxed) {
            self.show_window(ctx);
        }
        self.poll_tray(ctx);
        if let Some(deadline) = self.exit_deadline {
            if Instant::now() >= deadline {
                let _ = save_config(&self.config);
                self.soundpad.flush_save();
                std::process::exit(0);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.soundpad.take_config_dirty() {
            self.persist_now();
        }
        self.track_window_pos(ctx);
        self.soundpad.poll();
        for preset_name in self.soundpad.drain_preset_hotkey_events() {
            self.activate_preset_by_name(&preset_name);
        }
        self.update_featured();
        if self.tray_hidden || ctx.input(|i| i.viewport().visible()) == Some(false) {
            return;
        }
        if ctx.input(|i| i.focused) {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(Duration::from_millis(55));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) && self.exit_requested {
            self.capture_window_pos(&ctx);
            self.sync_soundpad_to_config();
            let _ = save_config(&self.config);
            self.soundpad.flush_save();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.exit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.config != self.saved_config {
                self.queue_save();
                self.dirty = false;
                self.last_save = Instant::now();
            }
            self.hide_to_tray(&ctx);
        }
        let visible = ctx.input(|i| i.viewport().visible()) != Some(false) && !self.tray_hidden;
        if !visible {
            return;
        }
        let focused = ctx.input(|i| i.focused);
        if focused {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(Duration::from_millis(55));
        }
        self.poll(focused);
        self.poll_myinst();
        self.soundpad_input(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::TRANSPARENT).inner_margin(egui::Margin::same(0)))
            .show(ui, |ui| {
                self.draw_bg(ui);
                self.header_bar(ui);
                let rest = ui.available_rect_before_wrap();
                if self.myinst_open {
                    let search_rect = egui::Rect::from_min_max(
                        egui::pos2(rest.left() + 12.0, rest.top() + 8.0),
                        egui::pos2(rest.right() - 12.0, rest.bottom() - 12.0),
                    );
                    self.myinst_search_screen(ui, search_rect);
                } else {
                    let main_w = if self.rack_open { 404.0 } else { (rest.width() - 24.0).max(280.0) };
                    let main_rect = egui::Rect::from_min_size(egui::pos2(rest.left() + 12.0, rest.top() + 8.0), egui::vec2(main_w, (rest.height() - 16.0).max(200.0)));
                    self.desk_page(ui, main_rect);
                    if self.rack_open {
                        let rack_left = main_rect.right() + 12.0;
                        let rack_w = (rest.right() - 12.0 - rack_left).max(200.0);
                        let rack_rect = egui::Rect::from_min_size(egui::pos2(rack_left, rest.top() + 8.0), egui::vec2(rack_w, (rest.height() - 16.0).max(200.0)));
                        self.rack_page(ui, rack_rect);
                    }
                }
                if self.config != self.prev_config {
                    self.shared.apply(&self.config);
                    self.prev_config = self.config.clone();
                    self.last_change = Instant::now();
                    if let Some((is_factory, idx)) = self.preset_sel {
                        let valid = if is_factory {
                            self.factory.get(idx).map(|(_, c, _)| self.preset_match(c)).unwrap_or(false)
                        } else {
                            self.user_presets.get(idx).map(|p| self.preset_match(&p.config)).unwrap_or(false)
                        };
                        if !valid {
                            self.preset_sel = None;
                        }
                    }
                }
                if self.config != self.saved_config {
                    self.dirty = true;
                    let debounce_due = self.last_change.elapsed() >= Duration::from_millis(400);
                    let throttle_due = self.last_send.elapsed() >= Duration::from_millis(1000);
                    if self.instant_save || (debounce_due && throttle_due) {
                        self.queue_save();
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