use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use voice_core::ports::TextRefiner;
use voice_core::{CoreError, RefineHints, ReplacementRule};

use crate::cleanup::clean_llm_output;
use crate::glossary::apply_replacement_rules;
use crate::prompt::build_system_prompt;

#[derive(Debug, Clone)]
pub struct LlmRefinerConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f32,
    /// Explicitly disables reasoning/thinking tokens (e.g. Qwen `enable_thinking: false`).
    pub disable_thinking: bool,
}

impl Default for LlmRefinerConfig {
    fn default() -> Self {
        Self {
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
            api_key: String::new(),
            model: "qwen-flash".into(),
            temperature: 0.2,
            disable_thinking: true,
        }
    }
}

pub struct OpenAiCompatibleRefiner {
    client: Client,
    config: LlmRefinerConfig,
    rules: Vec<ReplacementRule>,
}

impl OpenAiCompatibleRefiner {
    pub fn new(config: LlmRefinerConfig, rules: Vec<ReplacementRule>) -> Self {
        let client = Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            config,
            rules,
        }
    }
}

#[derive(Serialize)]
struct ChatRequest {
    model: String,
    temperature: f32,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    enable_thinking: Option<bool>,
    messages: Vec<ChatMessage>,
}

#[derive(Serialize)]
struct ChatMessage {
    role: &'static str,
    content: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: String,
}

#[async_trait]
impl TextRefiner for OpenAiCompatibleRefiner {
    async fn refine(&self, raw_text: &str, hints: &RefineHints) -> Result<String, CoreError> {
        let pre_replaced = apply_replacement_rules(raw_text, &self.rules);
        if self.config.api_key.is_empty() {
            return Ok(clean_llm_output(&pre_replaced));
        }

        let system_prompt = build_system_prompt(hints);
        let user_content = match &hints.selected_text {
            Some(selected) => format!("【选中原文】\n{selected}\n\n【语音指令】\n{pre_replaced}"),
            None => pre_replaced.clone(),
        };

        let estimated_tokens = ((user_content.chars().count() as f32) * 1.5).ceil() as u32;
        let max_tokens = estimated_tokens.clamp(64, 1_536);

        let payload = ChatRequest {
            model: self.config.model.clone(),
            temperature: self.config.temperature,
            max_tokens,
            enable_thinking: self.config.disable_thinking.then_some(false),
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: system_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: user_content,
                },
            ],
        };

        let url = format!("{}/chat/completions", self.config.base_url.trim_end_matches('/'));
        let resp = self
            .client
            .post(url)
            .bearer_auth(&self.config.api_key)
            .timeout(Duration::from_millis(hints.timeout_ms))
            .json(&payload)
            .send()
            .await
            .map_err(|e| CoreError::Refine(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(CoreError::Refine(format!(
                "LLM endpoint returned HTTP {}",
                resp.status()
            )));
        }

        let body: ChatResponse = resp
            .json()
            .await
            .map_err(|e| CoreError::Refine(e.to_string()))?;

        let content = body
            .choices
            .into_iter()
            .next()
            .map(|c| c.message.content)
            .ok_or_else(|| CoreError::Refine("LLM returned empty choices".into()))?;

        Ok(clean_llm_output(&content))
    }
}
