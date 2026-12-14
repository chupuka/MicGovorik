use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalibrationError {
    InsufficientSilence,
    TooFewSpeech,
    LowSnr,
    GateRangeTooNarrow,
    InvalidGain,
    StreamGap,
}

impl CalibrationError {
    pub fn code(self) -> u32 {
        match self {
            CalibrationError::InsufficientSilence => 1,
            CalibrationError::TooFewSpeech => 2,
            CalibrationError::LowSnr => 3,
            CalibrationError::GateRangeTooNarrow => 4,
            CalibrationError::InvalidGain => 5,
            CalibrationError::StreamGap => 6,
        }
    }

    pub fn from_code(code: u32) -> Self {
        match code {
            2 => CalibrationError::TooFewSpeech,
            3 => CalibrationError::LowSnr,
            4 => CalibrationError::GateRangeTooNarrow,
            5 => CalibrationError::InvalidGain,
            6 => CalibrationError::StreamGap,
            _ => CalibrationError::InsufficientSilence,
        }
    }
}

impl fmt::Display for CalibrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            CalibrationError::InsufficientSilence => "Не удалось набрать тихие кадры без клиппинга",
            CalibrationError::TooFewSpeech => "Слишком мало активной речи",
            CalibrationError::LowSnr => "Низкий SNR: слишком шумно вокруг",
            CalibrationError::GateRangeTooNarrow => "Невозможно подобрать порог гейта",
            CalibrationError::InvalidGain => "Недопустимое усиление",
            CalibrationError::StreamGap => "Прервался поток звука",
        };
        write!(f, "{text}")
    }
}

impl std::error::Error for CalibrationError {}

#[derive(Clone, Copy, Debug)]
pub struct CalibrationResult {
    pub input_gain_db: f64,
    pub gate_open_db: f64,
    pub gate_close_db: f64,
    pub noise_mix: f64,
    pub agc_target_db: f64,
    pub snr_db: f64,
    pub noise_p90: f64,
    pub high_pass_hz: f64,
}

#[derive(Clone, Copy, Debug)]
struct FrameStat {
    rms_db: f64,
    peak: f64,
}

pub struct CalibrationSession {
    silence: Vec<FrameStat>,
    speech: Vec<FrameStat>,
    speech_phase: bool,
}

impl CalibrationSession {
    pub fn new() -> Self {
        Self {
            silence: Vec::with_capacity(200),
            speech: Vec::with_capacity(300),
            speech_phase: false,
        }
    }

    pub fn phase(&self) -> u32 {
        if self.speech_phase {
            2
        } else {
            1
        }
    }

    pub fn push_frame(&mut self, rms_db: f64, peak: f64) -> Option<Result<CalibrationResult, CalibrationError>> {
        let frame = FrameStat { rms_db, peak };
        if !self.speech_phase {
            self.silence.push(frame);
            if self.silence.len() >= 200 {
                match silence_noise_p90(&self.silence) {
                    Ok(_) => {
                        self.speech_phase = true;
                        None
                    }
                    Err(e) => Some(Err(e)),
                }
            } else {
                None
            }
        } else {
            self.speech.push(frame);
            if self.speech.len() >= 300 {
                Some(compute(&self.silence, &self.speech))
            } else {
                None
            }
        }
    }

    #[allow(dead_code)]
    pub fn finish(self) -> Result<CalibrationResult, CalibrationError> {
        if !self.speech_phase || self.speech.len() < 300 {
            return Err(CalibrationError::StreamGap);
        }
        compute(&self.silence, &self.speech)
    }
}

fn suitable(frame: &FrameStat) -> bool {
    frame.rms_db >= -90.0 && frame.peak < 0.999
}

fn percentile(values: &mut [f64], p: u32) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = values.len();
    let rank = ((p as usize) * n).div_ceil(100).clamp(1, n);
    values[rank - 1]
}

fn silence_noise_p90(frames: &[FrameStat]) -> Result<f64, CalibrationError> {
    let suitable_count = frames.iter().filter(|f| suitable(f)).count();
    let clipped = frames.iter().filter(|f| f.peak >= 0.999).count();
    if suitable_count < 160 || (clipped as f64) > 0.01 * frames.len() as f64 {
        return Err(CalibrationError::InsufficientSilence);
    }
    let mut levels: Vec<f64> = frames.iter().filter(|f| suitable(f)).map(|f| f.rms_db).collect();
    Ok(percentile(&mut levels, 90))
}

