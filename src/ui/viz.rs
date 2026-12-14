use super::theme::*;
use super::*;

const FFT_SIZE: usize = 2048;
const SPECTRUM_BARS: usize = 56;

pub(super) struct FftAnalyzer {
    plan: Arc<dyn rustfft::Fft<f32>>,
    window: Vec<f32>,
    buffer: Vec<rustfft::num_complex::Complex<f32>>,
    scratch: Vec<rustfft::num_complex::Complex<f32>>,
    bin_map: Vec<(usize, usize)>,
    sample_rate: u32,
    pub(super) levels: Vec<f32>,
    peaks: Vec<f32>,
    peak_holds: Vec<f32>,
}

impl FftAnalyzer {
    pub(super) fn new() -> Self {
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

    pub(super) fn process_with_scratch(&mut self, samples: &[f32], sample_rate: u32, dt: f32) {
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

pub(super) fn peak_update(cur: f32, peak_db: f32, timer: &mut f32, dt: f32) -> f32 {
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

pub(super) fn vu_update(cur: f32, peak_db: f32, dt: f32) -> f32 {
    let decayed = cur - 54.0 * dt.max(0.0);
    let v = if peak_db > decayed { peak_db } else { decayed };
    v.clamp(-60.0, 0.0)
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

pub(super) fn draw_silk_spectrum(painter: &egui::Painter, rect: egui::Rect, levels: &[f32], in_levels: &[f32], dim: f32, gr_db: f32, alpha_scale: f32) {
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


pub(super) fn mixer_strip(ui: &mut egui::Ui, rect: egui::Rect, id: &str, label: &str, value: &mut f32, min: f32, max: f32, def: f32, left_kind: u8, left_on: bool) -> (bool, bool) {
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


