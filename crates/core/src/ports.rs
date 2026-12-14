use async_trait::async_trait;
use tokio::sync::oneshot;

use crate::error::CoreError;
use crate::types::{
    AsrSessionConfig, DictationStatus, ForegroundTarget, HistoryEntry, InjectionOutcome,
    LevelFrame, RecordedAudio, RefineHints,
};

pub trait PcmConsumer: Send {
    fn next_chunk(&mut self) -> Option<Vec<u8>>;
}

pub trait AudioCapture: Send {
    fn take_live_consumer(&mut self) -> Option<Box<dyn PcmConsumer>>;
    fn stop(self: Box<Self>) -> Result<RecordedAudio, CoreError>;
}

pub trait AudioSource: Send + Sync {
    fn start(
        &self,
        device_id: Option<&str>,
        on_level: Box<dyn Fn(LevelFrame) + Send + Sync>,
        on_ready: oneshot::Sender<()>,
    ) -> Result<Box<dyn AudioCapture>, CoreError>;
}

#[async_trait]
pub trait AsrStream: Send {
    async fn send_audio(&mut self, pcm_i16_le: &[u8]) -> Result<(), CoreError>;
    async fn poll_partial(&mut self) -> Result<Option<String>, CoreError>;
    async fn finish(self: Box<Self>) -> Result<String, CoreError>;
}

#[async_trait]
pub trait StreamingAsr: Send + Sync {
    async fn connect(&self, cfg: AsrSessionConfig) -> Result<Box<dyn AsrStream>, CoreError>;
}

#[async_trait]
pub trait BatchAsr: Send + Sync {
    async fn transcribe(&self, audio: &RecordedAudio, cfg: &AsrSessionConfig) -> Result<String, CoreError>;
}

#[async_trait]
pub trait TextRefiner: Send + Sync {
    async fn refine(&self, raw_text: &str, hints: &RefineHints) -> Result<String, CoreError>;
}

pub trait ForegroundProbe: Send + Sync {
    fn current_target(&self) -> Result<ForegroundTarget, CoreError>;
}

pub trait TextInjector: Send + Sync {
    fn inject(
        &self,
        text: &str,
        expected: &ForegroundTarget,
        clipboard_only: bool,
    ) -> Result<InjectionOutcome, CoreError>;
}

pub trait HistoryStore: Send + Sync {
    fn insert_history(&self, entry: &HistoryEntry) -> Result<(), CoreError>;
}

pub trait EventSink: Send + Sync {
    fn emit_status(&self, status: DictationStatus);
    fn emit_level(&self, frame: LevelFrame);
}
