use super::renderer::PadRtState;
use super::storage::{cleanup_orphaned_sound_files, is_builtin_sentinel, DecodeJob, DecodeResult};
use super::{check_pad, clamp_gain_db, default_pad, truncate_chars, HotkeyTarget, PadSnapshot, PadStatus, PlayMode, RtCommand, SoundpadConfig, HOTKEY_EVENT_CAP, PAD_COUNT, PRESET_CODE_BASE, STOP_TARGET};
use crate::state::db_to_linear;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use ringbuf::{HeapCons, HeapProd};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

pub(super) struct ControlInner {
    pub(super) config: SoundpadConfig,
    pub(super) clips: [Option<Arc<Vec<f32>>>; PAD_COUNT],
    pub(super) clip_seconds: [Option<f32>; PAD_COUNT],
    pub(super) clip_source: [Option<(u32, u16)>; PAD_COUNT],
    pub(super) status: [PadStatus; PAD_COUNT],
    pub(super) pending_rt: VecDeque<RtCommand>,
    pub(super) last_error: String,
    pub(super) load_error: String,
    pub(super) registered: HashMap<u8, HotKey>,
    pub(super) save_dirty: bool,
    pub(super) last_save: Instant,
}

pub struct PadControl {
    pub(super) inner: Mutex<ControlInner>,
    pub(super) cmd_prod: Mutex<Option<HeapProd<RtCommand>>>,
    pub(super) retire_cons: Mutex<Option<HeapCons<Arc<Vec<f32>>>>>,
    pub(super) rt: Arc<PadRtState>,
    pub(super) import_gen: [AtomicU64; PAD_COUNT],
    pub(super) decode_tx: Mutex<Option<mpsc::SyncSender<DecodeJob>>>,
    pub(super) result_rx: Mutex<Option<mpsc::Receiver<DecodeResult>>>,
    pub(super) worker_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
    pub(super) decode_shutdown: Arc<AtomicBool>,
    pub(super) egui_ctx: Option<egui::Context>,
    pub(super) hotkey_rx: Mutex<Option<mpsc::Receiver<u8>>>,
    pub(super) hotkey_manager: Mutex<Option<GlobalHotKeyManager>>,
    pub(super) hotkey_ids: Arc<Mutex<HashMap<u32, u8>>>,
    pub(super) hotkey_pressed: Arc<Mutex<HashMap<u32, bool>>>,
    pub(super) hotkey_tx: mpsc::SyncSender<u8>,
    pub(super) preset_hotkey_names: Mutex<HashMap<u8, String>>,
    pub(super) preset_events: Mutex<Vec<String>>,
    pub(super) config_dirty: Arc<AtomicBool>,
}

static HOTKEY_HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

