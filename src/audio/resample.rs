use super::{BLOCK, IN_CAPACITY, OUT_CAPACITY, STAGE_CAPACITY, TARGET_FILL};
use crate::state::{Meters, SAMPLE_RATE};
use ringbuf::traits::{Consumer, Observer};
use ringbuf::HeapCons;
use rubato::audioadapter::{Adapter, AdapterMut};
use rubato::audioadapter_buffers::owned::InterleavedOwned;
use rubato::{Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn low_latency_sinc() -> SincInterpolationParameters {
    SincInterpolationParameters::new(64, WindowFunction::BlackmanHarris2)
}

pub(super) fn drift_step(rel: &mut f64, integral: &mut f64, fill: f64, target: f64) {
    let err = (fill - target).clamp(-1.0, 1.0);
    *integral = (*integral + err * 0.0004).clamp(-0.004, 0.004);
    let desired = (1.0 - (err * 0.003 + *integral)).clamp(0.995, 1.005);
    let delta = (desired - *rel).clamp(-0.00005, 0.00005);
    *rel += delta;
}

#[cfg(windows)]
mod mmcss {
    #[link(name = "avrt")]
    unsafe extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut std::ffi::c_void;
        fn AvRevertMmThreadCharacteristics(task_handle: *mut std::ffi::c_void) -> i32;
    }

    pub struct ProAudioThreadGuard {
        handle: Option<*mut std::ffi::c_void>,
        tried: bool,
    }

    impl ProAudioThreadGuard {
        pub fn new() -> Self {
            Self { handle: None, tried: false }
        }

        pub fn ensure(&mut self) {
            if self.tried {
                return;
            }
            self.tried = true;
            let name: Vec<u16> = "Pro Audio".chars().map(|c| c as u16).chain(std::iter::once(0)).collect();
            let mut index = 0u32;
            let handle = unsafe { AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index) };
            if !handle.is_null() {
                let _ = index;
                self.handle = Some(handle);
            }
        }

        pub fn release(&mut self) {
            if let Some(handle) = self.handle.take() {
                let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
            }
        }
    }

    impl Drop for ProAudioThreadGuard {
        fn drop(&mut self) {
            self.release();
        }
    }
}

#[cfg(windows)]
pub(super) use mmcss::ProAudioThreadGuard;

#[cfg(not(windows))]
struct ProAudioThreadGuard {
    tried: bool,
}

#[cfg(not(windows))]
impl ProAudioThreadGuard {
    pub fn new() -> Self {
        Self { tried: false }
    }

    pub fn ensure(&mut self) {
        if self.tried {
            return;
        }
        self.tried = true;
    }

    pub fn release(&mut self) {}
}

struct MonoRing {
    buf: Vec<f32>,
    head: usize,
    count: usize,
}

impl MonoRing {
    fn new(capacity: usize) -> Self {
        Self { buf: vec![0.0; capacity.max(1)], head: 0, count: 0 }
    }

    fn len(&self) -> usize {
        self.count
    }

    fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn push(&mut self, src: &[f32]) -> usize {
        let cap = self.buf.len();
        let mut done = 0usize;
        while done < src.len() && self.count < cap {
            let idx = (self.head + self.count) % cap;
            let take = (src.len() - done).min(cap - idx).min(cap - self.count);
            self.buf[idx..idx + take].copy_from_slice(&src[done..done + take]);
            self.count += take;
            done += take;
        }
        done
    }

    fn pop(&mut self, dst: &mut [f32]) -> usize {
        let cap = self.buf.len();
        let mut done = 0usize;
        while done < dst.len() && self.count > 0 {
            let take = (dst.len() - done).min(cap - self.head).min(self.count);
            dst[done..done + take].copy_from_slice(&self.buf[self.head..self.head + take]);
            self.head = (self.head + take) % cap;
            self.count -= take;
            done += take;
        }
        done
    }
}

pub(super) struct InputResampler {
    resampler: Async<f32>,
    in_buf: InterleavedOwned<f32>,
    out_buf: InterleavedOwned<f32>,
    staging: MonoRing,
    pull: Vec<f32>,
    rel: f64,
    integral: f64,
}

impl InputResampler {
    pub(super) fn new(in_rate: u32) -> Option<Self> {
        let ratio = f64::from(SAMPLE_RATE) / f64::from(in_rate.max(1));
        let params = low_latency_sinc();
        let resampler = Async::<f32>::new_sinc(ratio, 1.01, &params, BLOCK, 1, FixedAsync::Output).ok()?;
        let in_len = resampler.input_frames_max().max(512);
        let out_len = resampler.output_frames_max().max(BLOCK);
        Some(Self {
            resampler,
            in_buf: InterleavedOwned::new(0.0, 1, in_len),
            out_buf: InterleavedOwned::new(0.0, 1, out_len),
            staging: MonoRing::new(STAGE_CAPACITY),
            pull: vec![0.0; in_len],
            rel: 1.0,
            integral: 0.0,
        })
    }

