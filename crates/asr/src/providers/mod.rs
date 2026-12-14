pub mod aliyun;
pub mod http_fallback;
pub mod local_sherpa;
pub mod volcengine;

pub use aliyun::AliyunFunAsrProvider;
pub use http_fallback::{
    fetch_openrouter_user_models, normalize_api_base, parse_audio_route, ChatAudioBatchAsr,
    HttpFallbackBatchAsr, OpenRouterModelOption, OpenRouterModelsSnapshot,
};
pub use local_sherpa::{
    download_local_paraformer_model, LocalModelFiles, LocalSherpaStreamingAsr,
    LOCAL_PARAFORMER_ARCHIVE_URL, LOCAL_PARAFORMER_MODEL_ID,
};
pub use volcengine::VolcengineDoubaoAsrProvider;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AsrProviderKind {
    VolcengineDoubao,
    AliyunFunAsr,
    DeepgramNova3,
    LocalSherpa,
}
