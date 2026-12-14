use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::Client;
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig};
use tokio::io::AsyncWriteExt;
use voice_core::ports::{AsrStream, StreamingAsr};
use voice_core::{AsrSessionConfig, CoreError};

pub const LOCAL_PARAFORMER_MODEL_ID: &str = "sherpa-onnx-streaming-paraformer-bilingual-zh-en";
pub const LOCAL_PARAFORMER_ARCHIVE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-streaming-paraformer-bilingual-zh-en.tar.bz2";

#[derive(Debug, Clone)]
pub struct LocalModelFiles {
    pub dir: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub tokens: PathBuf,
}

impl LocalModelFiles {
    pub fn resolve(models_root: &Path) -> Self {
        let dir = models_root.join(LOCAL_PARAFORMER_MODEL_ID);
        let encoder_int8 = dir.join("encoder.int8.onnx");
        let encoder = if encoder_int8.exists() {
            encoder_int8
        } else {
            dir.join("encoder.onnx")
        };
        let decoder_int8 = dir.join("decoder.int8.onnx");
        let decoder = if decoder_int8.exists() {
            decoder_int8
        } else {
            dir.join("decoder.onnx")
        };
        let tokens = dir.join("tokens.txt");
        Self {
            dir,
            encoder,
            decoder,
            tokens,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.encoder.exists() && self.decoder.exists() && self.tokens.exists()
    }
}

/// Cross-platform (macOS + Windows) offline streaming ASR powered by `sherpa-onnx` Paraformer.
/// Lazily loads the ONNX session into RAM once and reuses it across dictations for sub-100ms finish latency.
pub struct LocalSherpaStreamingAsr {
    models_root: PathBuf,
    num_threads: i32,
    recognizer: Arc<Mutex<Option<Arc<OnlineRecognizer>>>>,
}

impl LocalSherpaStreamingAsr {
    pub fn new(models_root: impl AsRef<Path>) -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let num_threads = cpus.clamp(2, 4) as i32;
        Self {
            models_root: models_root.as_ref().to_path_buf(),
            num_threads,
            recognizer: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_model_installed(&self) -> bool {
        LocalModelFiles::resolve(&self.models_root).is_ready()
    }

    pub fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.recognizer.lock() {
            *guard = None;
        }
    }

    fn get_or_load_recognizer(&self) -> Result<Arc<OnlineRecognizer>, CoreError> {
        {
            let guard = self
                .recognizer
                .lock()
                .map_err(|e| CoreError::Asr(format!("本地识别引擎锁异常: {e}")))?;
            if let Some(existing) = guard.as_ref() {
                return Ok(Arc::clone(existing));
            }
        }

        let files = LocalModelFiles::resolve(&self.models_root);
        if !files.is_ready() {
            return Err(CoreError::Asr(
                "尚未下载本地离线语音模型，请前往「设置与密钥」点击一键下载（约 220MB，下载一次即可永久离线使用）".into(),
            ));
        }

        let mut cfg = OnlineRecognizerConfig::default();
        cfg.model_config.paraformer.encoder = Some(files.encoder.to_string_lossy().into_owned());
        cfg.model_config.paraformer.decoder = Some(files.decoder.to_string_lossy().into_owned());
        cfg.model_config.tokens = Some(files.tokens.to_string_lossy().into_owned());
        cfg.model_config.num_threads = self.num_threads;
        cfg.model_config.provider = Some("cpu".into());
        cfg.decoding_method = Some("greedy_search".into());
        cfg.enable_endpoint = false;

        let created = OnlineRecognizer::create(&cfg).ok_or_else(|| {
            CoreError::Asr(format!(
                "加载本地 sherpa-onnx Paraformer 模型失败（目录：{}）",
                files.dir.display()
            ))
        })?;
        let arc = Arc::new(created);

        let mut guard = self
            .recognizer
            .lock()
            .map_err(|e| CoreError::Asr(format!("本地识别引擎锁异常: {e}")))?;
        *guard = Some(Arc::clone(&arc));
        Ok(arc)
    }
}

#[async_trait]
impl StreamingAsr for LocalSherpaStreamingAsr {
    async fn connect(&self, cfg: AsrSessionConfig) -> Result<Box<dyn AsrStream>, CoreError> {
        let loader_root = self.models_root.clone();
        let loader_threads = self.num_threads;
        let cache = Arc::clone(&self.recognizer);

        // Load model on blocking thread pool if not cached yet so UI/tokio loop never stalls.
        let recognizer = tokio::task::spawn_blocking(move || {
            let helper = LocalSherpaStreamingAsr {
                models_root: loader_root,
                num_threads: loader_threads,
                recognizer: cache,
            };
            helper.get_or_load_recognizer()
        })
        .await
        .map_err(|e| CoreError::Asr(format!("加载本地语音模型任务中断: {e}")))??;

        let stream = recognizer.create_stream();
        Ok(Box::new(LocalSherpaStream {
            recognizer,
            stream: Arc::new(Mutex::new(stream)),
            sample_rate_hz: cfg.sample_rate_hz as i32,
            last_text: String::new(),
        }))
    }
}

struct LocalSherpaStream {
    recognizer: Arc<OnlineRecognizer>,
    stream: Arc<Mutex<sherpa_onnx::OnlineStream>>,
    sample_rate_hz: i32,
    last_text: String,
}

fn pcm_i16_le_to_f32(pcm: &[u8]) -> Vec<f32> {
    pcm.chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
        .collect()
}

#[async_trait]
impl AsrStream for LocalSherpaStream {
    async fn send_audio(&mut self, pcm_i16_le: &[u8]) -> Result<(), CoreError> {
        if pcm_i16_le.is_empty() {
            return Ok(());
        }
        let samples = pcm_i16_le_to_f32(pcm_i16_le);
        let recognizer = Arc::clone(&self.recognizer);
        let stream = Arc::clone(&self.stream);
        let sr = self.sample_rate_hz;

        let next_text = tokio::task::spawn_blocking(move || -> Result<String, CoreError> {
            let s = stream
                .lock()
                .map_err(|e| CoreError::Asr(format!("流式解码锁异常: {e}")))?;
            s.accept_waveform(sr, &samples);
            while recognizer.is_ready(&s) {
                recognizer.decode(&s);
            }
            let text = recognizer
                .get_result(&s)
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default();
            Ok(text)
        })
        .await
        .map_err(|e| CoreError::Asr(format!("流式解码任务中断: {e}")))??;

        if !next_text.is_empty() {
            self.last_text = next_text;
        }
        Ok(())
    }

