pub mod commands;
pub mod logger;
pub mod windows;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tokio::sync::Mutex;
use voice_asr::{
    normalize_api_base, parse_audio_route, AliyunFunAsrProvider, ChatAudioBatchAsr,
    HttpFallbackBatchAsr, LocalSherpaStreamingAsr,
};
use voice_audio::CpalAudioSource;
use voice_core::ports::{AsrStream, BatchAsr, EventSink, StreamingAsr, TextRefiner};
use voice_core::{
    ActivationAction, ActivationMachine, AppSettings, AsrSessionConfig, CoreError, DictationEngine,
    DictationPhase, DictationStatus, EngineDeps, HotkeyEdge, LevelFrame, RecordedAudio,
    RefineHints, SceneRouter,
};
use voice_platform::{ClipboardBackend, GlobalHotkeyListener, TransactionTextInjector};
use voice_refine::{LlmRefinerConfig, OpenAiCompatibleRefiner};
use voice_storage::{FileSecretStore, OsKeyringSecretStore, SecretStore, SqliteStorage};

use crate::logger::RuntimeLogger;

pub const EVENT_DICTATION_STATUS: &str = "dictation:status";
pub const EVENT_DICTATION_LEVEL: &str = "dictation:level";

#[derive(Debug, Clone, Default)]
pub struct LocalAsrDownloadState {
    pub downloading: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub extracting: bool,
    pub error: Option<String>,
}

pub struct AppState {
    pub engine: Arc<DictationEngine>,
    pub activation: Arc<Mutex<ActivationMachine>>,
    pub settings: Mutex<AppSettings>,
    pub settings_path: PathBuf,
    pub models_dir: PathBuf,
    pub local_sherpa: Arc<LocalSherpaStreamingAsr>,
    pub local_download: Arc<std::sync::Mutex<LocalAsrDownloadState>>,
    pub storage: Arc<SqliteStorage>,
    pub secrets: Arc<dyn SecretStore>,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub hotkey: Arc<dyn GlobalHotkeyListener>,
    pub logger: Arc<RuntimeLogger>,
}

/// Bridges Rust core status & throttled 30Hz level frames to both WebViews and runtime log file.
struct TauriEventSink {
    app: AppHandle,
    logger: Arc<RuntimeLogger>,
    last_level_emit: std::sync::Mutex<Instant>,
}

impl TauriEventSink {
    fn new(app: AppHandle, logger: Arc<RuntimeLogger>) -> Self {
        Self {
            app,
            logger,
            last_level_emit: std::sync::Mutex::new(Instant::now() - Duration::from_secs(1)),
        }
    }
}

impl EventSink for TauriEventSink {
    fn emit_status(&self, status: DictationStatus) {
        match &status.phase {
            DictationPhase::Failed { code, message, .. } => {
                self.logger.log(
                    "ERROR",
                    format!("session={} failed ({code:?}): {message}", status.session),
                );
            }
            DictationPhase::Done {
                via,
                fallback_reason,
                refined,
                timings,
                ..
            } => {
                self.logger.log(
                    "INFO",
                    format!(
                        "session={} done via={via:?} reason={fallback_reason:?} refined={refined} record={}ms asr={}ms refine={:?}ms inject={}ms",
                        status.session,
                        timings.record_ms,
                        timings.asr_ms,
                        timings.refine_ms,
                        timings.inject_ms
                    ),
                );
            }
            DictationPhase::Processing { stage, .. } => {
                self.logger.log(
                    "INFO",
                    format!("session={} processing stage={stage:?}", status.session),
                );
            }
            DictationPhase::Listening { ready, locked, .. } => {
                self.logger.log(
                    "INFO",
                    format!(
                        "session={} listening ready={ready} locked={locked}",
                        status.session
                    ),
                );
            }
            other => {
                self.logger.log("INFO", format!("session={} phase={other:?}", status.session));
            }
        }
        let _ = self.app.emit(EVENT_DICTATION_STATUS, &status);
    }