    pub(super) fn process(&mut self, cons: &mut HeapCons<f32>, out: &mut [f32], meters: &Meters, err: &Arc<AtomicBool>) {
        let occupied = cons.occupied_len() + self.staging.len();
        drift_step(&mut self.rel, &mut self.integral, occupied as f64 / IN_CAPACITY as f64, TARGET_FILL);
        let _ = self.resampler.set_resample_ratio_relative(self.rel, false);
        let need = self.resampler.input_frames_next().min(self.pull.len());
        let mut attempts = 0usize;
        while self.staging.len() < need && attempts < 16 {
            attempts += 1;
            let want = (need - self.staging.len()).min(self.pull.len());
            if want == 0 {
                break;
            }
            let n = cons.pop_slice(&mut self.pull[..want]);
            if n == 0 {
                break;
            }
            self.staging.push(&self.pull[..n]);
        }
        let got = self.staging.pop(&mut self.pull[..need]);
        for i in got..need {
            self.pull[i] = 0.0;
        }
        if need > got {
            meters.voice_zero_samples.fetch_add((need - got) as u32, Ordering::Relaxed);
        }
        self.in_buf.copy_from_slice_to_channel(0, 0, &self.pull[..need]);
        match self.resampler.process_into_buffer(&self.in_buf, &mut self.out_buf, None) {
            Ok((_, produced)) => {
                let take = produced.min(out.len());
                self.out_buf.copy_from_channel_to_slice(0, 0, &mut out[..take]);
                for i in take..out.len() {
                    out[i] = 0.0;
                }
            }
            Err(_) => {
                out.fill(0.0);
                err.store(true, Ordering::Relaxed);
            }
        }
    }
}

pub(super) struct OutputResampler {
    resampler: Async<f32>,
    in_buf: InterleavedOwned<f32>,
    out_buf: InterleavedOwned<f32>,
    staging: MonoRing,
    leftover: MonoRing,
    pull: Vec<f32>,
    out_pull: Vec<f32>,
    rel: f64,
    integral: f64,
}

impl OutputResampler {
    pub(super) fn new(out_rate: u32) -> Option<Self> {
        let ratio = f64::from(out_rate.max(1)) / f64::from(SAMPLE_RATE);
        let params = low_latency_sinc();
        let resampler = Async::<f32>::new_sinc(ratio, 1.01, &params, BLOCK, 1, FixedAsync::Output).ok()?;
        let in_len = resampler.input_frames_max().max(512);
        let out_len = resampler.output_frames_max().max(BLOCK);
        Some(Self {
            resampler,
            in_buf: InterleavedOwned::new(0.0, 1, in_len),
            out_buf: InterleavedOwned::new(0.0, 1, out_len),
            staging: MonoRing::new(STAGE_CAPACITY),
            leftover: MonoRing::new(STAGE_CAPACITY),
            pull: vec![0.0; in_len],
            out_pull: vec![0.0; out_len],
            rel: 1.0,
            integral: 0.0,
        })
    }

    pub(super) fn fill(&mut self, cons: &mut HeapCons<f32>, dst: &mut [f32], drift_on: &Arc<AtomicBool>, err: &Arc<AtomicBool>) {
        let mut filled = 0usize;
        while filled < dst.len() {
            if !self.leftover.is_empty() {
                let n = self.leftover.pop(&mut dst[filled..]);
                filled += n;
                continue;
            }
            let occupied = cons.occupied_len() + self.staging.len();
            if drift_on.load(Ordering::Relaxed) {
                drift_step(&mut self.rel, &mut self.integral, occupied as f64 / OUT_CAPACITY as f64, TARGET_FILL);
                let _ = self.resampler.set_resample_ratio_relative(self.rel, false);
            } else if self.rel != 1.0 {
                let _ = self.resampler.set_resample_ratio_relative(1.0, false);
                self.rel = 1.0;
                self.integral = 0.0;
            }
            let need = self.resampler.input_frames_next().min(self.pull.len());
            let mut attempts = 0usize;
            while self.staging.len() < need && attempts < 16 {
                attempts += 1;
                let want = (need - self.staging.len()).min(self.pull.len());
                if want == 0 {
                    break;
                }
                let n = cons.pop_slice(&mut self.pull[..want]);
                if n == 0 {
                    break;
                }
                self.staging.push(&self.pull[..n]);
            }
            if self.staging.len() < need {
                break;
            }
            let got = self.staging.pop(&mut self.pull[..need]);
            self.in_buf.copy_from_slice_to_channel(0, 0, &self.pull[..got]);
            match self.resampler.process_into_buffer(&self.in_buf, &mut self.out_buf, None) {
                Ok((_, produced)) => {
                    let take = produced.min(self.out_pull.len());
                    self.out_buf.copy_from_channel_to_slice(0, 0, &mut self.out_pull[..take]);
                    self.leftover.push(&self.out_pull[..take]);
                }
                Err(_) => {
                    err.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
        dst[filled..].fill(0.0);
    }
}

