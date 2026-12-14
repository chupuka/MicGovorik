use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{SampleFormat, StreamConfig};

pub fn is_vbcable_input_device(name: &str) -> bool {
    let n = name.trim();
    n == "CABLE Input" || n.starts_with("CABLE Input (")
}

pub fn pick_vbcable_input(outputs: &[String]) -> Option<String> {
    outputs.iter().find(|n| is_vbcable_input_device(n.as_str())).cloned()
}

pub fn enumerate_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let mut inputs: Vec<String> = Vec::new();
    let mut outputs: Vec<String> = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for d in devices {
            let name = d.to_string();
            if !name.is_empty() && !inputs.contains(&name) {
                inputs.push(name);
            }
        }
    }
    if let Ok(devices) = host.output_devices() {
        for d in devices {
            let name = d.to_string();
            if !name.is_empty() && !outputs.contains(&name) {
                outputs.push(name);
            }
        }
    }
    (inputs, outputs)
}

fn find_named(mut devices: impl Iterator<Item = cpal::Device>, want: &str) -> Option<cpal::Device> {
    devices.find(|d| d.to_string() == want)
}

pub(super) fn find_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(want) = name {
        if let Ok(devices) = host.input_devices() {
            if let Some(d) = find_named(devices, want) {
                return Some(d);
            }
        }
    }
    host.default_input_device()
}

pub(super) fn find_main_output_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    let want = name?;
    host.output_devices().ok().and_then(|devices| find_named(devices, want))
}

pub(super) fn find_monitor_output_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    match name {
        Some(want) => host.output_devices().ok().and_then(|devices| find_named(devices, want)),
        None => None,
    }
}

fn device_key(dev: &cpal::Device) -> Option<String> {
    dev.id().ok().map(|i| format!("{i:?}"))
}

pub(super) fn same_endpoint(a: &cpal::Device, b: &cpal::Device) -> bool {
    match (device_key(a), device_key(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.to_string() == b.to_string(),
    }
}

fn format_rank(fmt: SampleFormat) -> u32 {
    match fmt {
        SampleFormat::F32 => 0,
        SampleFormat::I16 => 1,
        _ => 2,
    }
}

fn add_candidate(list: &mut Vec<(StreamConfig, SampleFormat)>, cfg: StreamConfig, fmt: SampleFormat) {
    if format_rank(fmt) >= 2 {
        return;
    }
    let same_buffer = |a: &cpal::BufferSize, b: &cpal::BufferSize| match (a, b) {
        (cpal::BufferSize::Default, cpal::BufferSize::Default) => true,
        (cpal::BufferSize::Fixed(x), cpal::BufferSize::Fixed(y)) => x == y,
        _ => false,
    };
    if list.iter().any(|(c, f)| c.channels == cfg.channels && c.sample_rate == cfg.sample_rate && *f == fmt && same_buffer(&c.buffer_size, &cfg.buffer_size)) {
        return;
    }
    list.push((cfg, fmt));
}

fn add_candidate_both(list: &mut Vec<(StreamConfig, SampleFormat)>, cfg: StreamConfig, fmt: SampleFormat) {
    let mut fixed = cfg.clone();
    fixed.buffer_size = cpal::BufferSize::Fixed(480);
    add_candidate(list, fixed, fmt);
    let mut fallback = cfg;
    fallback.buffer_size = cpal::BufferSize::Default;
    add_candidate(list, fallback, fmt);
}

fn config_candidates(ranges: Vec<cpal::SupportedStreamConfigRange>, default_cfg: Option<cpal::SupportedStreamConfig>) -> Vec<(StreamConfig, SampleFormat)> {
    let mut out: Vec<(StreamConfig, SampleFormat)> = Vec::new();
    if let Some(d) = default_cfg {
        add_candidate_both(&mut out, d.config(), d.sample_format());
    }
    let mut decorated: Vec<(u32, u32, u32, cpal::SupportedStreamConfigRange)> = Vec::new();
    for range in ranges {
        let fr = format_rank(range.sample_format());
        if fr >= 2 {
            continue;
        }
        let rate_rank = if range.contains_rate(48000) {
            0
        } else if range.contains_rate(44100) {
            1
        } else {
            2
        };
        let ch = range.channels();
        let ch_rank = if ch == 2 { 0 } else if ch == 1 { 1 } else { 2 };
        decorated.push((fr, rate_rank, ch_rank, range));
    }
    decorated.sort_by_key(|(a, b, c, _)| (*a, *b, *c));
    for (_, _, _, range) in decorated {
        let mut added = false;
        for rate in [48000u32, 44100u32] {
            if range.contains_rate(rate) {
                if let Some(s) = range.try_with_sample_rate(rate) {
                    add_candidate_both(&mut out, s.config(), s.sample_format());
                    added = true;
                }
            }
        }
        if !added {
            let rate = if 48000 < range.min_sample_rate() { range.min_sample_rate() } else { range.max_sample_rate() };
            if let Some(s) = range.try_with_sample_rate(rate) {
                add_candidate_both(&mut out, s.config(), s.sample_format());
            }
        }
    }
    out
}

pub(super) fn input_candidates(dev: &cpal::Device) -> Vec<(StreamConfig, SampleFormat)> {
    let ranges = dev.supported_input_configs().ok().map(|it| it.collect::<Vec<cpal::SupportedStreamConfigRange>>()).unwrap_or_default();
    let default_cfg = dev.default_input_config().ok();
    config_candidates(ranges, default_cfg)
}

pub(super) fn output_candidates(dev: &cpal::Device) -> Vec<(StreamConfig, SampleFormat)> {
    let ranges = dev.supported_output_configs().ok().map(|it| it.collect::<Vec<cpal::SupportedStreamConfigRange>>()).unwrap_or_default();
    let default_cfg = dev.default_output_config().ok();
    config_candidates(ranges, default_cfg)
}

