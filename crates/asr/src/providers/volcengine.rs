use async_trait::async_trait;
use voice_core::ports::{AsrStream, StreamingAsr};
use voice_core::{AsrSessionConfig, CoreError};

/// Streaming WebSocket adapter for Volcengine Doubao Seed-ASR 2.0.
#[derive(Debug, Clone)]
pub struct VolcengineDoubaoAsrProvider {
    pub endpoint: String,
    pub app_key: String,
    pub access_token: String,
}

impl VolcengineDoubaoAsrProvider {
    pub fn new(app_key: impl Into<String>, access_token: impl Into<String>) -> Self {
        Self {
            endpoint: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel".into(),
            app_key: app_key.into(),
            access_token: access_token.into(),
        }
    }
}

struct VolcengineStream {
    _cfg: AsrSessionConfig,
}

#[async_trait]
impl AsrStream for VolcengineStream {
    async fn send_audio(&mut self, _pcm_i16_le: &[u8]) -> Result<(), CoreError> {
        // TODO(Phase 1): Frame 16kHz PCM chunk using Volcengine binary WS protocol.
        Ok(())
    }

    async fn poll_partial(&mut self) -> Result<Option<String>, CoreError> {
        Ok(None)
    }

    async fn finish(self: Box<Self>) -> Result<String, CoreError> {
        Err(CoreError::Asr(
            "Volcengine Doubao WS stream not yet wired with live credentials".into(),
        ))
    }
}

#[async_trait]
impl StreamingAsr for VolcengineDoubaoAsrProvider {
    async fn connect(&self, cfg: AsrSessionConfig) -> Result<Box<dyn AsrStream>, CoreError> {
        if self.access_token.is_empty() {
            return Err(CoreError::Asr("missing Volcengine access_token".into()));
        }
        Ok(Box::new(VolcengineStream { _cfg: cfg }))
    }
}
