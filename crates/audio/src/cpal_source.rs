use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use rtrb::RingBuffer;
use tokio::sync::oneshot;
use voice_core::ports::{AudioCapture, AudioSource, PcmConsumer};
use voice_core::{CoreError, LevelFrame, RecordedAudio};

use crate::pipeline::{compute_level, f32_to_i16, AudioPipelineConfig, LinearResampler, PcmBackupRing};
use crate::vad::{EnergyVad, VadDetector};

#[derive(Debug, Clone, Default)]
pub struct CpalAudioSource {
    pub config: AudioPipelineConfig,
}

impl CpalAudioSource {
    pub fn new(config: AudioPipelineConfig) -> Self {
        Self { config }
    }

    pub fn list_input_devices() -> Vec<String> {
        let host = cpal::default_host();
        host.input_devices()
            .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default()
    }
}

struct ChannelPcmConsumer {
    rx: mpsc::Receiver<Vec<u8>>,
}

impl PcmConsumer for ChannelPcmConsumer {
    fn next_chunk(&mut self) -> Option<Vec<u8>> {
        self.rx.recv().ok()
    }
}

struct LiveCpalCapture {
    stop_tx: mpsc::Sender<()>,
    worker: Option<JoinHandle<Result<RecordedAudio, CoreError>>>,
    live_consumer: Option<Box<dyn PcmConsumer>>,
}

impl AudioCapture for LiveCpalCapture {
    fn take_live_consumer(&mut self) -> Option<Box<dyn PcmConsumer>> {
        self.live_consumer.take()
    }

    fn stop(mut self: Box<Self>) -> Result<RecordedAudio, CoreError> {
        let _ = self.stop_tx.send(());
        if let Some(handle) = self.worker.take() {
            handle
                .join()
                .map_err(|_| CoreError::Audio("audio capture worker thread panicked".into()))?
        } else {
            Err(CoreError::Audio("audio capture already stopped".into()))
        }
    }
}

impl AudioSource for CpalAudioSource {
    fn start(
        &self,
        device_id: Option<&str>,
        on_level: Box<dyn Fn(LevelFrame) + Send + Sync>,
        on_ready: oneshot::Sender<()>,
    ) -> Result<Box<dyn AudioCapture>, CoreError> {
        let preferred = device_id.map(str::to_string);
        let config = self.config.clone();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), CoreError>>();
        let (chunk_tx, chunk_rx) = mpsc::channel::<Vec<u8>>();

