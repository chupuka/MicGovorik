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

static SHOW_WINDOW_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

enum MyinstMsg {
    Results(Vec<(String, String)>),
    PreviewReady(String, std::sync::Arc<Vec<f32>>),
    ResultsMore(Vec<(String, String)>),
    Saved(std::path::PathBuf),
    Failed(String),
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
    fft: viz::FftAnalyzer,
    fft_in: viz::FftAnalyzer,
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
    myinst_page: usize,
    myinst_loading_more: bool,
    myinst_end: bool,
    myinst_active_query: String,
    myinst_durations: std::collections::HashMap<String, f32>,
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

fn sounds_dir_path() -> std::path::PathBuf {
    crate::state::sounds_dir_path()
}


use theme::{install_visuals, mixc};

mod console;
mod header;
mod pads;
mod rack;
mod theme;
mod viz;
mod search;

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
            fft: viz::FftAnalyzer::new(),
            fft_in: viz::FftAnalyzer::new(),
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
            myinst_page: 1,
            myinst_loading_more: false,
            myinst_end: false,
            myinst_active_query: String::new(),
            myinst_durations: std::collections::HashMap::new(),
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

}

impl VoiceApp {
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