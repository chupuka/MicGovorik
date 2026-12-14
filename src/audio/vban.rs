use super::resample::OutputResampler;
use ringbuf::HeapCons;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};

pub const CONFIG_KEY: &str = "vban://127.0.0.1:6980/MicGovorik";
pub const DISPLAY_NAME: &str = "VBAN -> Voicemeeter (127.0.0.1:6980)";
const TARGET: &str = "127.0.0.1:6980";
const STREAM_NAME: &[u8] = b"MicGovorik";
const SAMPLES_PER_PACKET: usize = 240;
const HEADER_LEN: usize = 28;
const PAYLOAD_LEN: usize = SAMPLES_PER_PACKET * 2 * 2;

pub fn is_vban_output(name: Option<&str>) -> bool {
    name == Some(CONFIG_KEY)
}

fn build_packet(buf: &mut [u8; 1024], mono: &[f32], frame_counter: u32) -> usize {
    buf[0..4].copy_from_slice(b"VBAN");
    buf[4] = 3;
    buf[5] = (SAMPLES_PER_PACKET - 1) as u8;
    buf[6] = 1;
    buf[7] = 1;
    for i in 0..16 {
        buf[8 + i] = 0;
    }
    buf[8..8 + STREAM_NAME.len()].copy_from_slice(STREAM_NAME);
    buf[24..28].copy_from_slice(&frame_counter.to_le_bytes());
    for i in 0..SAMPLES_PER_PACKET {
        let v = mono.get(i).copied().unwrap_or(0.0);
        let c = if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) };
        let s = (c * 32767.0) as i16;
        let base = HEADER_LEN + i * 4;
        buf[base..base + 2].copy_from_slice(&s.to_le_bytes());
        buf[base + 2..base + 4].copy_from_slice(&s.to_le_bytes());
    }
    HEADER_LEN + PAYLOAD_LEN
}

fn thread_main(mut cons: HeapCons<f32>, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>, tx: Sender<Result<(u32, String), String>>) {
    let mut task_index: u32 = 0;
    let mm_ok = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_index) }.is_ok();
    if !mm_ok {
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    }
    macro_rules! fail {
        ($msg:expr) => {{
            let _ = tx.send(Err($msg));
            return;
        }};
    }
    let socket = match UdpSocket::bind("127.0.0.1:0") {
        Ok(s) => s,
        Err(e) => fail!(format!("VBAN bind UDP: {e}")),
    };
    if let Err(e) = socket.set_nonblocking(true) {
        fail!(format!("VBAN set_nonblocking: {e}"));
    }
    let target_addr: std::net::SocketAddr = match TARGET.parse() {
        Ok(a) => a,
        Err(e) => fail!(format!("VBAN адрес {TARGET}: {e}")),
    };
    let state_opt = OutputResampler::new(48000);
    let mut state = match state_opt {
        Some(s) => s,
        None => fail!(String::from("не удалось создать ресемплер VBAN выхода")),
    };
    let _ = tx.send(Ok((48000, String::from("48000 Гц · pcm16 · 2 кан."))));
    let drift_off = Arc::new(AtomicBool::new(false));
    let mut tmp: Vec<f32> = vec![0.0; 480];
    let mut buf = [0u8; 1024];
    let mut frame_counter: u32 = 0;
    let mut next_tick = Instant::now() + Duration::from_millis(10);
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        state.fill(&mut cons, &mut tmp, &drift_off, &err_flag);
        for half in 0..2 {
            let len = build_packet(&mut buf, &tmp[half * SAMPLES_PER_PACKET..(half + 1) * SAMPLES_PER_PACKET], frame_counter);
            frame_counter = frame_counter.wrapping_add(1);
            match socket.send_to(&buf[..len], target_addr) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => {
                    err_flag.store(true, Ordering::Relaxed);
                }
            }
        }
        let now = Instant::now();
        if now < next_tick {
            std::thread::sleep(next_tick - now);
            next_tick += Duration::from_millis(10);
        } else {
            next_tick = now + Duration::from_millis(10);
        }
    }
}

