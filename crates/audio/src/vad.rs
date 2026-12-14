pub trait VadDetector: Send {
    /// Returns true when the given 16kHz mono float frame contains speech.
    fn is_speech(&mut self, frame_16k: &[f32]) -> bool;
    fn reset(&mut self);
}

/// Zero-dependency RMS energy VAD used until Silero VAD (`ort`) model weights are bundled.
#[derive(Debug, Clone)]
pub struct EnergyVad {
    rms_threshold: f32,
    consecutive_speech_frames: u32,
    required_frames: u32,
}

impl Default for EnergyVad {
    fn default() -> Self {
        Self {
            rms_threshold: 0.015,
            consecutive_speech_frames: 0,
            required_frames: 2,
        }
    }
}

impl VadDetector for EnergyVad {
    fn is_speech(&mut self, frame_16k: &[f32]) -> bool {
        if frame_16k.is_empty() {
            return false;
        }
        let rms = (frame_16k.iter().map(|s| s * s).sum::<f32>() / frame_16k.len() as f32).sqrt();
        if rms >= self.rms_threshold {
            self.consecutive_speech_frames = self.consecutive_speech_frames.saturating_add(1);
        } else {
            self.consecutive_speech_frames = 0;
        }
        self.consecutive_speech_frames >= self.required_frames
    }

    fn reset(&mut self) {
        self.consecutive_speech_frames = 0;
    }
}