    fn emit_level(&self, frame: LevelFrame) {
        if let Ok(mut last) = self.last_level_emit.lock() {
            if last.elapsed() < Duration::from_millis(33) {
                return;
            }
            *last = Instant::now();
        }
        let _ = self.app.emit(EVENT_DICTATION_LEVEL, &frame);
    }
}

/// Reads the latest API Key from OS Keychain on each dictation session (hot-reload without restart).
struct DynamicStreamingAsr {
    secrets: Arc<dyn SecretStore>,
    local_sherpa: Arc<LocalSherpaStreamingAsr>,
    logger: Arc<RuntimeLogger>,
}

#[async_trait]
impl StreamingAsr for DynamicStreamingAsr {
    async fn connect(&self, cfg: AsrSessionConfig) -> Result<Box<dyn AsrStream>, CoreError> {
        if cfg.provider == "local_sherpa" {
            self.logger
                .log("INFO", "启动本机离线实时流式识别 (sherpa-onnx Paraformer)…");
            return self.local_sherpa.connect(cfg).await;
        }
        if cfg.provider == "aliyun_funasr" {
            let key = self
                .secrets
                .get_secret("aliyun_dashscope")
                .ok()
                .flatten()
                .unwrap_or_default();
            if !key.trim().is_empty() {
                self.logger.log("INFO", "连接阿里云百炼 Fun-ASR Realtime 流式识别…");
                return AliyunFunAsrProvider::new(key).connect(cfg).await;
            }
        }
        Err(CoreError::Asr(
            "skip streaming asr; use configured batch provider".into(),
        ))
    }
}

struct DynamicBatchAsr {
    secrets: Arc<dyn SecretStore>,
    settings_path: PathBuf,
    logger: Arc<RuntimeLogger>,
}

fn resolve_openrouter_stt_model(configured: &str) -> String {
    if configured.contains('/') {
        configured.to_string()
    } else {
        "google/gemini-3.1-flash-lite".to_string()
    }
}

fn resolve_openrouter_llm_model(configured: &str) -> String {
    if configured.contains('/') {
        configured.to_string()
    } else {
        "google/gemini-3.1-flash-lite".to_string()
    }
}

#[async_trait]
impl BatchAsr for DynamicBatchAsr {
    async fn transcribe(
        &self,
        audio: &RecordedAudio,
        cfg: &AsrSessionConfig,
    ) -> Result<String, CoreError> {
        if cfg.provider == "local_sherpa" {
            return Err(CoreError::Asr(
                "本地离线语音模型尚未就绪，请前往「设置与密钥」点击一键下载（约 220MB）或切回 OpenRouter 云端模型".into(),
            ));
        }
        let openrouter_key = self
            .secrets
            .get_secret("openrouter")
            .ok()
            .flatten()
            .unwrap_or_default();
        if !openrouter_key.trim().is_empty() {
            let settings = load_settings(&self.settings_path);
            let base_url =
                normalize_api_base(&settings.openrouter_base_url, "https://openrouter.ai/api/v1");
            let raw_model = resolve_openrouter_stt_model(&cfg.provider);
            let (use_chat_audio, model) = parse_audio_route(&raw_model);
            if use_chat_audio {
                self.logger.log(
                    "INFO",
                    format!("调用 OpenRouter 多模态转写 ({base_url}/chat/completions)，模型: {model}"),
                );
                return ChatAudioBatchAsr::new(base_url, openrouter_key, model)
                    .transcribe(audio, cfg)
                    .await;
            }
            let endpoint = format!("{base_url}/audio/transcriptions");
            self.logger
                .log("INFO", format!("调用 OpenRouter STT ({endpoint})，模型: {model}"));
            return HttpFallbackBatchAsr::new(endpoint, openrouter_key, model)
                .transcribe(audio, cfg)
                .await;
        }

        let key = self
            .secrets
            .get_secret("openai_asr")
            .ok()
            .flatten()
            .unwrap_or_default();
        if key.trim().is_empty() {
            return Err(CoreError::Asr(
                "尚未配置语音识别模型 API Key，请前往「设置与密钥」填入 OpenRouter / 阿里云百炼 / OpenAI 密钥".into(),
            ));
        }
        self.logger.log("INFO", "调用 OpenAI 兼容 HTTP 整段 ASR 接口…");
        HttpFallbackBatchAsr::new(
            "https://api.openai.com/v1/audio/transcriptions",
            key,
            "whisper-1",
        )
        .transcribe(audio, cfg)
        .await
    }
}

