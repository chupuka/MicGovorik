use super::builtins::builtin_sound;
use super::control::PadControl;
use super::storage::{in_managed_dir, managed_sound_path, pick_audio_file, run_decode_worker, DecodeJob, DecodeResult, MAX_FILE_BYTES};
use super::{HotkeyTarget, PadStatus, PlayMode, RtCommand};
use super::{check_pad, default_pad, truncate_chars, PALETTE, DECODE_QUEUE_CAP, PENDING_RT_CAP, PAD_COUNT, RESULT_CAP, RETIRE_CAP, RT_CMD_CAP};
use crate::state::SAMPLE_RATE;
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};

impl PadControl {
    pub(super) fn ensure_worker(&self) {
        if self.decode_tx.lock().unwrap().is_some() {
            return;
        }
        if self.decode_shutdown.load(Ordering::Relaxed) {
            return;
        }
        let (job_tx, job_rx) = mpsc::sync_channel::<DecodeJob>(DECODE_QUEUE_CAP);
        let (res_tx, res_rx) = mpsc::sync_channel::<DecodeResult>(RESULT_CAP);
        *self.decode_tx.lock().unwrap() = Some(job_tx);
        *self.result_rx.lock().unwrap() = Some(res_rx);
        let shutdown = self.decode_shutdown.clone();
        let ctx = self.egui_ctx.clone();
        let handle = std::thread::spawn(move || {
            run_decode_worker(job_rx, res_tx, shutdown, ctx);
        });
        *self.worker_handle.lock().unwrap() = Some(handle);
    }

    pub(super) fn enqueue_decode(&self, pad: usize, generation: u64, path: &Path) -> Result<(), String> {
        self.enqueue_decode_flag(pad, generation, path, false)
    }