    async fn poll_partial(&mut self) -> Result<Option<String>, CoreError> {
        if self.last_text.is_empty() {
            Ok(None)
        } else {
            Ok(Some(self.last_text.clone()))
        }
    }

    async fn finish(self: Box<Self>) -> Result<String, CoreError> {
        let recognizer = Arc::clone(&self.recognizer);
        let stream = Arc::clone(&self.stream);
        let sr = self.sample_rate_hz;
        let fallback = self.last_text.clone();

        let text = tokio::task::spawn_blocking(move || -> Result<String, CoreError> {
            let s = stream
                .lock()
                .map_err(|e| CoreError::Asr(format!("流式收尾锁异常: {e}")))?;
            // Pad 0.35s of silence so Paraformer's lookahead flushes the final spoken characters.
            let tail_padding = vec![0.0f32; (sr as usize * 35) / 100];
            s.accept_waveform(sr, &tail_padding);
            s.input_finished();
            while recognizer.is_ready(&s) {
                recognizer.decode(&s);
            }
            let final_text = recognizer
                .get_result(&s)
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default();
            Ok(if final_text.is_empty() {
                fallback
            } else {
                final_text
            })
        })
        .await
        .map_err(|e| CoreError::Asr(format!("流式收尾任务中断: {e}")))??;

        Ok(text)
    }
}

/// Downloads and extracts the official `sherpa-onnx-streaming-paraformer-bilingual-zh-en` model
/// archive into `models_root` on both macOS and Windows (using built-in `tar`).
pub async fn download_local_paraformer_model<F>(
    models_root: &Path,
    on_progress: F,
) -> Result<LocalModelFiles, CoreError>
where
    F: Fn(u64, u64) + Send + Sync + 'static,
{
    std::fs::create_dir_all(models_root)
        .map_err(|e| CoreError::Asr(format!("创建本地模型目录失败: {e}")))?;

    let archive_path = models_root.join(format!("{LOCAL_PARAFORMER_MODEL_ID}.tar.bz2.part"));
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| Client::new());

    let resp = client
        .get(LOCAL_PARAFORMER_ARCHIVE_URL)
        .send()
        .await
        .map_err(|e| CoreError::Asr(format!("下载本地模型请求失败: {e}")))?;

    if !resp.status().is_success() {
        return Err(CoreError::Asr(format!(
            "下载本地模型失败，HTTP 状态码: {}",
            resp.status()
        )));
    }

    let total_bytes = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(&archive_path)
        .await
        .map_err(|e| CoreError::Asr(format!("创建临时压缩包失败: {e}")))?;

    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| CoreError::Asr(format!("下载流中断: {e}")))?;
        file.write_all(&bytes)
            .await
            .map_err(|e| CoreError::Asr(format!("写入临时文件失败: {e}")))?;
        downloaded += bytes.len() as u64;
        on_progress(downloaded, total_bytes);
    }
    file.flush()
        .await
        .map_err(|e| CoreError::Asr(format!("刷新临时文件失败: {e}")))?;
    drop(file);

    let extract_root = models_root.to_path_buf();
    let extract_archive = archive_path.clone();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new("tar")
            .arg("-xjf")
            .arg(&extract_archive)
            .arg("-C")
            .arg(&extract_root)
            .output()
    })
    .await
    .map_err(|e| CoreError::Asr(format!("解压模型任务异常: {e}")))?
    .map_err(|e| CoreError::Asr(format!("调用系统 tar 解压失败: {e}")))?;

    let _ = std::fs::remove_file(&archive_path);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(CoreError::Asr(format!("解压本地模型失败: {stderr}")));
    }

    let files = LocalModelFiles::resolve(models_root);
    if !files.is_ready() {
        return Err(CoreError::Asr(format!(
            "解压完成但未在 {} 找到模型文件",
            files.dir.display()
        )));
    }
    Ok(files)
}
