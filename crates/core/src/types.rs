use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DictationStatus {
    pub session: u64,
    #[serde(flatten)]
    pub phase: DictationPhase,
}

impl DictationStatus {
    pub fn idle(session: u64) -> Self {
        Self {
            session,
            phase: DictationPhase::Idle,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum DictationPhase {
    Idle,
    Listening {
        started_at_ms: u64,
        ready: bool,
        locked: bool,
        live_text: Option<String>,
        target_switched: bool,
    },
    Processing {
        stage: ProcessingStage,
        preview: Option<String>,
    },
    Done {
        text: String,
        raw_text: String,
        refined: bool,
        via: DeliveryVia,
        fallback_reason: Option<FallbackReason>,
        timings: TakeTimings,
    },
    Failed {
        code: FailureCode,
        message: String,
        recoverable_text: Option<String>,
    },
    Cancelled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingStage {
    Finalizing,
    Transcribing,
    Refining,
    Inserting,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryVia {
    Pasted,
    ClipboardFallback,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FallbackReason {
    TargetWindowChanged,
    SecureInputLocked,
    ElevatedWindowUipi,
    PasteTimeout,
    UserClipboardOnlyMode,
    NoFocusedInput,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    NoSpeech,
    Permission,
    Audio,
    Asr,
    Inject,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TakeTimings {
    pub record_ms: u64,
    pub asr_ms: u64,
    pub refine_ms: Option<u64>,
    pub inject_ms: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct LevelFrame {
    pub session: u64,
    pub rms: f32,
    pub peak: f32,
    pub speech_active: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActivationMode {
    HoldOrToggle,
    HoldOnly,
    ToggleOnly,
}

impl Default for ActivationMode {
    fn default() -> Self {
        Self::HoldOrToggle
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyPurpose {
    Dictate,
    VoiceEdit,
    Cancel,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyEdge {
    pub pressed: bool,
    pub at_ms: u64,
    pub purpose: HotkeyPurpose,
    pub chorded: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SceneCategory {
    Chat,
    Email,
    Doc,
    Code,
    Terminal,
    Custom,
}

impl Default for SceneCategory {
    fn default() -> Self {
        Self::Doc
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForegroundTarget {
    /// macOS Bundle ID (e.g. `com.microsoft.VSCode`) or Windows process name (e.g. `Code.exe`)
    pub app_id: String,
    pub app_name: String,
    pub process_id: u32,
    /// Platform window identifier (macOS CGWindowID or Windows root HWND as u64)
    pub window_id: u64,
}

impl ForegroundTarget {
    pub fn same_target(&self, other: &Self) -> bool {
        if self.window_id != 0 && other.window_id != 0 {
            self.window_id == other.window_id && self.process_id == other.process_id
        } else {
            self.process_id == other.process_id && self.app_id == other.app_id
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedAudio {
    pub sample_rate_hz: u32,
    pub channels: u16,
    /// 16 kHz mono signed 16-bit little-endian PCM bytes
    pub pcm_i16_le: Vec<u8>,
    pub duration_ms: u64,
    pub speech_detected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AsrSessionConfig {
    pub provider: String,
    pub language_hints: Vec<String>,
    pub hotwords: Vec<String>,
    pub sample_rate_hz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefineHints {
    pub scene: SceneCategory,
    pub scene_instruction: String,
    pub glossary: Vec<String>,
    pub selected_text: Option<String>,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum InjectionOutcome {
    Pasted {
        receipt_received: bool,
        elapsed_ms: u64,
    },
    ClipboardFallback {
        reason: FallbackReason,
        detail: Option<String>,
    },
}

fn default_openrouter_base_url() -> String {
    "https://openrouter.ai/api/v1".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    pub hotkey_binding: String,
    pub activation_mode: ActivationMode,
    pub hold_threshold_ms: u64,
    pub extra_recording_ms: u64,
    pub preferred_mic_id: Option<String>,
    #[serde(default = "default_openrouter_base_url")]
    pub openrouter_base_url: String,
    pub asr_provider: String,
    pub llm_provider: String,
    pub refine_enabled: bool,
    pub refine_timeout_ms: u64,
    pub clipboard_only_mode: bool,
    pub reliable_paste_enabled: bool,
    pub fixed_restore_delay_ms: u64,
    pub play_sound_cues: bool,
    pub save_history: bool,
    #[serde(default)]
    pub always_show_overlay: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            hotkey_binding: "RightOption".to_string(),
            activation_mode: ActivationMode::HoldOrToggle,
            hold_threshold_ms: 300,
            extra_recording_ms: 150,
            preferred_mic_id: None,
            openrouter_base_url: default_openrouter_base_url(),
            asr_provider: "google/gemini-3.1-flash-lite".to_string(),
            llm_provider: "google/gemini-3.1-flash-lite".to_string(),
            refine_enabled: true,
            refine_timeout_ms: 2_800,
            clipboard_only_mode: false,
            reliable_paste_enabled: true,
            fixed_restore_delay_ms: 120,
            play_sound_cues: true,
            save_history: true,
            always_show_overlay: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: String,
    pub created_at_ms: i64,
    pub raw_text: String,
    pub final_text: String,
    pub refined: bool,
    pub app_id: Option<String>,
    pub scene_id: Option<String>,
    pub asr_provider: String,
    pub llm_provider: Option<String>,
    pub duration_ms: u64,
    pub asr_ms: u64,
    pub refine_ms: Option<u64>,
    pub delivery_via: String,
    pub fallback_reason: Option<String>,
    pub starred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DictionaryEntry {
    pub id: String,
    pub term: String,
    pub enabled: bool,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplacementRule {
    pub id: String,
    pub pattern: String,
    pub replacement: String,
    pub is_regex: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSceneMapping {
    pub app_id: String,
    pub scene_id: SceneCategory,
    pub custom_prompt: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    Granted,
    Denied,
    NotDetermined,
    NotRequired,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PermissionSnapshot {
    pub microphone: PermissionState,
    pub accessibility: PermissionState,
    pub input_monitoring: PermissionState,
    pub platform: String,
}