struct DynamicTextRefiner {
    secrets: Arc<dyn SecretStore>,
    storage: Arc<SqliteStorage>,
    settings_path: PathBuf,
    logger: Arc<RuntimeLogger>,
}

#[async_trait]
impl TextRefiner for DynamicTextRefiner {
    async fn refine(&self, raw_text: &str, hints: &RefineHints) -> Result<String, CoreError> {
        let rules = self.storage.list_replacement_rules().unwrap_or_default();
        let openrouter_key = self
            .secrets
            .get_secret("openrouter")
            .ok()
            .flatten()
            .unwrap_or_default();
        if !openrouter_key.trim().is_empty() {
            let settings = load_settings(&self.settings_path);
            let base_url =
                normalize_api_base(&settings.openrouter_base_url, "https://openrouter.ai/api/v1");
            let model = resolve_openrouter_llm_model(&settings.llm_provider);
            self.logger.log(
                "INFO",
                format!("调用 OpenRouter 润色 ({base_url}/chat/completions)，模型: {model}"),
            );
            let cfg = LlmRefinerConfig {
                base_url,
                api_key: openrouter_key,
                model,
                temperature: 0.0,
                disable_thinking: false,
            };
            return OpenAiCompatibleRefiner::new(cfg, rules)
                .refine(raw_text, hints)
                .await;
        }

        let dashscope_key = self
            .secrets
            .get_secret("aliyun_dashscope")
            .ok()
            .flatten()
            .unwrap_or_default();
        if dashscope_key.trim().is_empty() {
            self.logger.log("WARN", "未配置润色模型 Key，仅执行本地词典与格式清洗");
        }
        let mut cfg = LlmRefinerConfig::default();
        cfg.api_key = dashscope_key;
        OpenAiCompatibleRefiner::new(cfg, rules)
            .refine(raw_text, hints)
            .await
    }
}