pub fn try_start(cons: HeapCons<f32>, err_flag: Arc<AtomicBool>, stop: Arc<AtomicBool>) -> Result<(JoinHandle<()>, u32, String), String> {
    let (tx, rx) = channel::<Result<(u32, String), String>>();
    let err_thread = err_flag.clone();
    let stop_thread = stop.clone();
    let handle = std::thread::spawn(move || {
        thread_main(cons, err_thread, stop_thread, tx);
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
            Err(String::from("таймаут запуска VBAN"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_header_and_payload() {
        let mut buf = [0u8; 1024];
        let mut mono = vec![0.5f32; SAMPLES_PER_PACKET];
        mono[0] = 1.5;
        mono[1] = -1.5;
        mono[2] = f32::NAN;
        let len = build_packet(&mut buf, &mono, 0x01020304);
        assert_eq!(len, 988);
        assert_eq!(&buf[0..4], b"VBAN");
        assert_eq!(buf[4], 3);
        assert_eq!(buf[5], 239);
        assert_eq!(buf[6], 1);
        assert_eq!(buf[7], 1);
        assert_eq!(&buf[8..18], b"MicGovorik");
        assert_eq!(&buf[18..24], &[0u8; 6]);
        assert_eq!(u32::from_le_bytes(buf[24..28].try_into().unwrap()), 0x01020304);
        let s0 = i16::from_le_bytes(buf[28..30].try_into().unwrap());
        let s1 = i16::from_le_bytes(buf[32..34].try_into().unwrap());
        let s2 = i16::from_le_bytes(buf[36..38].try_into().unwrap());
        let s3 = i16::from_le_bytes(buf[40..42].try_into().unwrap());
        assert_eq!(s0, 32767);
        assert_eq!(s1, -32767);
        assert_eq!(s2, 0);
        assert_eq!(s3, 16383);
    }

    #[test]
    fn sender_thread_emits_udp_packets() {
        let Ok(listener) = UdpSocket::bind("127.0.0.1:6980") else {
            return;
        };
        listener.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let rb = ringbuf::HeapRb::<f32>::new(4800);
        let (mut prod, cons) = rb.split();
        use ringbuf::traits::{Producer, Split};
        let stop = Arc::new(AtomicBool::new(false));
        let err = Arc::new(AtomicBool::new(false));
        let (handle, rate, _label) = try_start(cons, err.clone(), stop.clone()).unwrap();
        assert_eq!(rate, 48000);
        let _ = prod.push_slice(&vec![0.5f32; 9600]);
        let mut buf = [0u8; 2048];
        let (n, _addr) = listener.recv_from(&mut buf).unwrap();
        assert_eq!(n, 988);
        assert_eq!(&buf[0..4], b"VBAN");
        assert_eq!(buf[4], 3);
        assert_eq!(buf[5], 239);
        assert_eq!(buf[6], 1);
        assert_eq!(buf[7], 1);
        assert_eq!(&buf[8..18], b"MicGovorik");
        let counter0 = u32::from_le_bytes(buf[24..28].try_into().unwrap());
        let (n2, _addr2) = listener.recv_from(&mut buf).unwrap();
        assert_eq!(n2, 988);
        let counter1 = u32::from_le_bytes(buf[24..28].try_into().unwrap());
        assert_eq!(counter1, counter0.wrapping_add(1));
        let mut nonzero_packets = 0usize;
        let mut first_nonzero_sample: i16 = 0;
        for _ in 0..40 {
            let (n, _a) = listener.recv_from(&mut buf).unwrap();
            assert_eq!(n, 988);
            for off in (28..988).step_by(2) {
                let s = i16::from_le_bytes(buf[off..off + 2].try_into().unwrap());
                if s != 0 {
                    nonzero_packets += 1;
                    first_nonzero_sample = s;
                    break;
                }
            }
            if nonzero_packets > 0 {
                break;
            }
        }
        assert!(nonzero_packets > 0);
        assert!(first_nonzero_sample.abs() > 0);

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();
    }

    #[test]
    fn vban_config_key_matches() {
        assert!(is_vban_output(Some(CONFIG_KEY)));
        assert!(!is_vban_output(Some("CABLE Input")));
        assert!(!is_vban_output(None));
    }
}