    fn enqueue_decode_flag(&self, pad: usize, generation: u64, path: &Path, assign_choke: bool) -> Result<(), String> {
        self.ensure_worker();
        let tx = self.decode_tx.lock().unwrap().clone().ok_or_else(|| String::from("Очередь декодирования недоступна"))?;
        tx.try_send(DecodeJob { pad, generation, path: path.to_path_buf(), assign_choke }).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => String::from("Очередь декодирования полна"),
            mpsc::TrySendError::Disconnected(_) => String::from("Фоновый декодер недоступен"),
        })
    }

    fn copy_to_managed(&self, source: &Path) -> Result<PathBuf, String> {
        crate::state::ensure_sounds_dir().map_err(|e| format!("Не удалось создать папку sounds: {e}"))?;
        if in_managed_dir(source) {
            return Ok(source.to_path_buf());
        }
        let managed = managed_sound_path(source);
        std::fs::copy(source, &managed).map_err(|e| format!("Не удалось скопировать звук в папку VoiceDSP\\sounds: {e}"))?;
        Ok(managed)
    }

    fn delete_managed_if_unused(&self, old: &Path) {
        if !in_managed_dir(old) {
            return;
        }
        let used = self.inner.lock().unwrap().config.pads.iter().any(|p| p.path.as_deref() == Some(old));
        if !used {
            let _ = std::fs::remove_file(old);
        }
    }

    pub fn import_file(&self, pad: usize, path: PathBuf) -> Result<(), String> {
        check_pad(pad)?;
        let meta = std::fs::metadata(&path).map_err(|e| format!("Файл недоступен: {} ({e})", path.display()))?;
        if !meta.is_file() {
            return Err(format!("Это не файл: {}", path.display()));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(String::from("Файл слишком большой (макс. 64 МБ)"));
        }
        let managed = self.copy_to_managed(&path)?;
        let old_path: Option<PathBuf>;
        let generation = self.import_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut inner = self.inner.lock().unwrap();
            old_path = inner.config.pads[pad].path.clone();
            let cfg = &mut inner.config.pads[pad];
            if cfg.name.is_empty() || cfg.name == format!("Pad {}", pad + 1) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let bare = stem.trim();
                        let stripped: String = {
                            let mut it = bare.chars();
                            let pre: String = it.by_ref().take(16).collect();
                            if pre.chars().count() == 16 && pre.chars().all(|c| c.is_ascii_hexdigit()) && it.clone().next() == Some('_') {
                                it.next();
                                it.collect()
                            } else {
                                bare.to_string()
                            }
                        };
                        cfg.name = truncate_chars(&stripped, 48);
                }
            }
            cfg.path = Some(managed.clone());
            inner.status[pad] = PadStatus::Loading;
        }
        self.request_save(true);
        if let Some(old) = &old_path {
            if old != &managed {
                self.delete_managed_if_unused(old);
            }
        }
        match self.enqueue_decode_flag(pad, generation, &managed, true) {
            Ok(()) => Ok(()),
            Err(msg) => {
                self.set_pad_error(pad, msg.clone());
                Err(msg)
            }
        }
    }

    pub fn pick_and_import(&self, pad: usize) -> Result<bool, String> {
        match pick_audio_file() {
            Some(path) => {
                self.import_file(pad, path)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub(super) fn apply_builtin(&self, pad: usize, stop_current: bool) {
        let (name, samples) = builtin_sound(pad);
        self.import_gen[pad].fetch_add(1, Ordering::Relaxed);
        let old_path: Option<PathBuf>;
        let generation = self.rt.pad_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        let seconds = samples.len() as f32 / SAMPLE_RATE as f32;
        {
            let mut inner = self.inner.lock().unwrap();
            old_path = inner.config.pads[pad].path.clone();
            let cfg = &mut inner.config.pads[pad];
            cfg.name = name.to_string();
            cfg.path = Some(PathBuf::from(format!("builtin:{pad}")));
            cfg.gain_db = 0.0;
            cfg.icon.clear();
            cfg.mode = PlayMode::Restart;
            cfg.choke_group = if seconds >= 2.0 { 1 } else { 0 };
            cfg.color = PALETTE[pad % PALETTE.len()];
            inner.clips[pad] = Some(samples.clone());
            inner.clip_seconds[pad] = Some(seconds);
            inner.clip_source[pad] = Some((SAMPLE_RATE, 1));
            inner.status[pad] = PadStatus::Ready;
        }
        self.rt.tel_active[pad].store(0, Ordering::Relaxed);
        self.rt.tel_progress[pad].store(0.0f32.to_bits(), Ordering::Relaxed);
        if stop_current {
            self.enqueue_rt(RtCommand::StopPad { pad, pad_gen: generation });
        }
        self.enqueue_rt(RtCommand::LoadClip { pad, clip: samples });
        self.request_save(true);
        if let Some(old) = &old_path {
            self.delete_managed_if_unused(old);
        }
    }

    pub fn reset_builtins(&self) {
        for pad in 0..8 {
            self.apply_builtin(pad, true);
        }
    }

    pub fn clear_pad(&self, pad: usize) -> Result<(), String> {
        check_pad(pad)?;
        self.import_gen[pad].fetch_add(1, Ordering::Relaxed);
        let old_path: Option<PathBuf>;
        let generation = self.rt.pad_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        self.unregister_code(pad as u8);
        {
            let mut inner = self.inner.lock().unwrap();
            old_path = inner.config.pads[pad].path.clone();
            inner.config.pads[pad] = default_pad(pad);
            inner.clips[pad] = None;
            inner.clip_seconds[pad] = None;
            inner.clip_source[pad] = None;
            inner.status[pad] = PadStatus::Empty;
        }
        self.rt.tel_active[pad].store(0, Ordering::Relaxed);
        self.rt.tel_progress[pad].store(0.0f32.to_bits(), Ordering::Relaxed);
        self.enqueue_rt(RtCommand::StopPad { pad, pad_gen: generation });
        self.enqueue_rt(RtCommand::UnloadClip { pad });
        self.request_save(true);
        if let Some(old) = &old_path {
            self.delete_managed_if_unused(old);
        }
        Ok(())
    }

    pub(super) fn enqueue_rt(&self, cmd: RtCommand) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.pending_rt.len() >= PENDING_RT_CAP {
                if let Some(pos) = inner.pending_rt.iter().position(|c| matches!(c, RtCommand::Play { .. } | RtCommand::StopPad { .. })) {
                    inner.pending_rt.remove(pos);
                } else {
                    inner.last_error = String::from("Очередь команд звука переполнена");
                    return;
                }
            }
            inner.pending_rt.push_back(cmd);
        }
        self.flush_rt();
    }

    fn flush_rt(&self) {
        let mut prod_guard = self.cmd_prod.lock().unwrap();
        let Some(prod) = prod_guard.as_mut() else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        while let Some(cmd) = inner.pending_rt.front() {
            match prod.try_push(cmd.clone()) {
                Ok(()) => {
                    inner.pending_rt.pop_front();
                }
                Err(_) => break,
            }
        }
    }

    pub fn preview(&self, clip: Arc<Vec<f32>>) {
        self.enqueue_rt(RtCommand::PreviewClip { clip });
    }

    pub fn stop_preview(&self) {
        self.enqueue_rt(RtCommand::StopPreview);
    }

    pub fn play(&self, pad: usize) -> Result<(), String> {
        check_pad(pad)?;
        let (mode, choke_group, ready) = {
            let inner = self.inner.lock().unwrap();
            (inner.config.pads[pad].mode, inner.config.pads[pad].choke_group, inner.clips[pad].is_some())
        };
        if !ready {
            let msg = format!("Пэд {} не загружен", pad + 1);
            self.set_last_error(msg.clone());
            return Err(msg);
        }
        let pad_gen = self.rt.pad_gen[pad].load(Ordering::Relaxed);
        let stop_gen = self.rt.stop_gen.load(Ordering::Relaxed);
        self.enqueue_rt(RtCommand::Play { pad, mode, choke_group, pad_gen, stop_gen });
        Ok(())
    }

    pub fn stop_pad(&self, pad: usize) {
        if pad >= PAD_COUNT {
            return;
        }
        let generation = self.rt.pad_gen[pad].fetch_add(1, Ordering::Relaxed) + 1;
        self.enqueue_rt(RtCommand::StopPad { pad, pad_gen: generation });
    }

    pub fn stop_all(&self) {
        for g in self.rt.pad_gen.iter() {
            g.fetch_add(1, Ordering::Relaxed);
        }
        let generation = self.rt.stop_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.enqueue_rt(RtCommand::StopAll { stop_gen: generation });
    }

    pub fn attach(&self) -> (HeapCons<RtCommand>, HeapProd<Arc<Vec<f32>>>) {
        let cmd_rb = HeapRb::<RtCommand>::new(RT_CMD_CAP);
        let (cmd_prod, cmd_cons) = cmd_rb.split();
        let retire_rb = HeapRb::<Arc<Vec<f32>>>::new(RETIRE_CAP);
        let (retire_prod, retire_cons) = retire_rb.split();
        *self.cmd_prod.lock().unwrap() = Some(cmd_prod);
        *self.retire_cons.lock().unwrap() = Some(retire_cons);
        self.rt.stop_gen.fetch_add(1, Ordering::Relaxed);
        for g in self.rt.pad_gen.iter() {
            g.fetch_add(1, Ordering::Relaxed);
        }
        for i in 0..PAD_COUNT {
            self.rt.tel_active[i].store(0, Ordering::Relaxed);
            self.rt.tel_progress[i].store(0.0f32.to_bits(), Ordering::Relaxed);
        }
        self.rt.tel_voices.store(0, Ordering::Relaxed);
        let clips: Vec<(usize, Arc<Vec<f32>>)> = {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_rt.clear();
            inner.clips.iter().enumerate().filter_map(|(i, c)| c.clone().map(|clip| (i, clip))).collect()
        };
        for (pad, clip) in clips {
            self.enqueue_rt(RtCommand::LoadClip { pad, clip });
        }
        self.flush_rt();
        (cmd_cons, retire_prod)
    }

    pub fn detach(&self) {
        *self.cmd_prod.lock().unwrap() = None;
        let _ = self.drain_retired();
        if let Some(mut cons) = self.retire_cons.lock().unwrap().take() {
            while cons.try_pop().is_some() {}
        }
        self.inner.lock().unwrap().pending_rt.clear();
        for i in 0..PAD_COUNT {
            self.rt.tel_active[i].store(0, Ordering::Relaxed);
            self.rt.tel_progress[i].store(0.0f32.to_bits(), Ordering::Relaxed);
        }
        self.rt.tel_voices.store(0, Ordering::Relaxed);
    }

    pub fn drain_retired(&self) -> usize {
        let mut cons_guard = self.retire_cons.lock().unwrap();
        let Some(cons) = cons_guard.as_mut() else {
            return 0;
        };
        let mut count = 0usize;
        while let Some(arc) = cons.try_pop() {
            drop(arc);
            count += 1;
        }
        count
    }

    pub fn poll(&self) {
        self.maybe_debounced_save();
        if let Some(rx) = self.hotkey_rx.lock().unwrap().as_ref() {
            let mut events: Vec<u8> = Vec::new();
            while let Ok(code) = rx.try_recv() {
                events.push(code);
            }
            for code in events {
                match HotkeyTarget::from_code(code) {
                    Some(HotkeyTarget::Pad(pad)) => {
                        let _ = self.play(pad);
                    }
                    Some(HotkeyTarget::StopAll) => self.stop_all(),
                    None => {
                        let preset_name = self.preset_hotkey_names.lock().unwrap().get(&code).cloned();
                        if let Some(preset_name) = preset_name {
                            self.preset_events.lock().unwrap().push(preset_name);
                        }
                    }
                }
            }
        }
        let results: Vec<DecodeResult> = match self.result_rx.lock().unwrap().as_ref() {
            Some(rx) => {
                let mut v = Vec::new();
                while let Ok(r) = rx.try_recv() {
                    v.push(r);
                }
                v
            }
            None => Vec::new(),
        };
        for res in results {
            if res.generation != self.import_gen[res.pad].load(Ordering::Relaxed) {
                continue;
            }
            match res.result {
                Ok(clip) => {
                    let seconds = clip.seconds;
                    let source = (clip.source_rate, clip.source_channels);
                    let warning = clip.warning.clone();
                    let samples = clip.samples.clone();
                    {
                        let mut inner = self.inner.lock().unwrap();
                        inner.clips[res.pad] = Some(samples.clone());
                        inner.clip_seconds[res.pad] = Some(seconds);
                        inner.clip_source[res.pad] = Some(source);
                        inner.status[res.pad] = PadStatus::Ready;
                        if res.assign_choke {
                            inner.config.pads[res.pad].choke_group = if seconds >= 2.0 { 1 } else { 0 };
                        }
                    }
                    if res.assign_choke {
                        self.request_save(true);
                    }
                    self.enqueue_rt(RtCommand::LoadClip { pad: res.pad, clip: samples });
                    if let Some(w) = warning {
                        self.set_last_error(w);
                    }
                }
                Err(msg) => {
                    self.set_pad_error(res.pad, msg);
                }
            }
        }
        self.flush_rt();
        self.drain_retired();
    }
}