fn load_settings(path: &PathBuf) -> AppSettings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(path: &PathBuf, settings: &AppSettings) {
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(path, json);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("voice-input.db");
            let settings_path = data_dir.join("settings.json");
            let log_path = data_dir.join("voice-input.log");
            let models_dir = data_dir.join("models");
            let local_sherpa = Arc::new(LocalSherpaStreamingAsr::new(&models_dir));
            let local_download = Arc::new(std::sync::Mutex::new(LocalAsrDownloadState::default()));

            let logger = Arc::new(RuntimeLogger::with_app(log_path, app.handle().clone()));
            logger.log("INFO", "VoiceInput 启动初始化…");

            let storage = Arc::new(
                SqliteStorage::open(db_path)
                    .or_else(|_| SqliteStorage::open_in_memory())
                    .expect("failed to initialize sqlite storage"),
            );
            let secrets: Arc<dyn SecretStore> =
                if std::env::var("VOICE_INPUT_USE_KEYCHAIN").as_deref() == Ok("1") {
                    Arc::new(OsKeyringSecretStore::new())
                } else {
                    Arc::new(FileSecretStore::open(data_dir.join("secrets.json")))
                };

            let settings = load_settings(&settings_path);
            let mappings = storage.list_scene_mappings().unwrap_or_default();

            #[cfg(target_os = "macos")]
            let platform = Arc::new(voice_platform::macos::MacOsPlatform::new());
            #[cfg(not(target_os = "macos"))]
            let platform = Arc::new(voice_platform::windows::WindowsPlatform);

            let injector = Arc::new(TransactionTextInjector::new(
                platform.clone(),
                platform.clone(),
                platform.clone(),
            ));

            let engine = Arc::new(DictationEngine::new(
                EngineDeps {
                    audio: Arc::new(CpalAudioSource::default()),
                    streaming_asr: Some(Arc::new(DynamicStreamingAsr {
                        secrets: Arc::clone(&secrets),
                        local_sherpa: Arc::clone(&local_sherpa),
                        logger: Arc::clone(&logger),
                    })),
                    batch_asr: Arc::new(DynamicBatchAsr {
                        secrets: Arc::clone(&secrets),
                        settings_path: settings_path.clone(),
                        logger: Arc::clone(&logger),
                    }),
                    refiner: Arc::new(DynamicTextRefiner {
                        secrets: Arc::clone(&secrets),
                        storage: Arc::clone(&storage),
                        settings_path: settings_path.clone(),
                        logger: Arc::clone(&logger),
                    }),
                    foreground: platform.clone(),
                    injector,
                    history: storage.clone(),
                    events: Arc::new(TauriEventSink::new(
                        app.handle().clone(),
                        Arc::clone(&logger),
                    )),
                },
                settings.clone(),
                SceneRouter::new(mappings),
            ));

            if let Ok(entries) = storage.list_dictionary() {
                let terms: Vec<String> = entries
                    .into_iter()
                    .filter(|e| e.enabled)
                    .map(|e| e.term)
                    .collect();
                if !terms.is_empty() {
                    logger.log("INFO", format!("已加载个人词典词条 {} 条", terms.len()));
                    let engine_for_dict = Arc::clone(&engine);
                    tauri::async_runtime::spawn(async move {
                        engine_for_dict.update_glossary(terms).await;
                    });
                }
            }

            let activation = Arc::new(Mutex::new(ActivationMachine::new(
                settings.activation_mode,
                settings.hold_threshold_ms,
                settings.extra_recording_ms,
            )));

            let engine_for_hk = Arc::clone(&engine);
            let activation_for_hk = Arc::clone(&activation);
            let app_for_hk = app.handle().clone();
            let logger_for_hk = Arc::clone(&logger);
            if let Err(err) = platform.start(
                &settings.hotkey_binding,
                Box::new(move |edge: HotkeyEdge| {
                    let engine = Arc::clone(&engine_for_hk);
                    let activation = Arc::clone(&activation_for_hk);
                    let handle = app_for_hk.clone();
                    tauri::async_runtime::spawn(async move {
                        let action = activation.lock().await.on_edge(edge);
                        match action {
                            ActivationAction::Start { locked, .. } => {
                                let _ = engine.start_listening(locked).await;
                                windows::show_overlay_without_focus(&handle);
                            }
                            ActivationAction::Lock => {
                                engine.mark_locked().await;
                            }
                            ActivationAction::StopWithTail { extra_recording_ms } => {
                                let _ = engine.stop_and_process(extra_recording_ms).await;
                            }
                            ActivationAction::Cancel => {
                                if engine.cancel().await {
                                    windows::hide_overlay_window(&handle);
                                }
                            }
                            ActivationAction::None => {}
                        }
                    });
                }),
            ) {
                logger_for_hk.log("WARN", format!("全局热键监听暂未启动: {err}"));
            } else {
                logger.log(
                    "INFO",
                    format!("全局热键监听已启动: {}", settings.hotkey_binding),
                );
            }

            if let (Ok(show_item), Ok(dictate_item), Ok(float_item), Ok(quit_item)) = (
                MenuItem::with_id(app, "show_main", "打开 VoiceInput 主界面", true, None::<&str>),
                MenuItem::with_id(app, "toggle_dictate", "开始 / 停止语音输入", true, None::<&str>),
                MenuItem::with_id(app, "toggle_overlay", "显示 / 隐藏悬浮胶囊", true, None::<&str>),
                MenuItem::with_id(app, "quit", "退出 VoiceInput", true, None::<&str>),
            ) {
                if let Ok(menu) =
                    Menu::with_items(app, &[&show_item, &dictate_item, &float_item, &quit_item])
                {
                    let mut tray_builder = TrayIconBuilder::new()
                        .menu(&menu)
                        .tooltip("VoiceInput 全局语音输入");
                    if let Some(icon) = app.default_window_icon().cloned() {
                        tray_builder = tray_builder.icon(icon);
                    }
                    #[cfg(target_os = "macos")]
                    {
                        tray_builder = tray_builder.title("Voice");
                    }
                    let engine_for_tray = Arc::clone(&engine);
                    let _ = tray_builder
                        .show_menu_on_left_click(cfg!(target_os = "macos"))
                        .on_tray_icon_event(|tray, event| {
                            if let TrayIconEvent::Click {
                                button: MouseButton::Left,
                                button_state: MouseButtonState::Up,
                                ..
                            } = event
                            {
                                #[cfg(not(target_os = "macos"))]
                                if let Some(main) = tray.app_handle().get_webview_window("main") {
                                    let _ = main.unminimize();
                                    let _ = main.show();
                                    let _ = main.set_focus();
                                }
                                #[cfg(target_os = "macos")]
                                let _ = tray;
                            }
                        })
                        .on_menu_event(move |app_handle, event| match event.id.as_ref() {
                            "show_main" => {
                                if let Some(main) = app_handle.get_webview_window("main") {
                                    let _ = main.unminimize();
                                    let _ = main.show();
                                    let _ = main.set_focus();
                                }
                            }
                            "toggle_dictate" => {
                                let eng = Arc::clone(&engine_for_tray);
                                let handle = app_handle.clone();
                                tauri::async_runtime::spawn(async move {
                                    let st = eng.status().await;
                                    if matches!(st.phase, DictationPhase::Listening { .. }) {
                                        let _ = eng.stop_and_process(150).await;
                                    } else {
                                        windows::show_overlay_without_focus(&handle);
                                        let _ = eng.start_listening(true).await;
                                    }
                                });
                            }
                            "toggle_overlay" => {
                                let _ = windows::toggle_overlay_window(app_handle);
                            }
                            "quit" => app_handle.exit(0),
                            _ => {}
                        })
                        .build(app);
                }
            }

            if let Some(main_win) = app.get_webview_window("main") {
                let win_clone = main_win.clone();
                main_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win_clone.hide();
                    }
                });
            }

            if settings.asr_provider == "local_sherpa" && local_sherpa.is_model_installed() {
                let warmup_asr = Arc::clone(&local_sherpa);
                let warmup_log = Arc::clone(&logger);
                tauri::async_runtime::spawn(async move {
                    let cfg = AsrSessionConfig {
                        provider: "local_sherpa".into(),
                        language_hints: vec!["zh".into(), "en".into()],
                        hotwords: vec![],
                        sample_rate_hz: 16_000,
                    };
                    match warmup_asr.connect(cfg).await {
                        Ok(_) => warmup_log.log("INFO", "本地 sherpa-onnx 流式模型预热完成"),
                        Err(err) => warmup_log.log("WARN", format!("本地模型预热失败: {err}")),
                    }
                });
            }

            let always_show_overlay = settings.always_show_overlay;
            app.manage(AppState {
                engine,
                activation,
                settings: Mutex::new(settings),
                settings_path,
                models_dir,
                local_sherpa,
                local_download,
                storage,
                secrets,
                clipboard: platform.clone(),
                hotkey: platform,
                logger,
            });

            windows::configure_overlay_window(app.handle(), always_show_overlay);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_dictation_status,
            commands::trigger_manual_toggle,
            commands::cancel_dictation,
            commands::retry_paste_last,
            commands::copy_text_to_clipboard,
            commands::get_permissions,
            commands::open_permission_settings,
            commands::get_settings,
            commands::update_settings,
            commands::set_provider_secret,
            commands::list_history,
            commands::delete_history_entry,
            commands::list_dictionary,
            commands::upsert_dictionary_term,
            commands::delete_dictionary_term,
            commands::list_scene_mappings,
            commands::upsert_scene_mapping,
            commands::hide_overlay,
            commands::enter_floating_mode,
            commands::show_main_window,
            commands::hide_main_to_tray,
            commands::open_log_viewer,
            commands::toggle_devtools,
            commands::get_runtime_logs,
            commands::list_openrouter_models,
            commands::get_local_asr_status,
            commands::download_local_asr_model,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = event {
                if let Some(main) = app_handle.get_webview_window("main") {
                    let _ = main.unminimize();
                    let _ = main.show();
                    let _ = main.set_focus();
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app_handle, event);
        });
}
