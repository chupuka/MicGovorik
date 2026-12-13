use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrayAction {
    Show,
    ToggleBypass,
    Preset(usize),
    Exit,
}

fn inside_round_rect(u: f32, v: f32) -> bool {
    let m = 0.015f32;
    let r = 0.21f32;
    if u < m || u > 1.0 - m || v < m || v > 1.0 - m {
        return false;
    }
    let cx = u.clamp(m + r, 1.0 - m - r);
    let cy = v.clamp(m + r, 1.0 - m - r);
    let dx = u - cx;
    let dy = v - cy;
    dx * dx + dy * dy <= r * r
}

fn inside_glyph(u: f32, v: f32) -> bool {
    let dx = u - 0.5;
    let seg_y = v.clamp(0.27, 0.44);
    let dy = v - seg_y;
    let capsule = dx * dx + dy * dy <= 0.0121;
    let ring_d = (dx * dx + (v - 0.36) * (v - 0.36)).sqrt();
    let cradle = v >= 0.36 && ring_d >= 0.235 && ring_d <= 0.295;
    let stem = dx.abs() <= 0.028 && v >= 0.58 && v <= 0.80;
    let base = dx.abs() <= 0.17 && v >= 0.775 && v <= 0.825;
    capsule || cradle || stem || base
}

pub fn app_icon_rgba() -> (Vec<u8>, u32, u32) {
    static CACHE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let data = CACHE.get_or_init(|| {
    let size = 256usize;
    let subs = 3usize;
    let mut data = vec![0u8; size * size * 4];
    let bg = (13.0f32, 16.0f32, 26.0f32);
    let c_top = (139.0f32, 124.0f32, 246.0f32);
    let c_bot = (38.0f32, 48.0f32, 92.0f32);
    let total = (subs * subs) as f32;
    for y in 0..size {
        for x in 0..size {
            let mut bg_hit = 0.0f32;
            let mut fg_hit = 0.0f32;
            for sy in 0..subs {
                for sx in 0..subs {
                    let u = (x as f32 + (sx as f32 + 0.5) / subs as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / subs as f32) / size as f32;
                    if inside_round_rect(u, v) {
                        bg_hit += 1.0;
                    }
                    if inside_glyph(u, v) {
                        fg_hit += 1.0;
                    }
                }
            }
            let bg_c = bg_hit / total;
            if bg_c <= 0.0 {
                continue;
            }
            let fg_c = (fg_hit / total).min(bg_c);
            let rest = (bg_c - fg_c).max(0.0);
            let v = (y as f32 + 0.5) / size as f32;
            let fg = (c_top.0 + (c_bot.0 - c_top.0) * v, c_top.1 + (c_bot.1 - c_top.1) * v, c_top.2 + (c_bot.2 - c_top.2) * v);
            let idx = (y * size + x) * 4;
            data[idx] = ((fg.0 * fg_c + bg.0 * rest) / bg_c) as u8;
            data[idx + 1] = ((fg.1 * fg_c + bg.1 * rest) / bg_c) as u8;
            data[idx + 2] = ((fg.2 * fg_c + bg.2 * rest) / bg_c) as u8;
            data[idx + 3] = (bg_c * 255.0) as u8;
        }
    }
        data
    }).clone();
    (data, 256, 256)
}

pub struct TrayController {
    tray: TrayIcon,
    bypass_item: MenuItem,
}

impl TrayController {
    pub fn new(preset_names: &[String]) -> Option<Self> {
        let menu = Menu::new();
        let open_item = MenuItem::with_id("open", "Развернуть", true, None);
        let bypass_item = MenuItem::with_id("bypass", "Bypass голосового DSP: выкл", true, None);
        menu.append(&open_item).ok()?;
        menu.append(&bypass_item).ok()?;
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        for (i, name) in preset_names.iter().enumerate() {
            let item = MenuItem::with_id(format!("preset_{i}"), name.as_str(), true, None);
            menu.append(&item).ok()?;
        }
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        let exit_item = MenuItem::with_id("exit", "Выход", true, None);
        menu.append(&exit_item).ok()?;
        let (rgba, icon_w, icon_h) = app_icon_rgba();
        let icon = Icon::from_rgba(rgba, icon_w, icon_h).ok()?;
        let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("MICGOVORIK").with_icon(icon).build().ok()?;
        Some(Self { tray, bypass_item })
    }

    pub fn poll(&mut self) -> Vec<TrayAction> {
        let mut actions: Vec<TrayAction> = Vec::new();
        loop {
            match TrayIconEvent::receiver().try_recv() {
                Ok(TrayIconEvent::Click { button: MouseButton::Left, .. }) => actions.push(TrayAction::Show),
                Ok(TrayIconEvent::DoubleClick { .. }) => actions.push(TrayAction::Show),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        loop {
            match MenuEvent::receiver().try_recv() {
                Ok(ev) => {
                    let id = ev.id.0.as_str();
                    match id {
                        "open" => actions.push(TrayAction::Show),
                        "bypass" => actions.push(TrayAction::ToggleBypass),
                        "exit" => actions.push(TrayAction::Exit),
                        other => {
                            if let Some(rest) = other.strip_prefix("preset_") {
                                if let Ok(i) = rest.parse::<usize>() {
                                    actions.push(TrayAction::Preset(i));
                                }
                            }
                        }
                    }
                }
                Err(_) => break,
            }
        }
        actions
    }

    pub fn set_mode(&mut self, _mode: u8, bypass_on: bool) {
        let (rgba, icon_w, icon_h) = app_icon_rgba();
        if let Ok(icon) = Icon::from_rgba(rgba, icon_w, icon_h) {
            let _ = self.tray.set_icon(Some(icon));
        }
        self.bypass_item.set_text(if bypass_on { "Bypass голосового DSP: вкл" } else { "Bypass голосового DSP: выкл" });
    }
}
