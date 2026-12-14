use voice_core::LevelFrame;

#[derive(Debug, Clone)]
pub struct AudioPipelineConfig {
    pub target_sample_rate_hz: u32,
    pub channels: u16,
    /// Streaming chunk size sent to ASR (default 60ms -> 960 samples @ 16kHz)
    pub chunk_duration_ms: u64,
    /// Maximum PCM retained in memory for HTTP/local fallback (default 120s)
    pub max_backup_seconds: usize,
    /// Level meter emission cadence (33ms ~= 30Hz)
    pub level_interval_ms: u64,
}

impl Default for AudioPipelineConfig {
    fn default() -> Self {
        Self {
            target_sample_rate_hz: 16_000,
            channels: 1,
            chunk_duration_ms: 60,
            max_backup_seconds: 120,
            level_interval_ms: 33,
        }
    }
}

/// Bounded in-memory 16kHz PCM backup used to fall back to Batch/Local ASR on WS disconnect.
#[derive(Debug, Clone)]
pub struct PcmBackupRing {
    max_bytes: usize,
    buf: Vec<u8>,
}

impl PcmBackupRing {
    pub fn new(sample_rate_hz: u32, max_seconds: usize) -> Self {
        let max_bytes = (sample_rate_hz as usize) * 2 * max_seconds;
        Self {
            max_bytes,
            buf: Vec::with_capacity(max_bytes.min(512 * 1024)),
        }
    }

    pub fn push_i16_samples(&mut self, samples: &[i16]) {
        for &s in samples {
            if self.buf.len() + 2 > self.max_bytes {
                break;
            }
            self.buf.extend_from_slice(&s.to_le_bytes());
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn duration_ms(&self, sample_rate_hz: u32) -> u64 {
        let total_samples = (self.buf.len() / 2) as u64;
        if sample_rate_hz == 0 {
            0
        } else {
            total_samples * 1_000 / sample_rate_hz as u64
        }
    }
}

/// Stateful linear resampler converting arbitrary device sample rates (44.1/48kHz) to 16kHz mono.
#[derive(Debug, Clone)]
pub struct LinearResampler {
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    last_sample: f32,
    has_last: bool,
}

impl LinearResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(1),
            dst_rate: dst_rate.max(1),
            phase: 0.0,
            last_sample: 0.0,
            has_last: false,
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if self.src_rate == self.dst_rate {
            self.last_sample = *input.last().unwrap_or(&0.0);
            self.has_last = true;
            return input.to_vec();
        }

        let step = self.src_rate as f64 / self.dst_rate as f64;
        let est_len = ((input.len() as f64) / step).ceil() as usize + 2;
        let mut out = Vec::with_capacity(est_len);

        while self.phase < input.len() as f64 {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - idx as f64) as f32;
            let s0 = if idx < 0 {
                if self.has_last { self.last_sample } else { input[0] }
            } else {
                input[idx as usize]
            };
            let s1 = if (idx + 1) as usize >= input.len() {
                input[input.len() - 1]
            } else if idx + 1 < 0 {
                s0
            } else {
                input[(idx + 1) as usize]
            };
            out.push((s0 + (s1 - s0) * frac).clamp(-1.0, 1.0));
            self.phase += step;
        }

        self.phase -= input.len() as f64;
        self.last_sample = input[input.len() - 1];
        self.has_last = true;
        out
    }
}

pub fn f32_to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
        .collect()
}

pub fn compute_level(session: u64, samples: &[f32], speech_active: bool) -> LevelFrame {
    if samples.is_empty() {
        return LevelFrame {
            session,
            rms: 0.0,
            peak: 0.0,
            speech_active,
        };
    }

    let mut sum_sq = 0.0f32;
    let mut peak = 0.0f32;
    for &s in samples {
        let abs = s.abs();
        if abs > peak {
            peak = abs;
        }
        sum_sq += s * s;
    }

    LevelFrame {
        session,
        rms: (sum_sq / samples.len() as f32).sqrt().clamp(0.0, 1.0),
        peak: peak.clamp(0.0, 1.0),
        speech_active,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsamples_48khz_to_16khz_with_expected_length() {
        let mut resampler = LinearResampler::new(48_000, 16_000);
        let input: Vec<f32> = (0..4_800).map(|i| ((i as f32) * 0.01).sin() * 0.5).collect();
        let output = resampler.process(&input);
        assert!((output.len() as isize - 1_600).abs() <= 2);
    }

    #[test]
    fn backup_ring_tracks_duration_and_caps_bytes() {
        let mut ring = PcmBackupRing::new(16_000, 1);
        ring.push_i16_samples(&vec![100i16; 20_000]);
        assert_eq!(ring.duration_ms(16_000), 1_000);
        assert_eq!(ring.into_bytes().len(), 32_000);
    }
}
