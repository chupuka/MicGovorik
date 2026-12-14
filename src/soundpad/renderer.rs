use super::{MAX_VOICES, PAD_COUNT, PlayMode, RtCommand};
use ringbuf::traits::{Consumer, Producer};
use ringbuf::{HeapCons, HeapProd};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub struct PadRtState {
    pub(super) pad_gain_bits: [AtomicU32; PAD_COUNT],
    pub(super) master_gain_bits: AtomicU32,
    pub(super) pad_monitor: AtomicBool,
    pub(super) stop_gen: AtomicU64,
    pub(super) pad_gen: [AtomicU64; PAD_COUNT],
    pub(super) tel_active: [AtomicU32; PAD_COUNT],
    pub(super) tel_progress: [AtomicU32; PAD_COUNT],
    pub(super) tel_voices: AtomicU32,
}

impl PadRtState {
    pub fn master_gain_linear(&self) -> f32 {
        f32::from_bits(self.master_gain_bits.load(Ordering::Relaxed))
    }

    pub fn pad_gain_linear(&self, pad: usize) -> f32 {
        if pad >= PAD_COUNT {
            return 0.0;
        }
        f32::from_bits(self.pad_gain_bits[pad].load(Ordering::Relaxed))
    }

    pub fn pad_monitor(&self) -> bool {
        self.pad_monitor.load(Ordering::Relaxed)
    }

    pub fn stop_generation(&self) -> u64 {
        self.stop_gen.load(Ordering::Relaxed)
    }

    pub fn pad_generation(&self, pad: usize) -> u64 {
        if pad >= PAD_COUNT {
            return 0;
        }
        self.pad_gen[pad].load(Ordering::Relaxed)
    }
}


pub(super) enum PendingClip {
    Clip(Arc<Vec<f32>>),
    Unload,
}

struct Voice {
    clip: Option<Arc<Vec<f32>>>,
    pos: usize,
    pad: usize,
    tick: u64,
    pad_gen: u64,
    stop_gen: u64,
    choke_group: u8,
    fade_out: u32,
    finished: bool,
    is_preview: bool,
}

impl Voice {
    fn empty() -> Self {
        Self { clip: None, pos: 0, pad: 0, tick: 0, pad_gen: 0, stop_gen: 0, choke_group: 0, fade_out: 0, finished: false, is_preview: false }
    }
}

pub struct PadRenderer {
    rt: Arc<PadRtState>,
    cmd_cons: HeapCons<RtCommand>,
    retire_prod: HeapProd<Arc<Vec<f32>>>,
    voices: [Voice; MAX_VOICES],
    pub(super) bank: [Option<Arc<Vec<f32>>>; PAD_COUNT],
    pub(super) pending: [Option<PendingClip>; PAD_COUNT],
    retained: [Option<Arc<Vec<f32>>>; PAD_COUNT],
    pub(super) suspended: Option<RtCommand>,
    tick: u64,
}

impl PadRenderer {
    pub fn new(rt: Arc<PadRtState>, cmd_cons: HeapCons<RtCommand>, retire_prod: HeapProd<Arc<Vec<f32>>>) -> Self {
        Self {
            rt,
            cmd_cons,
            retire_prod,
            voices: std::array::from_fn(|_| Voice::empty()),
            bank: std::array::from_fn(|_| None),
            pending: std::array::from_fn(|_| None),
            retained: std::array::from_fn(|_| None),
            suspended: None,
            tick: 0,
        }
    }

    pub(super) fn stash(&mut self, arc: Arc<Vec<f32>>) -> Option<Arc<Vec<f32>>> {
        match self.retire_prod.try_push(arc) {
            Ok(()) => None,
            Err(back) => {
                for slot in self.retained.iter_mut() {
                    if slot.is_none() {
                        *slot = Some(back);
                        return None;
                    }
                }
                Some(back)
            }
        }
    }