fn compute(silence: &[FrameStat], speech: &[FrameStat]) -> Result<CalibrationResult, CalibrationError> {
    let noise_p90 = silence_noise_p90(silence)?;
    let suitable_speech: Vec<&FrameStat> = speech.iter().filter(|f| suitable(f)).collect();
    let all_levels: Vec<f64> = suitable_speech.iter().map(|f| f.rms_db).collect();
    let cap_db = percentile(&mut all_levels.clone(), 90);
    let active: Vec<&FrameStat> = suitable_speech
        .iter()
        .filter(|f| f.rms_db > noise_p90 + 8.0)
        .copied()
        .collect();
    if active.len() < 50 {
        return Err(CalibrationError::TooFewSpeech);
    }
    let ratio: f64 = suitable_speech
        .iter()
        .map(|f| 10.0_f64.powf((f.rms_db.min(cap_db) - noise_p90) / 10.0))
        .sum::<f64>()
        / suitable_speech.len().max(1) as f64;
    let snr_db = 10.0 * (ratio - 1.0).max(1.0e-12).log10();
    if snr_db < 6.0 {
        return Err(CalibrationError::LowSnr);
    }
    let mut active_levels: Vec<f64> = active.iter().map(|f| f.rms_db).collect();
    let speech_p50 = percentile(&mut active_levels.clone(), 50);
    let speech_p20 = percentile(&mut active_levels, 20);
    let mut peak_levels: Vec<f64> = active
        .iter()
        .map(|f| 20.0 * f.peak.max(1.0e-12).log10())
        .collect();
    let peak_p99 = percentile(&mut peak_levels, 99);
    let speech_gain = (-20.0 - speech_p50).clamp(-24.0, 24.0);
    let peak_gain = -3.1 - peak_p99;
    let input_gain_db = speech_gain.min(peak_gain);
    if !input_gain_db.is_finite() || input_gain_db < -24.0 {
        return Err(CalibrationError::InvalidGain);
    }
    let gate_lower = (noise_p90 + 14.0).max(-45.0);
    let gate_upper = (speech_p20 - 4.0).min(-30.0);
    let gate_open_db = if gate_upper > gate_lower {
        gate_lower + 0.65 * (gate_upper - gate_lower)
    } else {
        (speech_p20 - 5.0).clamp(-45.0, -30.0)
    };
    let gate_close_db = gate_open_db - 6.0;
    let t = ((snr_db - 10.0) / 18.0).clamp(0.0, 1.0);
    Ok(CalibrationResult {
        input_gain_db,
        gate_open_db,
        gate_close_db,
        noise_mix: 0.96 - 0.06 * t,
        agc_target_db: -16.0,
        snr_db,
        noise_p90,
        high_pass_hz: 100.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(level_db: f64, peak_db: f64, n: usize) -> Vec<(f64, f64)> {
        let peak = 10.0_f64.powf(peak_db / 20.0);
        (0..n).map(|_| (level_db, peak)).collect()
    }

    fn run_session(silence: &[(f64, f64)], speech: &[(f64, f64)]) -> Result<CalibrationResult, CalibrationError> {
        let mut session = CalibrationSession::new();
        for &(rms_db, peak) in silence {
            if let Some(outcome) = session.push_frame(rms_db, peak) {
                return outcome;
            }
        }
        for &(rms_db, peak) in speech {
            if let Some(outcome) = session.push_frame(rms_db, peak) {
                return outcome;
            }
        }
        session.finish()
    }

    fn normal_silence() -> Vec<(f64, f64)> {
        frames(-60.0, -57.0, 200)
    }

    fn normal_speech() -> Vec<(f64, f64)> {
        frames(-20.0, -17.0, 300)
    }

    #[test]
    fn normal_voice_calibrates() {
        let result = run_session(&normal_silence(), &normal_speech()).expect("normal voice");
        assert!((result.noise_p90 + 60.0).abs() < 1.0e-9);
        assert!(result.input_gain_db.abs() < 1.0e-9);
        assert!((result.gate_open_db + 35.25).abs() < 1.0e-9);
        assert!((result.gate_close_db + 41.25).abs() < 1.0e-9);
        assert!((result.noise_mix - 0.90).abs() < 1.0e-9);
        assert!((result.high_pass_hz - 100.0).abs() < 1.0e-9);
        assert!((result.agc_target_db + 16.0).abs() < 1.0e-9);
        assert!(result.snr_db > 30.0);
    }

    #[test]
    fn keyboard_click_in_silence_is_robust() {
        let mut silence = frames(-60.0, -57.0, 199);
        silence.push((-12.0, 10.0_f64.powf(-9.0 / 20.0)));
        let result = run_session(&silence, &normal_speech()).expect("click tolerated");
        assert!((result.noise_p90 + 60.0).abs() < 1.0e-9);
    }

    #[test]
    fn too_few_speech_frames_fails() {
        let mut speech = frames(-20.0, -17.0, 49);
        speech.extend(frames(-60.0, -57.0, 251));
        let err = run_session(&normal_silence(), &speech).unwrap_err();
        assert_eq!(err, CalibrationError::TooFewSpeech);
    }

    #[test]
    fn low_snr_fails() {
        let silence = frames(-40.0, -37.0, 200);
        let mut speech = frames(-40.0, -37.0, 250);
        speech.extend(frames(-31.5, -28.5, 50));
        let err = run_session(&silence, &speech).unwrap_err();
        assert_eq!(err, CalibrationError::LowSnr);
    }

    #[test]
    fn narrow_gate_range_uses_safe_fallback() {
        let silence = frames(-40.0, -37.0, 200);
        let speech = frames(-30.0, -27.0, 300);
        let result = run_session(&silence, &speech).expect("fallback gate");
        assert!((result.gate_open_db + 35.0).abs() < 1.0e-9);
        assert!((result.gate_close_db + 41.0).abs() < 1.0e-9);
    }

    #[test]
    fn peak_headroom_limits_gain() {
        let speech = frames(-20.0, -1.0, 300);
        let result = run_session(&normal_silence(), &speech).expect("peaky voice");
        assert!(result.input_gain_db <= -2.1 + 1.0e-9);
        assert!(result.input_gain_db + (-1.0) <= -3.1 + 1.0e-9);
    }

    #[test]
    fn stream_gap_fails() {
        let mut session = CalibrationSession::new();
        for &(rms_db, peak) in &frames(-60.0, -57.0, 100) {
            assert!(session.push_frame(rms_db, peak).is_none());
        }
        assert_eq!(session.finish().unwrap_err(), CalibrationError::StreamGap);
    }

    #[test]
    fn zero_signal_fails() {
        let silence = frames(-120.0, -240.0, 200);
        let err = run_session(&silence, &normal_speech()).unwrap_err();
        assert_eq!(err, CalibrationError::InsufficientSilence);
    }
}
