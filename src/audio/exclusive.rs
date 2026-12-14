    use super::{ceiling_sample, DEVICE_CEILING_DB};
    use super::resample::OutputResampler;
    use crate::state::db_to_linear;
    use ringbuf::HeapCons;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, DEVICE_STATE_ACTIVE, eRender, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator,
        MMDeviceEnumerator, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Threading::{
        AvSetMmThreadCharacteristicsW, CreateEventW, GetCurrentThread, SetThreadPriority, WaitForSingleObject, THREAD_PRIORITY_TIME_CRITICAL,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum ExKind {
        F32,
        I16,
        I24,
        I32,
    }

    #[derive(Debug)]
    struct ExInfo {
        rate: u32,
        channels: u16,
        kind: ExKind,
        label: String,
    }

    fn kind_label(kind: ExKind) -> &'static str {
        match kind {
            ExKind::F32 => "float32",
            ExKind::I16 => "pcm16",
            ExKind::I24 => "pcm24",
            ExKind::I32 => "pcm32",
        }
    }

    fn get_u16(v: &[u8], off: usize) -> u16 {
        u16::from_le_bytes([v[off], v[off + 1]])
    }

    fn get_u32(v: &[u8], off: usize) -> u32 {
        u32::from_le_bytes([v[off], v[off + 1], v[off + 2], v[off + 3]])
    }

    fn put_u16(v: &mut [u8], off: usize, x: u16) {
        v[off..off + 2].copy_from_slice(&x.to_le_bytes());
    }

    fn put_u32(v: &mut [u8], off: usize, x: u32) {
        v[off..off + 4].copy_from_slice(&x.to_le_bytes());
    }

    fn plain_format(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let bytes_per_sample = (bits / 8).max(1);
        let block_align = channels.saturating_mul(bytes_per_sample);
        let mut v = vec![0u8; 18];
        put_u16(&mut v, 0, tag);
        put_u16(&mut v, 2, channels);
        put_u32(&mut v, 4, rate);
        put_u32(&mut v, 8, rate.saturating_mul(u32::from(block_align)));
        put_u16(&mut v, 12, block_align);
        put_u16(&mut v, 14, bits);
        put_u16(&mut v, 16, 0);
        v
    }

    fn extensible_format(channels: u16, rate: u32, container_bits: u16, valid_bits: u16, is_float: bool) -> Vec<u8> {
        let bytes_per_sample = (container_bits / 8).max(1);
        let block_align = channels.saturating_mul(bytes_per_sample);
        let mut v = vec![0u8; 40];
        put_u16(&mut v, 0, 0xFFFE);
        put_u16(&mut v, 2, channels);
        put_u32(&mut v, 4, rate);
        put_u32(&mut v, 8, rate.saturating_mul(u32::from(block_align)));
        put_u16(&mut v, 12, block_align);
        put_u16(&mut v, 14, container_bits);
        put_u16(&mut v, 16, 22);
        put_u16(&mut v, 18, valid_bits);
        let mask: u32 = if channels == 1 {
            0x4
        } else if channels == 2 {
            0x3
        } else {
            0
        };
        put_u32(&mut v, 20, mask);
        let first: u32 = if is_float { 3 } else { 1 };
        v[24..28].copy_from_slice(&first.to_le_bytes());
        v[28] = 0x00;
        v[29] = 0x00;
        v[30] = 0x10;
        v[31] = 0x00;
        v[32] = 0x80;
        v[33] = 0x00;
        v[34] = 0x00;
        v[35] = 0xAA;
        v[36] = 0x00;
        v[37] = 0x38;
        v[38] = 0x9B;
        v[39] = 0x71;
        v
    }

    fn parse_format(bytes: &[u8]) -> Option<ExInfo> {
        if bytes.len() < 18 {
            return None;
        }
        let tag = get_u16(bytes, 0);
        let channels = get_u16(bytes, 2);
        let rate = get_u32(bytes, 4);
        let bits = get_u16(bytes, 14);
        if channels == 0 || rate == 0 {
            return None;
        }
        let kind = if tag == 0xFFFE {
            if bytes.len() < 40 {
                return None;
            }
            let first = get_u32(bytes, 24);
            if first == 3 {
                ExKind::F32
            } else if bits == 16 {
                ExKind::I16
            } else if bits == 24 {
                ExKind::I24
            } else if bits == 32 {
                ExKind::I32
            } else {
                return None;
            }
        } else if tag == 3 {
            ExKind::F32
        } else if bits == 16 {
            ExKind::I16
        } else if bits == 24 {
            ExKind::I24
        } else if bits == 32 {
            ExKind::I32
        } else {
            return None;
        };
        let label = format!("{} Гц · {} · {} кан.", rate, kind_label(kind), channels);
        Some(ExInfo {
            rate,
            channels,
            kind,
            label,
        })
    }

    fn friendly_name(device: &IMMDevice) -> Option<String> {
        unsafe {
            let store: IPropertyStore = device.OpenPropertyStore(STGM_READ).ok()?;
            let mut variant = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            let vt = variant.Anonymous.Anonymous.vt;
            let result = if vt == VT_LPWSTR {
                let pwsz = variant.Anonymous.Anonymous.Anonymous.pwszVal;
                if pwsz.0.is_null() {
                    None
                } else {
                    pwsz.to_string().ok()
                }
            } else {
                None
            };
            let _ = PropVariantClear(&mut variant);
            result
        }
    }

    fn thread_main(mut cons: HeapCons<f32>, endpoint_id: String, device_name: String, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>, tx: Sender<Result<(u32, String), String>>) {
        let mut task_index: u32 = 0;
        let mm_ok = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_index) }.is_ok();
        if !mm_ok {
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        }
        let hr_init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_ready = hr_init.0 == 0 || hr_init.0 == 1;
        macro_rules! fail {
            ($msg:expr) => {{
                if com_ready {
                    unsafe { CoUninitialize() };
                }
                let _ = tx.send(Err($msg));
                return;
            }};
        }
        let enumerator: IMMDeviceEnumerator = match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(v) => v,
            Err(e) => fail!(format!("CoCreateInstance MMDeviceEnumerator: {e}")),
        };
        let collection = match unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) } {
            Ok(v) => v,
            Err(e) => fail!(format!("EnumAudioEndpoints: {e}")),
        };
        let count = match unsafe { collection.GetCount() } {
            Ok(v) => v,
            Err(e) => fail!(format!("GetCount endpoints: {e}")),
        };
        let mut selected: Option<IMMDevice> = None;
        for i in 0..count {
            if stop.load(Ordering::Relaxed) {
                fail!(String::from("запуск Exclusive остановлен"));
            }
            let device = match unsafe { collection.Item(i) } {
                Ok(d) => d,
                Err(_) => continue,
            };
            let mut matched = false;
            if !endpoint_id.is_empty() {
                if let Ok(pwsz) = unsafe { device.GetId() } {
                    let id_str = unsafe { pwsz.to_string() }.unwrap_or_default();
                    unsafe { CoTaskMemFree(Some(pwsz.0 as *const c_void)); }
                    if id_str == endpoint_id {
                        matched = true;
                    }
                }
            }
            if !matched {
                if let Some(friendly) = friendly_name(&device) {
                    if friendly == device_name {
                        matched = true;
                    }
                }
            }
            if matched {
                selected = Some(device);
                break;
            }
        }
        let device = match selected {
            Some(d) => d,
            None => fail!(format!("endpoint «{device_name}» не найден в MMDeviceEnumerator")),
        };
        let client: IAudioClient = match unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) } {
            Ok(c) => c,
            Err(e) => fail!(format!("Activate IAudioClient: {e}")),
        };
        drop(device);
        drop(collection);
        drop(enumerator);
        let mut channels_hint: u16 = 2;
        let mut candidates: Vec<Vec<u8>> = Vec::new();
        if let Ok(mix_ptr) = unsafe { client.GetMixFormat() } {
            if !mix_ptr.is_null() {
                let total = 18usize + (unsafe { (*mix_ptr).cbSize } as usize);
                let bytes = unsafe { std::slice::from_raw_parts(mix_ptr as *const u8, total) }.to_vec();
                if let Some(info) = parse_format(&bytes) {
                    channels_hint = info.channels.max(1);
                }
                candidates.push(bytes);
                unsafe { CoTaskMemFree(Some(mix_ptr as *const c_void)); }
            }
        }
        for rate in [48000u32, 44100u32] {
            candidates.push(extensible_format(channels_hint, rate, 32, 32, true));
            candidates.push(extensible_format(channels_hint, rate, 32, 32, false));
            candidates.push(extensible_format(channels_hint, rate, 32, 24, false));
            candidates.push(plain_format(1, channels_hint, rate, 16));
            candidates.push(plain_format(1, channels_hint, rate, 32));
            candidates.push(plain_format(1, channels_hint, rate, 24));
        }
        let mut default_period: i64 = 0;
        let mut minimum_period: i64 = 0;
        let _ = unsafe { client.GetDevicePeriod(Some(&mut default_period), Some(&mut minimum_period)) };
        if default_period <= 0 {
            default_period = 100_000;
        }
        let mut chosen: Option<Vec<u8>> = None;
        let mut chosen_info: Option<ExInfo> = None;
        let mut last_err = String::from("нет поддерживаемых Exclusive форматов");
        for mut candidate in candidates {
            if stop.load(Ordering::Relaxed) {
                fail!(String::from("запуск Exclusive остановлен"));
            }
            let mut closest: *mut WAVEFORMATEX = std::ptr::null_mut();
            let hr = unsafe { client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, candidate.as_ptr() as *const WAVEFORMATEX, Some(&mut closest)) };
            if hr.0 == 1 {
                if !closest.is_null() {
                    let total = 18usize + (unsafe { (*closest).cbSize } as usize);
                    candidate = unsafe { std::slice::from_raw_parts(closest as *const u8, total) }.to_vec();
                    unsafe { CoTaskMemFree(Some(closest as *const c_void)); }
                } else {
                    continue;
                }
            } else if hr.0 != 0 {
                if !closest.is_null() {
                    unsafe { CoTaskMemFree(Some(closest as *const c_void)); }
                }
                last_err = format!("IsFormatSupported Exclusive: 0x{:08X}", hr.0 as u32);
                continue;
            }
            let info = match parse_format(&candidate) {
                Some(i) => i,
                None => continue,
            };
            match unsafe { client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, default_period, 0, candidate.as_ptr() as *const WAVEFORMATEX, None) } {
                Ok(()) => {
                    chosen = Some(candidate);
                    chosen_info = Some(info);
                    break;
                }
                Err(e) => {
                    last_err = format!("Initialize Exclusive: {e}");
                }
            }
        }
        let info = match (chosen, chosen_info) {
            (Some(_), Some(info)) => info,
            _ => fail!(last_err),
        };
        let event_handle: HANDLE = match unsafe { CreateEventW(None, false, false, windows::core::PCWSTR::null()) } {
            Ok(h) => h,
            Err(e) => fail!(format!("CreateEventW: {e}")),
        };
        if let Err(e) = unsafe { client.SetEventHandle(event_handle) } {
            let _ = unsafe { CloseHandle(event_handle) };
            fail!(format!("SetEventHandle: {e}"));
        }
        let render: IAudioRenderClient = match unsafe { client.GetService::<IAudioRenderClient>() } {
            Ok(r) => r,
            Err(e) => {
                let _ = unsafe { CloseHandle(event_handle) };
                fail!(format!("GetService IAudioRenderClient: {e}"));
            }
        };
        let mut buffer_frames = match unsafe { client.GetBufferSize() } {
            Ok(v) => v,
            Err(e) => {
                drop(render);
                let _ = unsafe { CloseHandle(event_handle) };
                fail!(format!("GetBufferSize: {e}"));
            }
        };
        if buffer_frames == 0 {
            buffer_frames = 480;
        }
        if let Err(e) = unsafe { client.Start() } {
            drop(render);
            let _ = unsafe { CloseHandle(event_handle) };
            fail!(format!("IAudioClient Start: {e}"));
        }
        let state_opt = OutputResampler::new(info.rate);
        let mut state = match state_opt {
            Some(s) => s,
            None => {
                let _ = unsafe { client.Stop() };
                drop(render);
                let _ = unsafe { CloseHandle(event_handle) };
                fail!(String::from("не удалось создать ресемплер Exclusive выхода"));
            }
        };
        let _ = tx.send(Ok((info.rate, info.label.clone())));
        let ceiling = db_to_linear(DEVICE_CEILING_DB);
        let drift_off = Arc::new(AtomicBool::new(false));
        let channels_usize = info.channels.max(1) as usize;
        let stride: usize = match info.kind {
            ExKind::F32 | ExKind::I32 => 4,
            ExKind::I16 => 2,
            ExKind::I24 => 3,
        };
        let mut tmp: Vec<f32> = vec![0.0; buffer_frames as usize];
        'render: loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let wait = unsafe { WaitForSingleObject(event_handle, 100) };
            if wait.0 == 0xFFFF_FFFFu32 {
                err_flag.store(true, Ordering::Relaxed);
                break;
            }
            if wait.0 != 0 {
                continue;
            }
            loop {
                let padding = match unsafe { client.GetCurrentPadding() } {
                    Ok(p) => p,
                    Err(_) => {
                        err_flag.store(true, Ordering::Relaxed);
                        break 'render;
                    }
                };
                let frames_avail = buffer_frames.saturating_sub(padding);
                if frames_avail == 0 {
                    break;
                }
                let buffer_ptr = match unsafe { render.GetBuffer(frames_avail) } {
                    Ok(p) => p,
                    Err(_) => {
                        err_flag.store(true, Ordering::Relaxed);
                        break 'render;
                    }
                };
                if buffer_ptr.is_null() {
                    err_flag.store(true, Ordering::Relaxed);
                    break 'render;
                }
                let frames_usize = (frames_avail as usize).min(tmp.len());
                state.fill(&mut cons, &mut tmp[..frames_usize], &drift_off, &err_flag);
                let dst = unsafe { std::slice::from_raw_parts_mut(buffer_ptr, frames_usize * channels_usize * stride) };
                for f in 0..frames_usize {
                    let v = ceiling_sample(tmp[f], ceiling);
                    for c in 0..channels_usize {
                        let base = (f * channels_usize + c) * stride;
                        match info.kind {
                            ExKind::F32 => {
                                dst[base..base + 4].copy_from_slice(&v.to_le_bytes());
                            }
                            ExKind::I16 => {
                                dst[base..base + 2].copy_from_slice(&((v * 32767.0) as i16).to_le_bytes());
                            }
                            ExKind::I24 => {
                                let s = (v * 8388607.0) as i32;
                                dst[base..base + 3].copy_from_slice(&s.to_le_bytes()[..3]);
                            }
                            ExKind::I32 => {
                                dst[base..base + 4].copy_from_slice(&((v * 2147483647.0) as i32).to_le_bytes());
                            }
                        }
                    }
                }
                if unsafe { render.ReleaseBuffer(frames_avail, 0) }.is_err() {
                    err_flag.store(true, Ordering::Relaxed);
                    break 'render;
                }
                if frames_usize < frames_avail as usize {
                    break;
                }
            }
        }
        let _ = unsafe { client.Stop() };
        drop(render);
        let _ = unsafe { CloseHandle(event_handle) };
        drop(client);
        if com_ready {
            unsafe { CoUninitialize() };
        }
    }

    pub fn try_start(endpoint_id: &str, device_name: &str, cons: HeapCons<f32>, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>) -> Result<(JoinHandle<()>, u32, String), String> {
        let (tx, rx) = channel::<Result<(u32, String), String>>();
        let endpoint_owned = endpoint_id.to_string();
        let name_owned = device_name.to_string();
        let err_thread = err_flag.clone();
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            thread_main(cons, endpoint_owned, name_owned, err_thread, stop_thread, tx);
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((rate, label))) => Ok((handle, rate, label)),
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(msg)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                let _ = handle.join();
                Err(String::from("таймаут запуска Exclusive"))
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn plain_pcm16_layout_and_parse() {
            let b = plain_format(1, 2, 48000, 16);
            assert_eq!(b.len(), 18);
            assert_eq!(get_u32(&b, 4), 48000);
            assert_eq!(get_u16(&b, 12), 4);
            assert_eq!(get_u16(&b, 14), 16);
            let info = parse_format(&b).unwrap();
            assert_eq!(info.rate, 48000);
            assert_eq!(info.channels, 2);
            assert_eq!(info.kind, ExKind::I16);
        }

        #[test]
        fn extensible_float_layout_and_parse() {
            let b = extensible_format(2, 48000, 32, 32, true);
            assert_eq!(b.len(), 40);
            assert_eq!(get_u16(&b, 0), 0xFFFE);
            assert_eq!(get_u16(&b, 16), 22);
            assert_eq!(get_u32(&b, 20), 3);
            assert_eq!(get_u32(&b, 24), 3);
            let info = parse_format(&b).unwrap();
            assert_eq!(info.kind, ExKind::F32);
            let pcm = extensible_format(2, 44100, 32, 32, false);
            assert_eq!(get_u32(&pcm, 24), 1);
            assert_eq!(parse_format(&pcm).unwrap().kind, ExKind::I32);
        }
    }