impl PadControl {
    pub fn with_config(ctx: Option<egui::Context>, mut config: SoundpadConfig, enable_hotkeys: bool) -> Arc<Self> {
        config = config.sanitized();
        let _ = crate::state::ensure_sounds_dir();
        let mut pads_changed = false;
        for (i, pad) in config.pads.iter_mut().enumerate() {
            let broken = pad.path.as_ref().map(|p| !is_builtin_sentinel(p) && !p.exists()).unwrap_or(false);
            if broken {
                *pad = default_pad(i);
                pads_changed = true;
            }
        }
        cleanup_orphaned_sound_files(&config.pads);
        let (hotkey_tx, hotkey_rx) = mpsc::sync_channel::<u8>(HOTKEY_EVENT_CAP);
        let hotkey_ids: Arc<Mutex<HashMap<u32, u8>>> = Arc::new(Mutex::new(HashMap::new()));
        let hotkey_pressed: Arc<Mutex<HashMap<u32, bool>>> = Arc::new(Mutex::new(HashMap::new()));
        let pad_gain_bits: [AtomicU32; PAD_COUNT] = std::array::from_fn(|i| AtomicU32::new(db_to_linear(config.pads[i].gain_db).to_bits()));
        let mut status: [PadStatus; PAD_COUNT] = std::array::from_fn(|_| PadStatus::Empty);
        for i in 0..PAD_COUNT {
            if config.pads[i].path.is_some() {
                status[i] = PadStatus::Loading;
            }
        }
        let rt = Arc::new(PadRtState {
            pad_gain_bits,
            master_gain_bits: AtomicU32::new(db_to_linear(0.0).to_bits()),
            pad_monitor: AtomicBool::new(false),
            stop_gen: AtomicU64::new(0),
            pad_gen: std::array::from_fn(|_| AtomicU64::new(0)),
            tel_active: std::array::from_fn(|_| AtomicU32::new(0)),
            tel_progress: std::array::from_fn(|_| AtomicU32::new(0)),
            tel_voices: AtomicU32::new(0),
        });
        let control = Arc::new(Self {
            inner: Mutex::new(ControlInner {
                config,
                clips: std::array::from_fn(|_| None),
                clip_seconds: std::array::from_fn(|_| None),
                clip_source: std::array::from_fn(|_| None),
                status,
                pending_rt: VecDeque::new(),
                last_error: String::new(),
                load_error: String::new(),
                registered: HashMap::new(),
                save_dirty: false,
                last_save: Instant::now(),
            }),
            cmd_prod: Mutex::new(None),
            retire_cons: Mutex::new(None),
            rt,
            import_gen: std::array::from_fn(|_| AtomicU64::new(0)),
            decode_tx: Mutex::new(None),
            result_rx: Mutex::new(None),
            worker_handle: Mutex::new(None),
            decode_shutdown: Arc::new(AtomicBool::new(false)),
            egui_ctx: ctx.clone(),
            hotkey_rx: Mutex::new(Some(hotkey_rx)),
            hotkey_manager: Mutex::new(None),
            hotkey_ids: hotkey_ids.clone(),
            hotkey_pressed: hotkey_pressed.clone(),
            hotkey_tx,
            preset_hotkey_names: Mutex::new(HashMap::new()),
            preset_events: Mutex::new(Vec::new()),
            config_dirty: Arc::new(AtomicBool::new(pads_changed)),
        });
        {
            let cfg = control.inner.lock().unwrap().config.clone();
            control.rt.master_gain_bits.store(db_to_linear(cfg.master_gain_db).to_bits(), Ordering::Relaxed);
            control.rt.pad_monitor.store(cfg.pad_monitor, Ordering::Relaxed);
        }
        if enable_hotkeys {
            control.install_hotkey_manager(ctx);
            control.register_all_hotkeys();
        }
        let startup_paths: Vec<(usize, PathBuf)> = {
            let inner = control.inner.lock().unwrap();
            inner.config.pads.iter().enumerate().filter_map(|(i, p)| p.path.clone().filter(|path| !is_builtin_sentinel(path)).map(|path| (i, path))).collect()
        };
        for (pad, path) in startup_paths {
            let generation = control.import_gen[pad].load(Ordering::Relaxed);
            if let Err(msg) = control.enqueue_decode(pad, generation, &path) {
                control.set_pad_error(pad, msg);
            }
        }
        for pad in 0..8 {
            let is_builtin = {
                let inner = control.inner.lock().unwrap();
                inner.config.pads[pad].path.as_ref().map(|p| is_builtin_sentinel(p)).unwrap_or(false)
            };
            if is_builtin {
                control.apply_builtin(pad, false);
            }
        }
        control
    }

    fn install_hotkey_manager(&self, ctx: Option<egui::Context>) {
        match GlobalHotKeyManager::new() {
            Ok(manager) => {
                *self.hotkey_manager.lock().unwrap() = Some(manager);
            }
            Err(e) => {
                self.set_last_error(format!("Глобальные горячие клавиши недоступны: {e}"));
                return;
            }
        }
        if let Some(ctx) = ctx {
            if !HOTKEY_HANDLER_INSTALLED.swap(true, Ordering::Relaxed) {
                let tx = self.hotkey_tx.clone();
                let ids = self.hotkey_ids.clone();
                let pressed = self.hotkey_pressed.clone();
                GlobalHotKeyEvent::set_event_handler(Some(Box::new(move |event: GlobalHotKeyEvent| {
                    if event.state != HotKeyState::Pressed {
                        if let Ok(mut map) = pressed.lock() {
                            map.insert(event.id, false);
                        }
                        return;
                    }
                    let already = {
                        let mut map = match pressed.lock() {
                            Ok(m) => m,
                            Err(_) => return,
                        };
                        let was = map.get(&event.id).copied().unwrap_or(false);
                        map.insert(event.id, true);
                        was
                    };
                    if already {
                        return;
                    }
                    let target = ids.lock().ok().and_then(|m| m.get(&event.id).copied());
                    if let Some(code) = target {
                        let _ = tx.try_send(code);
                    }
                    ctx.request_repaint();
                })));
            }
        }
    }

