use super::*;
    use super::storage::{decode_file, resample_to_48k, run_decode_worker, DecodeJob, DecodeResult};
    use crate::state::db_to_linear;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::sync::atomic::Ordering as AtomicOrdering;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("micgovorik-soundpad-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_control(name: &str) -> (Arc<PadControl>, PadRenderer, PathBuf) {
        let path = temp_dir().join(format!("{name}.json"));
        let control = PadControl::with_config(None, SoundpadConfig::default(), false);
        let (cmd_cons, retire_prod) = control.attach();
        let renderer = PadRenderer::new(control.rt_state(), cmd_cons, retire_prod);
        (control, renderer, path)
    }

    fn push_load(control: &PadControl, pad: usize, samples: Vec<f32>) {
        let clip = Arc::new(samples);
        {
            let mut inner = control.inner.lock().unwrap();
            inner.clips[pad] = Some(clip.clone());
        }
        control.enqueue_rt(RtCommand::LoadClip { pad, clip });
    }

    fn saturate_retire(renderer: &mut PadRenderer) {
        for _ in 0..1000 {
            let arc = Arc::new(vec![9.0f32]);
            if renderer.stash(arc).is_some() {
                break;
            }
        }
    }

    fn drain_and_render(control: &PadControl, renderer: &mut PadRenderer, out: &mut [f32], rounds: usize) {
        for _ in 0..rounds {
            control.drain_retired();
            renderer.render_block(out);
        }
    }

    fn write_wav_44k(path: &Path, seconds: f32) {
        let rate = 44100u32;
        let frames = (rate as f32 * seconds) as usize;
        let data_len = (frames * 2) as u32;
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let v = ((i as f32 / rate as f32) * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            let s = (v * 32767.0) as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn config_roundtrip_and_sanitize() {
        let mut cfg = SoundpadConfig::default();
        cfg.pads.truncate(2);
        cfg.pads[0].name = String::from("Boot");
        cfg.pads[0].gain_db = 999.0;
        cfg.pads[0].hotkey = Some(String::from("ctrl+shift+f9"));
        cfg.pads[1].hotkey = Some(String::from("ctrl+shift+f9"));
        cfg.master_gain_db = -6.0;
        cfg.pad_monitor = true;
        let clean = cfg.sanitized();
        assert_eq!(clean.pads.len(), PAD_COUNT);
        assert_eq!(clean.pads[0].gain_db, 18.0);
        assert!(clean.pads[0].hotkey.is_some());
        assert!(clean.pads[1].hotkey.is_none());
        let text = serde_json::to_string(&clean).unwrap();
        let loaded: SoundpadConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(loaded.pads[0].name, "Boot");
        assert_eq!(loaded.master_gain_db, -6.0);
        assert!(loaded.pad_monitor);
        assert_eq!(loaded.pads[0].hotkey, clean.pads[0].hotkey);
    }

    #[test]
    fn overlay_polyphony_and_restart() {
        let (control, mut renderer, _path) = test_control("overlay");
        let samples: Vec<f32> = (0..960).map(|i| i as f32 * 0.001).collect();
        push_load(&control, 0, samples.clone());
        let _ = control.set_pad_mode(0, PlayMode::Overlay);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        let _ = control.play(0);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[10] - 2.0 * samples[10]).abs() < 1.0e-6);
        assert_eq!(control.pad_snapshot(0).active_voices, 2);
        let _ = control.set_pad_mode(0, PlayMode::Restart);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[10] - samples[10]).abs() < 1.0e-6);
        assert_eq!(control.total_active_voices(), 1);
    }

    #[test]
    fn choke_group_fades_other_pad_over_one_block() {
        let (control, mut renderer, _path) = test_control("choke");
        push_load(&control, 0, vec![0.5f32; 4800]);
        push_load(&control, 1, vec![0.25f32; 4800]);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        control.set_pad_choke_group(0, 1).unwrap();
        control.set_pad_choke_group(1, 1).unwrap();
        control.set_pad_choke_group(2, 9).unwrap();
        assert_eq!(control.pad_snapshot(2).choke_group, 0);
        assert_eq!(control.pad_snapshot(0).choke_group, 1);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.5).abs() < 1.0e-6);
        let _ = control.play(1);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.75).abs() < 1.0e-6);
        assert!((out[240] - 0.5).abs() < 1.0e-6);
        assert!((out[479] - 0.2510417).abs() < 1.0e-5);
        renderer.render_block(&mut out);
        assert_eq!(control.pad_snapshot(0).active_voices, 0);
        assert!((out[0] - 0.25).abs() < 1.0e-6);
    }

    #[test]
    fn stop_pad_and_stop_all_clear_voices() {
        let (control, mut renderer, _path) = test_control("stopall");
        push_load(&control, 1, vec![0.5f32; 4800]);
        push_load(&control, 2, vec![0.25f32; 4800]);
        let _ = control.play(1);
        let _ = control.play(2);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 2);
        control.stop_pad(1);
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 1);
        assert!(out.iter().all(|v| (*v - 0.25).abs() < 1.0e-6));
        control.stop_all();
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 0);
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn gains_apply_during_playback_and_telemetry() {
        let (control, mut renderer, _path) = test_control("gains");
        push_load(&control, 3, vec![0.8f32; 4800]);
        let _ = control.play(3);
        let mut out = [0.0f32; 480];
        renderer.render_block(&mut out);
        assert!((out[0] - 0.8).abs() < 1.0e-6);
        let _ = control.set_pad_gain_db(3, -20.0);
        renderer.render_block(&mut out);
        let expected = 0.8 * db_to_linear(-20.0);
        assert!((out[0] - expected).abs() < 1.0e-5);
        let snap = control.pad_snapshot(3);
        assert!(snap.playing);
        assert!(snap.progress > 0.0 && snap.progress < 1.0);
        control.set_master_gain_db(-100.0);
        renderer.render_block(&mut out);
        let expected2 = 0.8 * db_to_linear(-20.0) * db_to_linear(-30.0);
        assert!((out[0] - expected2).abs() < 1.0e-6);
    }

    #[test]
    fn off_rt_reclamation_after_finish() {
        let (control, mut renderer, _path) = test_control("retire");
        push_load(&control, 4, vec![0.4f32; 480]);
        let _ = control.play(4);
        let mut out = [0.0f32; 480];
        for _ in 0..6 {
            renderer.render_block(&mut out);
        }
        assert_eq!(control.total_active_voices(), 0);
        let mut retired = 0usize;
        for _ in 0..4 {
            retired += control.drain_retired();
            renderer.render_block(&mut out);
        }
        retired += control.drain_retired();
        assert!(retired > 0);
        let _ = AtomicOrdering::Relaxed;
    }

    #[test]
    fn wav_import_44100_resamples_to_48k() {
        let path = temp_dir().join("tone441.wav");
        write_wav_44k(&path, 0.1);
        let clip = decode_file(&path).unwrap();
        assert_eq!(clip.source_rate, 44100);
        assert_eq!(clip.source_channels, 1);
        assert!(clip.samples.len() >= 4790 && clip.samples.len() <= 4810);
        assert!(clip.samples.iter().all(|s| s.is_finite()));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn saturation_preserves_latest_load_unload_and_invalid_load() {
        let (control, mut renderer, _path) = test_control("saturation");
        let mut out = [0.0f32; 480];
        push_load(&control, 0, vec![0.11f32; 4800]);
        renderer.render_block(&mut out);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.11).abs() < 1.0e-6);
        control.stop_all();
        renderer.render_block(&mut out);
        saturate_retire(&mut renderer);
        push_load(&control, 0, vec![0.22f32; 4800]);
        renderer.render_block(&mut out);
        push_load(&control, 0, vec![0.33f32; 4800]);
        renderer.render_block(&mut out);
        push_load(&control, 0, vec![0.44f32; 4800]);
        control.enqueue_rt(RtCommand::LoadClip { pad: PAD_COUNT, clip: Arc::new(vec![0.77f32; 480]) });
        let _ = control.play(0);
        renderer.render_block(&mut out);
        renderer.render_block(&mut out);
        assert_eq!(control.total_active_voices(), 0);
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(matches!(&renderer.suspended, Some(RtCommand::LoadClip { pad: 0, .. })));
        drain_and_render(&control, &mut renderer, &mut out, 80);
        control.stop_all();
        renderer.render_block(&mut out);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.44).abs() < 1.0e-6);
        assert!(renderer.suspended.is_none());
        control.stop_all();
        renderer.render_block(&mut out);
        saturate_retire(&mut renderer);
        push_load(&control, 0, vec![0.55f32; 4800]);
        renderer.render_block(&mut out);
        control.enqueue_rt(RtCommand::UnloadClip { pad: 0 });
        renderer.render_block(&mut out);
        renderer.render_block(&mut out);
        assert!(matches!(&renderer.suspended, Some(RtCommand::UnloadClip { pad: 0 })));
        drain_and_render(&control, &mut renderer, &mut out, 80);
        assert!(renderer.bank[0].is_none());
        assert!(renderer.pending[0].is_none());
        assert!(renderer.suspended.is_none());
        push_load(&control, 0, vec![0.66f32; 4800]);
        renderer.render_block(&mut out);
        let _ = control.play(0);
        renderer.render_block(&mut out);
        assert!((out[0] - 0.66).abs() < 1.0e-6);
    }

    #[test]
    fn decode_worker_exits_on_shutdown_when_result_receiver_dropped() {
        let (job_tx, job_rx) = mpsc::sync_channel::<DecodeJob>(4);
        let (res_tx, res_rx) = mpsc::sync_channel::<DecodeResult>(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = shutdown.clone();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            run_decode_worker(job_rx, res_tx, worker_shutdown, None);
            let _ = done_tx.send(());
        });
        let missing = temp_dir().join("missing-worker.wav");
        for _ in 0..4 {
            job_tx.send(DecodeJob { pad: 0, generation: 0, path: missing.clone(), assign_choke: false }).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        shutdown.store(true, Ordering::Relaxed);
        drop(job_tx);
        drop(res_rx);
        done_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("decode worker deadlocked");
    }

    #[test]
    fn drop_with_full_decode_results_does_not_deadlock() {
        let control = PadControl::with_config(None, SoundpadConfig::default(), false);
        control.ensure_worker();
        let missing = temp_dir().join("missing-clip.wav");
        let mut accepted = 0usize;
        let mut attempts = 0usize;
        while accepted < 40 && attempts < 20000 {
            attempts += 1;
            if control.enqueue_decode(0, 0, &missing).is_ok() {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 40);
        drop(control);
    }

    #[test]
    fn resample_impulse_near_end_keeps_tail() {
        let mut input = vec![0.0f32; 4410];
        let last = input.len() - 1;
        input[last] = 1.0;
        let out = resample_to_48k(&input, 44100).unwrap();
        assert_eq!(out.len(), 4800);
        let mut peak_index = 0usize;
        let mut peak = 0.0f32;
        for (i, v) in out.iter().enumerate() {
            if v.abs() > peak {
                peak = v.abs();
                peak_index = i;
            }
        }
        assert!(peak > 0.2, "peak {peak} at {peak_index}");
        assert!(peak_index >= 4700, "peak {peak} at {peak_index}");
    }

    #[test]
    fn corrupt_file_is_visible_error() {
        let path = temp_dir().join("corrupt.mp3");
        std::fs::write(&path, b"this is not audio at all").unwrap();
        let err = decode_file(&path).unwrap_err();
        assert!(!err.is_empty());
        let _ = std::fs::remove_file(&path);
    }