        // Dedicated thread owns the non-Send `cpal::Stream` while keeping callback lock-free via `rtrb`.
        let worker = thread::Builder::new()
            .name("voice-cpal-capture".into())
            .spawn(move || -> Result<RecordedAudio, CoreError> {
                let host = cpal::default_host();
                let device = match preferred.as_deref() {
                    Some(name) if !name.is_empty() => host
                        .input_devices()
                        .ok()
                        .and_then(|mut iter| iter.find(|d| d.name().ok().as_deref() == Some(name)))
                        .or_else(|| host.default_input_device()),
                    _ => host.default_input_device(),
                }
                .ok_or_else(|| CoreError::Audio("未找到可用的麦克风输入设备".into()))?;

                let supported = device
                    .default_input_config()
                    .map_err(|e| CoreError::Audio(format!("读取麦克风配置失败: {e}")))?;

                let src_rate = supported.sample_rate().0;
                let channels = supported.channels() as usize;
                let sample_format = supported.sample_format();
                let stream_cfg: cpal::StreamConfig = supported.into();

                let (mut producer, mut consumer) = RingBuffer::<f32>::new((src_rate as usize) * 2);

                let err_fn = |err: cpal::StreamError| {
                    tracing::warn!(?err, "cpal input stream error");
                };

                let stream = match sample_format {
                    SampleFormat::F32 => device.build_input_stream(
                        &stream_cfg,
                        move |data: &[f32], _| {
                            for frame in data.chunks(channels.max(1)) {
                                let mono = frame.iter().copied().sum::<f32>() / frame.len() as f32;
                                let _ = producer.push(mono);
                            }
                        },
                        err_fn,
                        None,
                    ),
                    SampleFormat::I16 => device.build_input_stream(
                        &stream_cfg,
                        move |data: &[i16], _| {
                            for frame in data.chunks(channels.max(1)) {
                                let mono = frame
                                    .iter()
                                    .map(|&s| s as f32 / i16::MAX as f32)
                                    .sum::<f32>()
                                    / frame.len() as f32;
                                let _ = producer.push(mono);
                            }
                        },
                        err_fn,
                        None,
                    ),
                    SampleFormat::U16 => device.build_input_stream(
                        &stream_cfg,
                        move |data: &[u16], _| {
                            for frame in data.chunks(channels.max(1)) {
                                let mono = frame
                                    .iter()
                                    .map(|&s| (s as f32 / u16::MAX as f32) * 2.0 - 1.0)
                                    .sum::<f32>()
                                    / frame.len() as f32;
                                let _ = producer.push(mono);
                            }
                        },
                        err_fn,
                        None,
                    ),
                    other => {
                        let err = CoreError::Audio(format!("不支持的音频采样格式: {other:?}"));
                        let _ = init_tx.send(Err(CoreError::Audio(err.to_string())));
                        return Err(err);
                    }
                }
                .map_err(|e| CoreError::Audio(format!("打开麦克风流失败: {e}")))?;

                if let Err(e) = stream.play() {
                    let err = CoreError::Audio(format!("启动麦克风采集失败: {e}"));
                    let _ = init_tx.send(Err(CoreError::Audio(err.to_string())));
                    return Err(err);
                }

                let _ = init_tx.send(Ok(()));

                let mut resampler = LinearResampler::new(src_rate, config.target_sample_rate_hz);
                let mut vad = EnergyVad::default();
                let mut backup =
                    PcmBackupRing::new(config.target_sample_rate_hz, config.max_backup_seconds);
                let mut ready_tx = Some(on_ready);
                let mut speech_detected = false;
                let mut last_level_at = Instant::now() - Duration::from_secs(1);
                let mut pending_chunk_bytes = Vec::<u8>::new();
                let target_chunk_bytes = ((config.target_sample_rate_hz as u64
                    * config.chunk_duration_ms
                    / 1_000) as usize)
                    * 2;
                let mut raw_batch = Vec::<f32>::with_capacity(2_048);

                loop {
                    raw_batch.clear();
                    while let Ok(sample) = consumer.pop() {
                        raw_batch.push(sample);
                        if raw_batch.len() >= 2_048 {
                            break;
                        }
                    }

                    if !raw_batch.is_empty() {
                        if let Some(tx) = ready_tx.take() {
                            let _ = tx.send(());
                        }

                        let resampled = resampler.process(&raw_batch);
                        let is_speech = vad.is_speech(&resampled);
                        if is_speech {
                            speech_detected = true;
                        }

                        if last_level_at.elapsed() >= Duration::from_millis(config.level_interval_ms)
                        {
                            last_level_at = Instant::now();
                            on_level(compute_level(0, &resampled, is_speech));
                        }

                        let pcm_i16 = f32_to_i16(&resampled);
                        backup.push_i16_samples(&pcm_i16);

                        for sample in pcm_i16 {
                            pending_chunk_bytes.extend_from_slice(&sample.to_le_bytes());
                        }
                        if pending_chunk_bytes.len() >= target_chunk_bytes {
                            let chunk = std::mem::take(&mut pending_chunk_bytes);
                            let _ = chunk_tx.send(chunk);
                        }
                    } else if stop_rx.try_recv().is_ok() {
                        break;
                    } else {
                        thread::sleep(Duration::from_millis(5));
                    }
                }

                drop(stream);
                if !pending_chunk_bytes.is_empty() {
                    let _ = chunk_tx.send(pending_chunk_bytes);
                }

                let duration_ms = backup.duration_ms(config.target_sample_rate_hz);
                Ok(RecordedAudio {
                    sample_rate_hz: config.target_sample_rate_hz,
                    channels: config.channels,
                    pcm_i16_le: backup.into_bytes(),
                    duration_ms,
                    speech_detected,
                })
            })
            .map_err(|e| CoreError::Audio(format!("无法创建音频采集线程: {e}")))?;

        match init_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Box::new(LiveCpalCapture {
                stop_tx,
                worker: Some(worker),
                live_consumer: Some(Box::new(ChannelPcmConsumer { rx: chunk_rx })),
            })),
            Ok(Err(err)) => Err(err),
            Err(_) => Err(CoreError::Audio("初始化麦克风采集超时".into())),
        }
    }
}
