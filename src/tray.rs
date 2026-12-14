use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[path = "icon_gen.rs"]
mod icon_gen;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrayAction {
    Show,
    ToggleMute,
    ToggleMonitor,
    StopSoundpad,
    Exit,
}

static MAIN_HWND: AtomicUsize = AtomicUsize::new(0);

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn capture_main_hwnd() {
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
        let title = wide_null("MICGOVORIK");
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
            MAIN_HWND.store(hwnd as usize, Ordering::SeqCst);
        }
    }
}

fn show_main_window_win32() {
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};
        if MAIN_HWND.load(Ordering::SeqCst) == 0 {
            capture_main_hwnd();
        }
        let hwnd = MAIN_HWND.load(Ordering::SeqCst) as *mut std::ffi::c_void;
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_RESTORE);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
    }
}

fn spawn_tray_event_thread(ctx: egui::Context, command: Arc<AtomicU8>) {
    static SPAWNED: std::sync::Once = std::sync::Once::new();
    SPAWNED.call_once(move || {
        std::thread::spawn(move || {
            loop {
                let mut code: u8 = 0;
                loop {
                    match TrayIconEvent::receiver().try_recv() {
                        Ok(TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }) => code = 1,
                        Ok(TrayIconEvent::DoubleClick { button: MouseButton::Left, .. }) => code = 1,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                loop {
                    match MenuEvent::receiver().try_recv() {
                        Ok(ev) => {
                            code = match ev.id.0.as_str() {
                                "open" => 1,
                                "mute" => 2,
                                "monitor" => 3,
                                "stop" => 4,
                                "exit" => 5,
                                _ => code,
                            };
                        }
                        Err(_) => break,
                    }
                }
                if code != 0 {
                    command.store(code, Ordering::SeqCst);
                    if code == 1 {
                        show_main_window_win32();
                    }
                    ctx.request_repaint();
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
    });
}

pub fn app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size = 256usize;
    (icon_gen::render_icon_rgba(size, 0), size as u32, size as u32)
}

fn tray_icon(mode: u8) -> Option<Icon> {
    let size = 32usize;
    let rgba = icon_gen::render_icon_rgba(size, mode);
    Icon::from_rgba(rgba, size as u32, size as u32).ok()
}

pub struct TrayController {
    tray: TrayIcon,
}

impl TrayController {
    pub fn new(ctx: egui::Context, command: Arc<AtomicU8>) -> Option<Self> {
        let menu = Menu::new();
        let open_item = MenuItem::with_id("open", "Развернуть", true, None);
        let mute_item = MenuItem::with_id("mute", "Mute микрофона", true, None);
        let monitor_item = MenuItem::with_id("monitor", "Прослушка", true, None);
        let stop_item = MenuItem::with_id("stop", "Стоп саундпад", true, None);
        let exit_item = MenuItem::with_id("exit", "Выход", true, None);
        menu.append(&open_item).ok()?;
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        menu.append(&mute_item).ok()?;
        menu.append(&monitor_item).ok()?;
        menu.append(&stop_item).ok()?;
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        menu.append(&exit_item).ok()?;
        let icon = tray_icon(0)?;
        let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("MICGOVORIK").with_icon(icon).build().ok()?;
        spawn_tray_event_thread(ctx, command);
        Some(Self { tray })
    }

    pub fn set_mode(&mut self, mode: u8) {
        if let Some(icon) = tray_icon(mode) {
            let _ = self.tray.set_icon(Some(icon));
        }
    }
}
