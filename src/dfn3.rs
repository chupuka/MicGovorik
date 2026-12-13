use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const DFN3_FRAME: usize = 480;
pub const DFN3_MODEL_URL: &str = "https://raw.githubusercontent.com/Rikorose/DeepFilterNet/main/models/DeepFilterNet3_onnx.tar.gz";

pub struct Dfn3Bridge {
    prod_in: HeapProd<f32>,
    cons_out: HeapCons<f32>,
    pub available: Arc<AtomicBool>,
    pub failed: Arc<AtomicBool>,
    atten_db_bits: Arc<AtomicU32>,
}

impl Dfn3Bridge {
    pub fn spawn(model_path: PathBuf) -> Self {
        let (prod_in, cons_in) = HeapRb::<f32>::new(DFN3_FRAME * 128).split();
        let (prod_out, cons_out) = HeapRb::<f32>::new(DFN3_FRAME * 128).split();
        let available = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let atten_db_bits = Arc::new(AtomicU32::new(100.0f32.to_bits()));
        let thread_available = available.clone();
        let thread_failed = failed.clone();
        let thread_atten = atten_db_bits.clone();
        std::thread::spawn(move || {
            run_engine(cons_in, prod_out, model_path, thread_available, thread_failed, thread_atten);
        });
        Self {
            prod_in,
            cons_out,
            available,
            failed,
            atten_db_bits,
        }
    }

    pub fn push_frame(&mut self, frame: &[f32; DFN3_FRAME]) -> bool {
        self.prod_in.push_slice(frame) == DFN3_FRAME
    }

    pub fn pop_frame(&mut self, frame: &mut [f32; DFN3_FRAME]) -> bool {
        self.cons_out.pop_slice(frame) == DFN3_FRAME
    }

    pub fn set_atten_db(&self, db: f32) {
        self.atten_db_bits.store(db.clamp(0.0, 100.0).to_bits(), Ordering::Relaxed);
    }
}

fn run_engine(mut cons_in: HeapCons<f32>, mut prod_out: HeapProd<f32>, model_path: PathBuf, available: Arc<AtomicBool>, failed: Arc<AtomicBool>, atten_db_bits: Arc<AtomicU32>) {
    let params = match df::tract::DfParams::new(model_path) {
        Ok(params) => params,
        Err(_) => {
            failed.store(true, Ordering::Relaxed);
            return;
        }
    };
    let runtime = df::tract::RuntimeParams::default_with_ch(1);
    let mut state = match df::tract::DfTract::new(params, &runtime) {
        Ok(state) => state,
        Err(_) => {
            failed.store(true, Ordering::Relaxed);
            return;
        }
    };
    available.store(true, Ordering::Relaxed);
    let mut frame = [0.0f32; DFN3_FRAME];
    let mut input = ndarray::Array2::<f32>::zeros((1, DFN3_FRAME));
    let mut output = ndarray::Array2::<f32>::zeros((1, DFN3_FRAME));
    loop {
        if cons_in.pop_slice(&mut frame) != DFN3_FRAME {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let atten_db = f32::from_bits(atten_db_bits.load(Ordering::Relaxed));
        state.set_atten_lim(atten_db);
        for (dst, src) in input.row_mut(0).iter_mut().zip(frame.iter()) {
            *dst = *src;
        }
        match state.process(input.view(), output.view_mut()) {
            Ok(_) => {
                let mut out_frame = [0.0f32; DFN3_FRAME];
                for (dst, src) in out_frame.iter_mut().zip(output.row(0).iter()) {
                    *dst = *src;
                }
                let _ = prod_out.push_slice(&out_frame);
            }
            Err(_) => {
                available.store(false, Ordering::Relaxed);
                failed.store(true, Ordering::Relaxed);
                return;
            }
        }
    }
}

pub fn start_model_download(state: Arc<AtomicU8>, percent: Arc<AtomicU32>) {
    std::thread::spawn(move || {
        state.store(1, Ordering::Relaxed);
        percent.store(0, Ordering::Relaxed);
        let result = download_model(&percent);
        match result {
            Ok(()) => {
                percent.store(100, Ordering::Relaxed);
                state.store(2, Ordering::Relaxed);
            }
            Err(()) => {
                state.store(3, Ordering::Relaxed);
            }
        }
    });
}

fn download_model(percent: &Arc<AtomicU32>) -> Result<(), ()> {
    let dir = crate::state::dfn3_dir_path();
    std::fs::create_dir_all(&dir).map_err(|_| ())?;
    let path = crate::state::dfn3_model_path();
    let tmp_path = path.with_extension("tar.gz.part");
    let response = ureq::get(DFN3_MODEL_URL).call().map_err(|_| ())?;
    let total: u64 = response.header("Content-Length").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let mut file = std::fs::File::create(&tmp_path).map_err(|_| ())?;
    let mut reader = response.into_reader();
    let mut buf = [0u8; 65536];
    let mut done: u64 = 0;
    loop {
        let read = reader.read(&mut buf).map_err(|_| ())?;
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read]).map_err(|_| ())?;
        done += read as u64;
        if total > 0 {
            percent.store(((done * 100) / total) as u32, Ordering::Relaxed);
        }
    }
    drop(file);
    std::fs::rename(&tmp_path, &path).map_err(|_| ())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dfn3_engine_processes_frames_when_model_present() {
        let path = crate::state::dfn3_model_path();
        if !path.is_file() {
            return;
        }
        let mut bridge = Dfn3Bridge::spawn(path);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !bridge.available.load(Ordering::Relaxed) {
            assert!(std::time::Instant::now() < deadline, "DFN3 engine did not become available");
            assert!(!bridge.failed.load(Ordering::Relaxed), "DFN3 engine failed to load");
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut frame = [0.0f32; DFN3_FRAME];
        for i in 0..DFN3_FRAME {
            frame[i] = 0.01 * ((i as f32) * 0.05).sin();
        }
        for _ in 0..12 {
            let _ = bridge.push_frame(&frame);
        }
        let mut out = [0.0f32; DFN3_FRAME];
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            if bridge.pop_frame(&mut out) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "DFN3 produced no output");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(out.iter().all(|s| s.is_finite()));
        bridge.set_atten_db(30.0);
    }
}

    #[test]
    fn dfn3_direct_probe() {
        let path = crate::state::dfn3_model_path();
        if !path.is_file() {
            return;
        }
        let params = df::tract::DfParams::new(path).expect("params load");
        let runtime = df::tract::RuntimeParams::default_with_ch(1);
        let mut state = df::tract::DfTract::new(params, &runtime).expect("tract init");
        let mut input = ndarray::Array2::<f32>::zeros((1, DFN3_FRAME));
        let mut output = ndarray::Array2::<f32>::zeros((1, DFN3_FRAME));
        for i in 0..DFN3_FRAME {
            input[[0, i]] = 0.01 * ((i as f32) * 0.05).sin();
        }
        let lsnr = state.process(input.view(), output.view_mut()).expect("process frame");
        assert!(lsnr.is_finite());
        assert!(output.iter().all(|s| s.is_finite()));
    }
