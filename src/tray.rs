use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrayAction {
    Show,
    ToggleBypass,
    Preset(usize),
    Exit,
}

fn icon_rgba(mode: u8) -> Vec<u8> {
    let size = 32usize;
    let mut data = vec![0u8; size * size * 4];
    let (bg, bar) = match mode {
        1 => ((44u8, 44u8, 52u8), (170u8, 176u8, 188u8)),
        2 => ((58u8, 26u8, 20u8), (255u8, 168u8, 72u8)),
        _ => ((26u8, 28u8, 70u8), (82u8, 212u8, 255u8)),
    };
    let heights = [0.45f32, 0.82, 0.6, 0.95, 0.55];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > 15.5 {
                continue;
            }
            let idx = (y * size + x) * 4;
            let shade = if dist > 13.5 { 0.65f32 } else { 1.0 };
            data[idx] = (f32::from(bg.0) * shade) as u8;
            data[idx + 1] = (f32::from(bg.1) * shade) as u8;
            data[idx + 2] = (f32::from(bg.2) * shade) as u8;
            data[idx + 3] = 255;
            let mut is_bar = false;
            for (bi, hf) in heights.iter().enumerate() {
                let cx = 6.0f32 + (bi as f32) * 5.0;
                let top = 26.0f32 - hf * 17.0;
                if (x as f32) >= cx - 1.0 && (x as f32) < cx + 2.0 && (y as f32) >= top && y <= 26 {
                    is_bar = true;
                }
            }
            if is_bar {
                data[idx] = bar.0;
                data[idx + 1] = bar.1;
                data[idx + 2] = bar.2;
                data[idx + 3] = 255;
            }
        }
    }
    data
}

pub struct TrayController {
    tray: TrayIcon,
    bypass_item: MenuItem,
}

impl TrayController {
    pub fn new(preset_names: &[String]) -> Option<Self> {
        let menu = Menu::new();
        let open_item = MenuItem::with_id("open", "Открыть VoiceDSP", true, None);
        let bypass_item = MenuItem::with_id("bypass", "Bypass: выкл", true, None);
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
        let icon = Icon::from_rgba(icon_rgba(0), 32, 32).ok()?;
        let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("VoiceDSP").with_icon(icon).build().ok()?;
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

    pub fn set_mode(&mut self, mode: u8, bypass_on: bool) {
        if let Ok(icon) = Icon::from_rgba(icon_rgba(mode), 32, 32) {
            let _ = self.tray.set_icon(Some(icon));
        }
        self.bypass_item.set_text(if bypass_on { "Bypass: вкл" } else { "Bypass: выкл" });
    }
}
