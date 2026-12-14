use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine;
use reqwest::{multipart, Client};
use serde::{Deserialize, Serialize};
use serde_json::json;
use voice_core::ports::BatchAsr;
use voice_core::{AsrSessionConfig, CoreError, RecordedAudio};

/// Normalizes a user-supplied OpenAI/OpenRouter-compatible Base URL so callers can safely append
/// `/audio/transcriptions` or `/chat/completions` without duplicating path segments.
pub fn normalize_api_base(raw: &str, default_base: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return default_base.trim_end_matches('/').to_string();
    }
    let stripped = trimmed
        .strip_suffix("/chat/completions")
        .or_else(|| trimmed.strip_suffix("/audio/transcriptions"))
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if stripped.is_empty() {
        default_base.trim_end_matches('/').to_string()
    } else {
        stripped.to_string()
    }
}

/// Returns whether a model ID should be invoked via multimodal `/chat/completions` (`input_audio`)
/// instead of the dedicated `/audio/transcriptions` multipart endpoint.
/// Explicit prefixes `chat:` and `stt:` override auto-detection.
pub fn parse_audio_route(raw_model: &str) -> (bool, String) {
    let trimmed = raw_model.trim();
    if let Some(m) = trimmed.strip_prefix("chat:") {
        return (true, m.trim().to_string());
    }
    if let Some(m) = trimmed.strip_prefix("stt:") {
        return (false, m.trim().to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_dedicated_stt = lower.contains("whisper")
        || lower.contains("transcribe")
        || lower.contains("scribe")
        || lower.contains("asr")
        || lower.contains("chirp")
        || lower.contains("voxtral")
        || lower.contains("sensevoice")
        || lower.contains("paraformer")
        || lower.contains("stt");
    (!is_dedicated_stt, trimmed.to_string())
}

/// Whole-utterance HTTP fallback compatible with OpenAI `/audio/transcriptions`,
/// Groq `whisper-large-v3-turbo`, SiliconFlow `FunAudioLLM/SenseVoiceSmall`, etc.
#[derive(Debug, Clone)]
pub struct HttpFallbackBatchAsr {
    client: Client,
    pub endpoint: String,
    pub api_key: String,
    pub model: String,
}

impl HttpFallbackBatchAsr {
    pub fn new(
        endpoint: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            endpoint: endpoint.into(),
            api_key: api_key.into(),
            model: model.into(),
        }
    }
}

#[derive(Deserialize)]
struct TranscriptionResp {
    text: String,
}

/// Wraps signed 16-bit little-endian PCM bytes with a standard 44-byte RIFF/WAVE header.
pub fn encode_wav_pcm16(pcm_i16_le: &[u8], sample_rate_hz: u32, channels: u16) -> Vec<u8> {
    let data_len = pcm_i16_le.len() as u32;
    let byte_rate = sample_rate_hz * (channels as u32) * 2;
    let block_align = channels * 2;
    let riff_size = 36u32.saturating_add(data_len);

    let mut wav = Vec::with_capacity(44 + pcm_i16_le.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format = 1
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate_hz.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm_i16_le);
    wav
}

#[async_trait]
impl BatchAsr for HttpFallbackBatchAsr {
    async fn transcribe(
        &self,
        audio: &RecordedAudio,
        cfg: &AsrSessionConfig,
    ) -> Result<String, CoreError> {
        if audio.pcm_i16_le.is_empty() {
            return Err(CoreError::Asr("录音数据为空".into()));
        }
        if self.endpoint.trim().is_empty() || self.api_key.trim().is_empty() {
            return Err(CoreError::Asr("未配置语音识别 API Key 或接口地址".into()));
        }

        let wav_bytes = encode_wav_pcm16(&audio.pcm_i16_le, audio.sample_rate_hz, audio.channels);
        let file_part = multipart::Part::bytes(wav_bytes)
            .file_name("dictation.wav")
            .mime_str("audio/wav")
            .map_err(|e| CoreError::Asr(e.to_string()))?;

        let mut form = multipart::Form::new()
            .part("file", file_part)
            .text("model", self.model.clone());

        if cfg.language_hints.len() == 1 {
            form = form.text("language", cfg.language_hints[0].clone());
        }
        if !cfg.hotwords.is_empty() {
            form = form.text("prompt", cfg.hotwords.join(", "));
        }

        let resp = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .multipart(form)
            .send()
            .await
            .map_err(|e| CoreError::Asr(format!("ASR 请求失败: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(CoreError::Asr(format!(
                "ASR 接口返回 HTTP {status}: {detail}"
            )));
        }

        let parsed: TranscriptionResp = resp
            .json()
            .await
            .map_err(|e| CoreError::Asr(format!("解析 ASR 响应失败: {e}")))?;

        Ok(parsed.text)
    }
}