    fn register_all_hotkeys(&self) {
        let entries: Vec<(u8, String)> = {
            let inner = self.inner.lock().unwrap();
            let mut v: Vec<(u8, String)> = Vec::new();
            for (i, pad) in inner.config.pads.iter().enumerate() {
                if let Some(h) = &pad.hotkey {
                    v.push((i as u8, h.clone()));
                }
            }
            if let Some(h) = &inner.config.stop_hotkey {
                v.push((STOP_TARGET, h.clone()));
            }
            v
        };
        for (code, text) in entries {
            if let Err(e) = self.register_one(code, &text) {
                self.set_last_error(e);
            }
        }
    }

    fn register_one(&self, code: u8, text: &str) -> Result<(), String> {
        let parsed: HotKey = text.parse().map_err(|_| format!("Некорректная комбинация клавиш: {text}"))?;
        {
            let guard = self.hotkey_manager.lock().unwrap();
            let manager = guard.as_ref().ok_or_else(|| String::from("Глобальные горячие клавиши недоступны"))?;
            manager.register(parsed).map_err(|e| format!("Комбинация {text} занята системой или недоступна: {e}"))?;
        }
        self.hotkey_ids.lock().unwrap().insert(parsed.id, code);
        self.inner.lock().unwrap().registered.insert(code, parsed);
        Ok(())
    }

