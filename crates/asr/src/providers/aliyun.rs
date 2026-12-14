use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use uuid::Uuid;
use voice_core::ports::{AsrStream, StreamingAsr};
use voice_core::{AsrSessionConfig, CoreError};

/// Streaming WebSocket adapter for Aliyun Bailian Fun-ASR Realtime (`fun-asr-realtime`).
#[derive(Debug, Clone)]
pub struct AliyunFunAsrProvider {
    pub endpoint: String,
    pub api_key: String,
    pub model: String,
}

impl AliyunFunAsrProvider {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            endpoint: "wss://dashscope.aliyuncs.com/api-ws/v1/inference/".into(),
            api_key: api_key.into(),
            model: "fun-asr-realtime".into(),
        }
    }
}

struct AliyunStream {
    task_id: String,
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    accumulated: Vec<String>,
    latest_partial: String,
}

impl AliyunStream {
    fn handle_server_json(&mut self, text: &str) -> Result<bool, CoreError> {
        let v: Value =
            serde_json::from_str(text).map_err(|e| CoreError::Asr(format!("WS JSON 错误: {e}")))?;
        let event = v["header"]["event"].as_str().unwrap_or("");
        match event {
            "result-generated" => {
                if let Some(sentence) = v["payload"]["output"]["sentence"]["text"].as_str() {
                    let is_end = v["payload"]["output"]["sentence"]["sentence_end"]
                        .as_bool()
                        .unwrap_or(false);
                    if is_end {
                        self.accumulated.push(sentence.to_string());
                        self.latest_partial.clear();
                    } else {
                        self.latest_partial = sentence.to_string();
                    }
                }
                Ok(false)
            }
            "task-finished" => Ok(true),
            "task-failed" => {
                let msg = v["header"]["error_message"]
                    .as_str()
                    .unwrap_or("Fun-ASR task failed");
                Err(CoreError::Asr(msg.to_string()))
            }
            _ => Ok(false),
        }
    }

    fn current_transcript(&self) -> String {
        let mut combined = self.accumulated.join("");
        if !self.latest_partial.is_empty() {
            combined.push_str(&self.latest_partial);
        }
        combined
    }
}

#[async_trait]
impl AsrStream for AliyunStream {
    async fn send_audio(&mut self, pcm_i16_le: &[u8]) -> Result<(), CoreError> {
        self.ws
            .send(Message::Binary(pcm_i16_le.to_vec().into()))
            .await
            .map_err(|e| CoreError::Asr(format!("发送音频分片失败: {e}")))
    }

    async fn poll_partial(&mut self) -> Result<Option<String>, CoreError> {
        match tokio::time::timeout(std::time::Duration::from_millis(5), self.ws.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => {
                let _ = self.handle_server_json(&txt)?;
                let cur = self.current_transcript();
                Ok((!cur.is_empty()).then_some(cur))
            }
            Ok(Some(Err(e))) => Err(CoreError::Asr(format!("接收流式结果失败: {e}"))),
            _ => Ok(None),
        }
    }

    async fn finish(mut self: Box<Self>) -> Result<String, CoreError> {
        let finish_msg = json!({
            "header": {
                "action": "finish-task",
                "task_id": self.task_id,
                "streaming": "duplex"
            },
            "payload": {
                "input": {}
            }
        });

        self.ws
            .send(Message::Text(finish_msg.to_string().into()))
            .await
            .map_err(|e| CoreError::Asr(format!("发送 finish-task 失败: {e}")))?;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(std::time::Duration::from_millis(300), self.ws.next()).await {
                Ok(Some(Ok(Message::Text(txt)))) => {
                    if self.handle_server_json(&txt)? {
                        break;
                    }
                }
                Ok(Some(Ok(Message::Close(_)))) | Ok(None) => break,
                Ok(Some(Err(e))) => return Err(CoreError::Asr(e.to_string())),
                _ => continue,
            }
        }

        let _ = self.ws.close(None).await;
        Ok(self.current_transcript())
    }
}

#[async_trait]
impl StreamingAsr for AliyunFunAsrProvider {
    async fn connect(&self, cfg: AsrSessionConfig) -> Result<Box<dyn AsrStream>, CoreError> {
        if self.api_key.trim().is_empty() {
            return Err(CoreError::Asr("missing Aliyun DashScope api_key".into()));
        }

        let mut req = self
            .endpoint
            .as_str()
            .into_client_request()
            .map_err(|e| CoreError::Asr(e.to_string()))?;
        let auth_val = HeaderValue::from_str(&format!("bearer {}", self.api_key))
            .map_err(|e| CoreError::Asr(e.to_string()))?;
        req.headers_mut().insert("Authorization", auth_val);

        let (mut ws, _) = connect_async(req)
            .await
            .map_err(|e| CoreError::Asr(format!("连接百炼 Fun-ASR WebSocket 失败: {e}")))?;

        let task_id = Uuid::new_v4().simple().to_string();
        let run_task = json!({
            "header": {
                "action": "run-task",
                "task_id": task_id,
                "streaming": "duplex"
            },
            "payload": {
                "task_group": "audio",
                "task": "asr",
                "function": "recognition",
                "model": self.model,
                "parameters": {
                    "format": "pcm",
                    "sample_rate": cfg.sample_rate_hz,
                    "language_hints": cfg.language_hints
                },
                "input": {}
            }
        });

        ws.send(Message::Text(run_task.to_string().into()))
            .await
            .map_err(|e| CoreError::Asr(format!("发送 run-task 失败: {e}")))?;

        Ok(Box::new(AliyunStream {
            task_id,
            ws,
            accumulated: Vec::new(),
            latest_partial: String::new(),
        }))
    }
}