/// Multimodal Chat Completions ASR (`POST {base_url}/chat/completions` with `input_audio` WAV).
/// Works on OpenRouter / OpenAI-compatible gateways with models such as `google/gemini-2.5-flash`
/// or `google/gemini-2.5-flash-lite` even when dedicated `/audio/transcriptions` models are blocked
/// by workspace guardrails.
#[derive(Debug, Clone)]
pub struct ChatAudioBatchAsr {
    client: Client,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl ChatAudioBatchAsr {
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            base_url: base_url.into(),
            api_key: api_key.into(),
            model: model.into(),
        }
    }
}

#[derive(Deserialize)]
struct ChatAudioResp {
    choices: Vec<ChatAudioChoice>,
}

#[derive(Deserialize)]
struct ChatAudioChoice {
    message: ChatAudioMsg,
}

#[derive(Deserialize)]
struct ChatAudioMsg {
    content: Option<String>,
}

#[async_trait]
impl BatchAsr for ChatAudioBatchAsr {
    async fn transcribe(
        &self,
        audio: &RecordedAudio,
        cfg: &AsrSessionConfig,
    ) -> Result<String, CoreError> {
        if audio.pcm_i16_le.is_empty() {
            return Err(CoreError::Asr("录音数据为空".into()));
        }
        if self.base_url.trim().is_empty() || self.api_key.trim().is_empty() {
            return Err(CoreError::Asr("未配置语音识别 API Key 或 Base URL".into()));
        }

        let wav_bytes = encode_wav_pcm16(&audio.pcm_i16_le, audio.sample_rate_hz, audio.channels);
        let audio_b64 = BASE64_STD.encode(&wav_bytes);
        let endpoint = format!(
            "{}/chat/completions",
            normalize_api_base(&self.base_url, "https://openrouter.ai/api/v1")
        );

        let mut instruction =
            String::from("请严格逐字听写这段音频，一字不差地还原说话人说出的每一个词与原句顺序，严禁概括、严禁意译、严禁替换同义词、严禁润色改写。只输出听写结果本身。");
        if !cfg.hotwords.is_empty() {
            instruction.push_str(" 仅用于修正同音专有名词拼写：");
            instruction.push_str(&cfg.hotwords.join("、"));
        }

        let body = json!({
            "model": self.model,
            "temperature": 0.0,
            "messages": [
                {
                    "role": "system",
                    "content": "You are a strict verbatim Speech-to-Text (ASR) engine, NOT a summarizer or editor. Transcribe the spoken audio word-for-word in the exact original wording, language, and order. NEVER paraphrase, NEVER summarize, NEVER replace words with synonyms, NEVER rewrite sentences, and NEVER answer the speaker. Output ONLY the exact transcript."
                },
                {
                    "role": "user",
                    "content": [
                        {
                            "type": "text",
                            "text": instruction
                        },
                        {
                            "type": "input_audio",
                            "input_audio": {
                                "data": audio_b64,
                                "format": "wav"
                            }
                        }
                    ]
                }
            ]
        });

        let resp = self
            .client
            .post(&endpoint)
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| CoreError::Asr(format!("多模态音频转写请求失败: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(CoreError::Asr(format!(
                "多模态转写接口 ({endpoint}) 返回 HTTP {status}: {detail}"
            )));
        }

        let parsed: ChatAudioResp = resp
            .json()
            .await
            .map_err(|e| CoreError::Asr(format!("解析多模态转写响应失败: {e}")))?;

        let text = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .unwrap_or_default()
            .trim()
            .to_string();

        if text.is_empty() {
            return Err(CoreError::Asr("多模态转写返回内容为空".into()));
        }
        Ok(text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRouterModelOption {
    pub id: String,
    pub name: String,
    /// `"stt"` for `/audio/transcriptions`, `"chat_audio"` for multimodal `/chat/completions`, `"text"` for LLM.
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRouterModelsSnapshot {
    pub asr_models: Vec<OpenRouterModelOption>,
    pub llm_models: Vec<OpenRouterModelOption>,
    pub source_endpoint: String,
}

#[derive(Deserialize)]
struct ModelsListResp {
    #[serde(default)]
    data: Vec<ModelRow>,
}

#[derive(Deserialize)]
struct ModelRow {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    architecture: Option<ModelArch>,
    #[serde(default)]
    endpoints: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ModelArch {
    #[serde(default)]
    input_modalities: Vec<String>,
    #[serde(default)]
    output_modalities: Vec<String>,
}

/// Fetches live models currently allowed by the caller's OpenRouter API Key & organization guardrails
/// via `GET {base_url}/models/user?output_modalities=all` (falling back to `{base_url}/models` for
/// custom OpenAI-compatible gateways).
pub async fn fetch_openrouter_user_models(
    raw_base_url: &str,
    api_key: &str,
) -> Result<OpenRouterModelsSnapshot, CoreError> {
    if api_key.trim().is_empty() {
        return Err(CoreError::Asr("尚未保存 OpenRouter API Key".into()));
    }
    let base = normalize_api_base(raw_base_url, "https://openrouter.ai/api/v1");
    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_else(|_| Client::new());

    let primary_url = format!("{base}/models/user?output_modalities=all");
    let fallback_url = format!("{base}/models");

    let (source_endpoint, resp) = match client.get(&primary_url).bearer_auth(api_key).send().await {
        Ok(r) if r.status().is_success() => (primary_url, r),
        Ok(r) if r.status().as_u16() == 404 || r.status().as_u16() == 405 => {
            let r2 = client
                .get(&fallback_url)
                .bearer_auth(api_key)
                .send()
                .await
                .map_err(|e| CoreError::Asr(format!("拉取模型列表失败: {e}")))?;
            (fallback_url, r2)
        }
        Ok(r) => (primary_url, r),
        Err(e) => return Err(CoreError::Asr(format!("拉取模型列表失败: {e}"))),
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let detail = resp.text().await.unwrap_or_default();
        return Err(CoreError::Asr(format!(
            "拉取模型列表 ({source_endpoint}) 返回 HTTP {status}: {detail}"
        )));
    }

    let parsed: ModelsListResp = resp
        .json()
        .await
        .map_err(|e| CoreError::Asr(format!("解析模型列表失败: {e}")))?;

    let mut stt_models = Vec::new();
    let mut chat_audio_models = Vec::new();
    let mut llm_models = Vec::new();

    for row in parsed.data {
        let display_name = row.name.unwrap_or_else(|| row.id.clone());
        let endpoints = row.endpoints.unwrap_or_default();
        let (in_mods, out_mods) = match row.architecture {
            Some(a) => (a.input_modalities, a.output_modalities),
            None => (Vec::new(), Vec::new()),
        };

        let has_stt_ep = endpoints.iter().any(|e| e.contains("audio/transcriptions"));
        let has_chat_ep =
            endpoints.is_empty() || endpoints.iter().any(|e| e.contains("chat/completions"));
        let has_audio_in = in_mods.iter().any(|m| m == "audio");
        let has_transcription_out = out_mods.iter().any(|m| m == "transcription");
        let has_text_out = out_mods.is_empty() || out_mods.iter().any(|m| m == "text");

        if has_stt_ep || has_transcription_out {
            stt_models.push(OpenRouterModelOption {
                id: row.id.clone(),
                name: display_name.clone(),
                mode: "stt".into(),
            });
        } else if has_audio_in && has_chat_ep {
            chat_audio_models.push(OpenRouterModelOption {
                id: row.id.clone(),
                name: display_name.clone(),
                mode: "chat_audio".into(),
            });
        }

        if has_text_out && has_chat_ep && !has_transcription_out {
            llm_models.push(OpenRouterModelOption {
                id: row.id,
                name: display_name,
                mode: "text".into(),
            });
        }
    }

    stt_models.extend(chat_audio_models);

    Ok(OpenRouterModelsSnapshot {
        asr_models: stt_models,
        llm_models,
        source_endpoint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_44_byte_wav_header() {
        let pcm = vec![0u8; 320];
        let wav = encode_wav_pcm16(&pcm, 16_000, 1);
        assert_eq!(wav.len(), 44 + 320);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 320);
    }

    #[test]
    fn normalizes_base_url_and_routes_models() {
        assert_eq!(
            normalize_api_base(
                "https://openrouter.ai/api/v1/chat/completions/",
                "https://openrouter.ai/api/v1"
            ),
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(
            parse_audio_route("google/gemini-2.5-flash"),
            (true, "google/gemini-2.5-flash".into())
        );
        assert_eq!(
            parse_audio_route("openai/whisper-large-v3"),
            (false, "openai/whisper-large-v3".into())
        );
        assert_eq!(
            parse_audio_route("stt:custom/my-model"),
            (false, "custom/my-model".into())
        );
    }
}