    fn flush_retained(&mut self) {
        let mut moved = 0usize;
        for slot in self.retained.iter_mut() {
            if moved >= 4 {
                break;
            }
            if let Some(arc) = slot.take() {
                match self.retire_prod.try_push(arc) {
                    Ok(()) => moved += 1,
                    Err(back) => {
                        *slot = Some(back);
                        break;
                    }
                }
            }
        }
    }

    fn release_voice(&mut self, index: usize) -> bool {
        if let Some(arc) = self.voices[index].clip.take() {
            match self.stash(arc) {
                None => true,
                Some(back) => {
                    self.voices[index].clip = Some(back);
                    self.voices[index].finished = true;
                    false
                }
            }
        } else {
            true
        }
    }

    fn kill_pad_voices(&mut self, pad: usize) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && self.voices[i].pad == pad {
                let _ = self.release_voice(i);
            }
        }
    }

    fn kill_all_voices(&mut self) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() {
                let _ = self.release_voice(i);
            }
        }
    }

    fn kill_preview_voices(&mut self) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && self.voices[i].is_preview {
                let _ = self.release_voice(i);
            }
        }
    }

    fn try_store_pending(&mut self, pad: usize, clip: Arc<Vec<f32>>) -> Result<(), Arc<Vec<f32>>> {
        if let Some(old) = self.pending[pad].take() {
            match old {
                PendingClip::Clip(old_arc) => {
                    if let Some(back) = self.stash(old_arc) {
                        self.pending[pad] = Some(PendingClip::Clip(back));
                        return Err(clip);
                    }
                }
                PendingClip::Unload => {}
            }
        }
        self.pending[pad] = Some(PendingClip::Clip(clip));
        Ok(())
    }

    fn try_handle_load(&mut self, pad: usize, clip: Arc<Vec<f32>>) -> Result<(), RtCommand> {
        if pad >= PAD_COUNT {
            return match self.stash(clip) {
                None => Ok(()),
                Some(back) => Err(RtCommand::LoadClip { pad, clip: back }),
            };
        }
        match self.try_store_pending(pad, clip) {
            Ok(()) => {
                self.retry_pending_pad(pad);
                Ok(())
            }
            Err(back) => Err(RtCommand::LoadClip { pad, clip: back }),
        }
    }

    fn try_handle_unload(&mut self, pad: usize) -> Result<(), RtCommand> {
        if pad >= PAD_COUNT {
            return Ok(());
        }
        let mut blocked = false;
        if let Some(old) = self.pending[pad].take() {
            match old {
                PendingClip::Clip(arc) => match self.stash(arc) {
                    None => {}
                    Some(back) => {
                        self.pending[pad] = Some(PendingClip::Clip(back));
                        blocked = true;
                    }
                },
                PendingClip::Unload => {}
            }
        }
        if blocked {
            return Err(RtCommand::UnloadClip { pad });
        }
        self.pending[pad] = Some(PendingClip::Unload);
        self.retry_pending_pad(pad);
        Ok(())
    }

    fn try_execute(&mut self, cmd: RtCommand) -> Result<(), RtCommand> {
        match cmd {
            RtCommand::LoadClip { pad, clip } => self.try_handle_load(pad, clip),
            RtCommand::UnloadClip { pad } => self.try_handle_unload(pad),
            RtCommand::Play { pad, mode, choke_group, pad_gen, stop_gen } => {
                if stop_gen != self.rt.stop_generation() {
                    return Ok(());
                }
                if pad >= PAD_COUNT {
                    return Ok(());
                }
                if pad_gen != self.rt.pad_generation(pad) {
                    return Ok(());
                }
                if self.pending[pad].is_some() {
                    return Err(RtCommand::Play { pad, mode, choke_group, pad_gen, stop_gen });
                }
                self.spawn_voice(pad, mode, choke_group, pad_gen, stop_gen);
                Ok(())
            }
            RtCommand::StopPad { pad, pad_gen } => {
                if pad < PAD_COUNT && pad_gen == self.rt.pad_generation(pad) {
                    self.kill_pad_voices(pad);
                }
                Ok(())
            }
            RtCommand::PreviewClip { clip } => {
                if clip.is_empty() {
                    return Ok(());
                }
                self.kill_preview_voices();
                let mut selected: Option<usize> = None;
                for (i, voice) in self.voices.iter().enumerate() {
                    if voice.clip.is_none() {
                        selected = Some(i);
                        break;
                    }
                }
                let Some(index) = selected else {
                    return Ok(());
                };
                self.tick += 1;
                self.voices[index] = Voice {
                    clip: Some(clip),
                    pos: 0,
                    pad: PAD_COUNT,
                    tick: self.tick,
                    pad_gen: 0,
                    stop_gen: self.rt.stop_generation(),
                    choke_group: 0,
                    fade_out: 0,
                    finished: false,
                    is_preview: true,
                };
                Ok(())
            }
            RtCommand::StopPreview => {
                self.kill_preview_voices();
                Ok(())
            }
            RtCommand::StopAll { stop_gen } => {
                if stop_gen == self.rt.stop_generation() {
                    self.kill_all_voices();
                }
                Ok(())
            }
        }
    }

    fn retry_all_pending(&mut self) {
        for pad in 0..PAD_COUNT {
            self.retry_pending_pad(pad);
        }
    }

    fn retry_pending_pad(&mut self, pad: usize) {
        let Some(pending) = self.pending[pad].take() else {
            return;
        };
        match pending {
            PendingClip::Clip(new_clip) => {
                if let Some(old) = self.bank[pad].take() {
                    match self.stash(old) {
                        None => {
                            self.bank[pad] = Some(new_clip);
                        }
                        Some(back) => {
                            self.bank[pad] = Some(back);
                            self.pending[pad] = Some(PendingClip::Clip(new_clip));
                        }
                    }
                } else {
                    self.bank[pad] = Some(new_clip);
                }
            }
            PendingClip::Unload => {
                if let Some(old) = self.bank[pad].take() {
                    match self.stash(old) {
                        None => {}
                        Some(back) => {
                            self.bank[pad] = Some(back);
                            self.pending[pad] = Some(PendingClip::Unload);
                        }
                    }
                }
            }
        }
    }

    fn spawn_voice(&mut self, pad: usize, mode: PlayMode, choke_group: u8, pad_gen: u64, stop_gen: u64) {
        if pad >= PAD_COUNT {
            return;
        }
        let Some(clip) = self.bank[pad].clone() else {
            return;
        };
        if clip.is_empty() {
            return;
        }
        if mode == PlayMode::Restart {
            self.kill_pad_voices(pad);
        }
        if choke_group > 0 {
            for voice in self.voices.iter_mut() {
                if voice.clip.is_some() && voice.pad != pad && voice.choke_group == choke_group && !voice.finished {
                    voice.fade_out = 480;
                }
            }
        }
        let mut selected: Option<usize> = None;
        for (i, voice) in self.voices.iter().enumerate() {
            if voice.clip.is_none() {
                selected = Some(i);
                break;
            }
        }
        if selected.is_none() {
            let mut best_key: Option<(bool, u64)> = None;
            for (i, voice) in self.voices.iter().enumerate() {
                if voice.clip.is_some() {
                    let key = (voice.finished, voice.tick);
                    let better = match best_key {
                        None => true,
                        Some(b) => (key.0 && !b.0) || (key.0 == b.0 && key.1 < b.1),
                    };
                    if better {
                        best_key = Some(key);
                        selected = Some(i);
                    }
                }
            }
        }
        let Some(index) = selected else {
            return;
        };
        if self.voices[index].clip.is_some() && !self.release_voice(index) {
            return;
        }
        self.tick += 1;
        self.voices[index] = Voice {
            clip: Some(clip),
            pos: 0,
            pad,
            tick: self.tick,
            pad_gen,
            stop_gen,
            choke_group,
            fade_out: 0,
            finished: false,
            is_preview: false,
        };
    }

    fn drain_commands(&mut self) {
        let mut budget = 64usize;
        loop {
            if let Some(cmd) = self.suspended.take() {
                match self.try_execute(cmd) {
                    Ok(()) => continue,
                    Err(cmd) => {
                        self.suspended = Some(cmd);
                        break;
                    }
                }
            }
            if budget == 0 {
                break;
            }
            let Some(cmd) = self.cmd_cons.try_pop() else {
                break;
            };
            budget -= 1;
            if let Err(cmd) = self.try_execute(cmd) {
                self.suspended = Some(cmd);
                break;
            }
        }
    }

    fn sweep_finished(&mut self) {
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && self.voices[i].finished {
                let _ = self.release_voice(i);
            }
        }
    }

    fn sweep_stale_generations(&mut self) {
        let stop_now = self.rt.stop_generation();
        for i in 0..MAX_VOICES {
            if self.voices[i].clip.is_some() && !self.voices[i].finished {
                let stale = self.voices[i].stop_gen != stop_now || self.voices[i].pad_gen != self.rt.pad_generation(self.voices[i].pad);
                if stale {
                    let _ = self.release_voice(i);
                }
            }
        }
    }

    fn update_telemetry(&self) {
        let mut total = 0u32;
        for pad in 0..PAD_COUNT {
            let mut count = 0u32;
            let mut best_tick = 0u64;
            let mut progress = 0.0f32;
            for voice in self.voices.iter() {
                if voice.clip.is_some() && !voice.finished && !voice.is_preview && voice.pad == pad {
                    count += 1;
                    if voice.tick >= best_tick {
                        best_tick = voice.tick;
                        if let Some(clip) = &voice.clip {
                            if !clip.is_empty() {
                                progress = (voice.pos as f32 / clip.len() as f32).clamp(0.0, 1.0);
                            }
                        }
                    }
                }
            }
            self.rt.tel_active[pad].store(count, Ordering::Relaxed);
            self.rt.tel_progress[pad].store(progress.to_bits(), Ordering::Relaxed);
            total += count;
        }
        self.rt.tel_voices.store(total, Ordering::Relaxed);
    }

    pub fn render_block(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        self.flush_retained();
        self.retry_all_pending();
        self.drain_commands();
        self.sweep_stale_generations();
        self.retry_all_pending();
        self.sweep_finished();
        let master = self.rt.master_gain_linear();
        let mut gains = [0.0f32; PAD_COUNT];
        for i in 0..PAD_COUNT {
            gains[i] = self.rt.pad_gain_linear(i) * master;
        }
        for voice in self.voices.iter_mut() {
            let Some(clip) = voice.clip.as_ref() else {
                continue;
            };
            if voice.finished || clip.is_empty() {
                continue;
            }
            let gain = if voice.is_preview { master } else { gains[voice.pad] };
            let start = voice.pos.min(clip.len());
            let n = out.len().min(clip.len() - start);
            let fading = voice.fade_out > 0;
            if n > 0 && gain != 0.0 {
                for i in 0..n {
                    let mut factor = 1.0f32;
                    if voice.fade_out > 0 {
                        factor = voice.fade_out as f32 / 480.0;
                        voice.fade_out -= 1;
                    }
                    out[i] += clip[start + i] * gain * factor;
                }
            } else if fading {
                voice.fade_out = voice.fade_out.saturating_sub(n as u32);
            }
            voice.pos = start + n;
            if voice.pos >= clip.len() || (fading && voice.fade_out == 0) {
                voice.finished = true;
            }
        }
        self.sweep_finished();
        self.update_telemetry();
    }
}

