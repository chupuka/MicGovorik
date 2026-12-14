use global_hotkey::hotkey::HotKey;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

pub const PAD_COUNT: usize = 16;
pub const MAX_VOICES: usize = 8;
pub(super) const RT_CMD_CAP: usize = 128;
pub(super) const RETIRE_CAP: usize = 64;
pub(super) const DECODE_QUEUE_CAP: usize = 32;
pub(super) const RESULT_CAP: usize = 32;
pub(super) const HOTKEY_EVENT_CAP: usize = 64;
pub(super) const PENDING_RT_CAP: usize = 256;
pub(super) const STOP_TARGET: u8 = 16;
const PRESET_CODE_BASE: u8 = 100;
pub(super) const PALETTE: [[u8; 3]; 16] = [
    [248, 113, 113], [251, 146, 60], [251, 191, 36], [74, 222, 128],
    [45, 212, 191], [56, 189, 248], [96, 165, 250], [167, 139, 250],
    [232, 121, 249], [244, 114, 182], [148, 163, 184], [52, 211, 153],
    [163, 230, 53], [250, 204, 21], [129, 140, 248], [45, 212, 191],
];

mod builtins;
pub mod myinstants;
mod control;
mod control_ops;
mod renderer;
mod storage;

#[cfg(test)]
mod tests;

pub use control::PadControl;
pub use renderer::{PadRenderer, PadRtState};
pub use storage::{decode_bytes, managed_download_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    Restart,
    Overlay,
}

impl Default for PlayMode {
    fn default() -> Self {
        Self::Restart
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PadConfig {
    pub name: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub color: [u8; 3],
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub mode: PlayMode,
    #[serde(default)]
    pub hotkey: Option<String>,
    #[serde(default)]
    pub choke_group: u8,
}

pub fn default_pad(index: usize) -> PadConfig {
    PadConfig {
        name: format!("Pad {}", index + 1),
        path: None,
        gain_db: 0.0,
        color: PALETTE[index % PALETTE.len()],
        icon: String::new(),
        mode: PlayMode::Restart,
        hotkey: None,
        choke_group: 0,
    }
}

pub(super) fn clamp_gain_db(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-30.0, 18.0) } else { 0.0 }
}

pub(super) fn check_pad(pad: usize) -> Result<(), String> {
    if pad >= PAD_COUNT { Err(String::from("Неверный номер пэда")) } else { Ok(()) }
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub fn normalize_hotkey(text: &str) -> Option<String> {
    normalize_hotkey_text(text)
}

pub(super) fn normalize_hotkey_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<HotKey>().ok().map(|h| h.to_string())
}

impl PadConfig {
    pub fn sanitized(mut self, index: usize) -> Self {
        let name = self.name.trim().to_string();
        self.name = if name.is_empty() {
            format!("Pad {}", index + 1)
        } else {
            truncate_chars(&name, 48)
        };
        self.gain_db = clamp_gain_db(self.gain_db);
        self.icon = truncate_chars(self.icon.trim(), 4);
        if self.choke_group > 4 {
            self.choke_group = 0;
        }
        self.hotkey = self.hotkey.and_then(|h| normalize_hotkey_text(&h));
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundpadConfig {
    #[serde(default)]
    pub pads: Vec<PadConfig>,
    #[serde(default)]
    pub master_gain_db: f32,
    #[serde(default)]
    pub pad_monitor: bool,
    #[serde(default)]
    pub stop_hotkey: Option<String>,
}

impl Default for SoundpadConfig {
    fn default() -> Self {
        Self {
            pads: (0..PAD_COUNT).map(default_pad).collect(),
            master_gain_db: 0.0,
            pad_monitor: false,
            stop_hotkey: None,
        }
    }
}

impl SoundpadConfig {
    pub fn sanitized(mut self) -> Self {
        self.pads = self.pads.into_iter().enumerate().map(|(i, p)| p.sanitized(i)).collect();
        while self.pads.len() < PAD_COUNT {
            let i = self.pads.len();
            self.pads.push(default_pad(i));
        }
        self.pads.truncate(PAD_COUNT);
        self.master_gain_db = clamp_gain_db(self.master_gain_db);
        self.stop_hotkey = self.stop_hotkey.and_then(|h| normalize_hotkey_text(&h));
        let mut seen: HashSet<String> = HashSet::new();
        for pad in self.pads.iter_mut() {
            if let Some(h) = pad.hotkey.take() {
                if seen.insert(h.clone()) {
                    pad.hotkey = Some(h);
                }
            }
        }
        if let Some(h) = self.stop_hotkey.take() {
            if seen.insert(h.clone()) {
                self.stop_hotkey = Some(h);
            }
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PadStatus {
    Empty,
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct PadSnapshot {
    pub index: usize,
    pub name: String,
    pub path: Option<PathBuf>,
    pub gain_db: f32,
    pub color: [u8; 3],
    pub icon: String,
    pub mode: PlayMode,
    pub hotkey: Option<String>,
    pub choke_group: u8,
    pub status: PadStatus,
    pub clip_seconds: Option<f32>,
    pub active_voices: u32,
    pub source_rate: Option<u32>,
    pub source_channels: Option<u16>,
    pub progress: f32,
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotkeyTarget {
    Pad(usize),
    StopAll,
}

impl HotkeyTarget {
    pub fn code(self) -> u8 {
        match self {
            Self::Pad(i) => i.min(PAD_COUNT - 1) as u8,
            Self::StopAll => STOP_TARGET,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        if code == STOP_TARGET {
            Some(Self::StopAll)
        } else if (code as usize) < PAD_COUNT {
            Some(Self::Pad(code as usize))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub enum RtCommand {
    LoadClip { pad: usize, clip: Arc<Vec<f32>> },
    UnloadClip { pad: usize },
    Play { pad: usize, mode: PlayMode, choke_group: u8, pad_gen: u64, stop_gen: u64 },
    StopPad { pad: usize, pad_gen: u64 },
    StopAll { stop_gen: u64 },
    PreviewClip { clip: Arc<Vec<f32>> },
    StopPreview,
}