    pub fn register_preset_hotkeys(&self, binds: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
        for text in binds.values() {
            text.parse::<HotKey>().map_err(|_| format!("Некорректная комбинация клавиш: {text}"))?;
        }
        let old_codes: Vec<u8> = self.preset_hotkey_names.lock().unwrap().keys().copied().collect();
        for code in old_codes {
            self.unregister_code(code);
        }
        self.preset_hotkey_names.lock().unwrap().clear();
        let mut first_error: Option<String> = None;
        for (idx, (name, text)) in binds.iter().enumerate() {
            if idx > 150 {
                break;
            }
            let code = PRESET_CODE_BASE + idx as u8;
            match self.register_one(code, text) {
                Ok(()) => {
                    self.preset_hotkey_names.lock().unwrap().insert(code, name.clone());
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn drain_preset_hotkey_events(&self) -> Vec<String> {
        std::mem::take(&mut *self.preset_events.lock().unwrap())
    }

    pub(super) fn unregister_code(&self, code: u8) {
        let old = self.inner.lock().unwrap().registered.remove(&code);
        if let Some(hotkey) = old {
            self.hotkey_ids.lock().unwrap().retain(|_, c| *c != code);
            if let Some(manager) = self.hotkey_manager.lock().unwrap().as_ref() {
                let _ = manager.unregister(hotkey);
            }
        }
    }

    pub(super) fn set_last_error(&self, msg: String) {
        let mut inner = self.inner.lock().unwrap();
        if !msg.is_empty() {
            inner.last_error = msg;
        }
    }

    pub(super) fn set_pad_error(&self, pad: usize, msg: String) {
        let mut inner = self.inner.lock().unwrap();
        if pad < PAD_COUNT {
            inner.status[pad] = PadStatus::Failed(msg.clone());
        }
        inner.last_error = msg;
    }

    pub fn last_error(&self) -> String {
        self.inner.lock().unwrap().last_error.clone()
    }

    pub fn load_error(&self) -> String {
        self.inner.lock().unwrap().load_error.clone()
    }

    pub fn clear_last_error(&self) {
        self.inner.lock().unwrap().last_error.clear();
    }

    pub(super) fn request_save(&self, force: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.save_dirty = true;
            if force {
                inner.last_save = Instant::now();
            }
        }
        if force {
            self.config_dirty.store(true, Ordering::Relaxed);
        }
    }

    pub fn flush_save(&self) {
        self.config_dirty.store(true, Ordering::Relaxed);
        let mut inner = self.inner.lock().unwrap();
        inner.save_dirty = false;
        inner.last_save = Instant::now();
    }

    pub(super) fn maybe_debounced_save(&self) {
        let due = {
            let inner = self.inner.lock().unwrap();
            inner.save_dirty && inner.last_save.elapsed().as_millis() >= 1000
        };
        if due {
            self.flush_save();
        }
    }

    pub fn config_snapshot(&self) -> SoundpadConfig {
        self.inner.lock().unwrap().config.clone()
    }

    pub fn take_config_dirty(&self) -> bool {
        self.config_dirty.swap(false, Ordering::Relaxed)
    }

    pub fn master_gain_db(&self) -> f32 {
        self.inner.lock().unwrap().config.master_gain_db
    }

    pub fn pad_monitor(&self) -> bool {
        self.rt.pad_monitor.load(Ordering::Relaxed)
    }

    pub fn rt_state(&self) -> Arc<PadRtState> {
        self.rt.clone()
    }

    pub fn set_master_gain_db(&self, db: f32) {
        let db = clamp_gain_db(db);
        self.rt.master_gain_bits.store(db_to_linear(db).to_bits(), Ordering::Relaxed);
        self.inner.lock().unwrap().config.master_gain_db = db;
        self.request_save(true);
    }

    pub fn set_pad_monitor(&self, enabled: bool) {
        self.rt.pad_monitor.store(enabled, Ordering::Relaxed);
        self.inner.lock().unwrap().config.pad_monitor = enabled;
        self.request_save(true);
    }

    pub fn pad_snapshot(&self, pad: usize) -> PadSnapshot {
        let inner = self.inner.lock().unwrap();
        if pad >= PAD_COUNT {
            return PadSnapshot {
                index: pad,
                name: String::new(),
                path: None,
                gain_db: 0.0,
                color: [0, 0, 0],
                icon: String::new(),
                mode: PlayMode::Restart,
                hotkey: None,
                choke_group: 0,
                status: PadStatus::Empty,
                clip_seconds: None,
                active_voices: 0,
                source_rate: None,
                source_channels: None,
                progress: 0.0,
                playing: false,
            };
        }
        let cfg = &inner.config.pads[pad];
        let active = self.rt.tel_active[pad].load(Ordering::Relaxed);
        PadSnapshot {
            index: pad,
            name: cfg.name.clone(),
            path: cfg.path.clone(),
            gain_db: cfg.gain_db,
            color: cfg.color,
            icon: cfg.icon.clone(),
            mode: cfg.mode,
            hotkey: cfg.hotkey.clone(),
            choke_group: cfg.choke_group,
            status: inner.status[pad].clone(),
            clip_seconds: inner.clip_seconds[pad],
            active_voices: active,
            source_rate: inner.clip_source[pad].map(|c| c.0),
            source_channels: inner.clip_source[pad].map(|c| c.1),
            progress: f32::from_bits(self.rt.tel_progress[pad].load(Ordering::Relaxed)),
            playing: active > 0,
        }
    }

    pub fn active_mask(&self) -> [bool; PAD_COUNT] {
        let mut mask = [false; PAD_COUNT];
        for i in 0..PAD_COUNT { mask[i] = self.rt.tel_active[i].load(Ordering::Relaxed) > 0; }
        mask
    }

    pub fn any_active(&self) -> bool {
        self.rt.tel_active.iter().any(|a| a.load(Ordering::Relaxed) > 0)
    }

    pub fn total_active_voices(&self) -> u32 {
        self.rt.tel_voices.load(Ordering::Relaxed)
    }

    pub fn set_pad_name(&self, pad: usize, name: &str) -> Result<(), String> {
        check_pad(pad)?;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.config.pads[pad].name = truncate_chars(name.trim(), 48);
            if inner.config.pads[pad].name.is_empty() {
                inner.config.pads[pad].name = format!("Pad {}", pad + 1);
            }
        }
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_gain_db(&self, pad: usize, db: f32) -> Result<(), String> {
        check_pad(pad)?;
        let db = clamp_gain_db(db);
        self.rt.pad_gain_bits[pad].store(db_to_linear(db).to_bits(), Ordering::Relaxed);
        self.inner.lock().unwrap().config.pads[pad].gain_db = db;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_mode(&self, pad: usize, mode: PlayMode) -> Result<(), String> {
        check_pad(pad)?;
        self.inner.lock().unwrap().config.pads[pad].mode = mode;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_choke_group(&self, pad: usize, group: u8) -> Result<(), String> {
        check_pad(pad)?;
        let group = if group > 4 { 0 } else { group };
        self.inner.lock().unwrap().config.pads[pad].choke_group = group;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_color(&self, pad: usize, color: [u8; 3]) -> Result<(), String> {
        check_pad(pad)?;
        self.inner.lock().unwrap().config.pads[pad].color = color;
        self.request_save(true);
        Ok(())
    }

    pub fn set_pad_icon(&self, pad: usize, icon: &str) -> Result<(), String> {
        check_pad(pad)?;
        self.inner.lock().unwrap().config.pads[pad].icon = truncate_chars(icon.trim(), 4);
        self.request_save(true);
        Ok(())
    }

    pub fn pad_hotkey(&self, target: HotkeyTarget) -> Option<String> {
        let inner = self.inner.lock().unwrap();
        match target {
            HotkeyTarget::Pad(i) => inner.config.pads.get(i).and_then(|p| p.hotkey.clone()),
            HotkeyTarget::StopAll => inner.config.stop_hotkey.clone(),
        }
    }


    pub fn set_hotkey(&self, target: HotkeyTarget, value: Option<String>) -> Result<(), String> {
        let code = target.code();
        let text = value.and_then(|v| {
            let t = v.trim().to_string();
            if t.is_empty() { None } else { Some(t) }
        });
        let Some(text) = text else {
            self.unregister_code(code);
            {
                let mut inner = self.inner.lock().unwrap();
                match target {
                    HotkeyTarget::Pad(i) => inner.config.pads[i].hotkey = None,
                    HotkeyTarget::StopAll => inner.config.stop_hotkey = None,
                }
            }
            self.request_save(true);
            return Ok(());
        };
        let parsed: HotKey = text.parse().map_err(|_| format!("Некорректная комбинация клавиш: {text}"))?;
        let canonical = parsed.to_string();
        {
            let inner = self.inner.lock().unwrap();
            for (i, pad) in inner.config.pads.iter().enumerate() {
                if target == HotkeyTarget::Pad(i) {
                    continue;
                }
                if let Some(existing) = &pad.hotkey {
                    if existing.eq_ignore_ascii_case(&canonical) {
                        return Err(format!("Комбинация {canonical} уже назначена пэду {}", i + 1));
                    }
                }
            }
            if target != HotkeyTarget::StopAll {
                if let Some(existing) = &inner.config.stop_hotkey {
                    if existing.eq_ignore_ascii_case(&canonical) {
                        return Err(format!("Комбинация {canonical} уже назначена для Stop All"));
                    }
                }
            }
        }
        let old_hotkey = self.inner.lock().unwrap().registered.get(&code).cloned();
        if let Some(old) = &old_hotkey {
            if old.to_string().eq_ignore_ascii_case(&canonical) {
                return Ok(());
            }
        }
        self.register_one(code, &canonical)?;
        if let Some(old) = old_hotkey {
            let old_id = old.id;
            self.hotkey_ids.lock().unwrap().remove(&old_id);
            if let Some(manager) = self.hotkey_manager.lock().unwrap().as_ref() {
                let _ = manager.unregister(old);
            }
        }
        {
            let mut inner = self.inner.lock().unwrap();
            match target {
                HotkeyTarget::Pad(i) => inner.config.pads[i].hotkey = Some(canonical),
                HotkeyTarget::StopAll => inner.config.stop_hotkey = Some(canonical),
            }
        }
        self.request_save(true);
        Ok(())
    }

}

impl Drop for PadControl {
    fn drop(&mut self) {
        self.decode_shutdown.store(true, Ordering::Relaxed);
        if let Ok(slot) = self.decode_tx.get_mut() {
            drop(slot.take());
        }
        if let Ok(slot) = self.result_rx.get_mut() {
            drop(slot.take());
        }
        if let Ok(slot) = self.worker_handle.get_mut() {
            if let Some(handle) = slot.take() {
                let _ = handle.join();
            }
        }
    }
}
