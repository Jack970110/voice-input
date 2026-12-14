use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager, State};
use voice_core::{
    AppSceneMapping, AppSettings, DictationPhase, DictationStatus, DictionaryEntry, HistoryEntry,
    PermissionSnapshot, SceneRouter,
};

use crate::windows::{
    enter_floating_mode as enter_floating_window_mode, hide_overlay_window,
    show_overlay_without_focus,
};
use crate::{save_settings, AppState};
use std::sync::Arc;
use voice_asr::{
    download_local_paraformer_model, LocalModelFiles, LOCAL_PARAFORMER_MODEL_ID,
};
use voice_core::ports::StreamingAsr;
use voice_core::AsrSessionConfig;

#[tauri::command]
pub async fn get_dictation_status(state: State<'_, AppState>) -> Result<DictationStatus, String> {
    Ok(state.engine.status().await)
}

#[tauri::command]
pub async fn trigger_manual_toggle(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DictationStatus, String> {
    let current = state.engine.status().await;
    match current.phase {
        DictationPhase::Listening { .. } => {
            let extra = state.settings.lock().await.extra_recording_ms;
            state
                .engine
                .stop_and_process(extra)
                .await
                .map_err(|e| e.to_string())
        }
        _ => {
            show_overlay_without_focus(&app);
            state
                .engine
                .start_listening(true)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

#[tauri::command]
pub async fn cancel_dictation(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.activation.lock().await.reset();
    if state.engine.cancel().await {
        if !state.settings.lock().await.always_show_overlay {
            hide_overlay_window(&app);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn retry_paste_last(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DictationStatus, String> {
    // Order overlay out briefly so clicking its button never leaves VoiceInput frontmost.
    hide_overlay_window(&app);
    tokio::time::sleep(std::time::Duration::from_millis(65)).await;
    let res = state
        .engine
        .retry_paste_last()
        .await
        .map_err(|e| e.to_string())?;
    let keep_overlay = state.settings.lock().await.always_show_overlay
        || matches!(
            res.phase,
            DictationPhase::Done {
                via: voice_core::DeliveryVia::ClipboardFallback,
                ..
            }
        );
    if keep_overlay {
        show_overlay_without_focus(&app);
    }
    Ok(res)
}

#[tauri::command]
pub async fn copy_text_to_clipboard(
    state: State<'_, AppState>,
    text: String,
) -> Result<(), String> {
    state
        .clipboard
        .write_plain_text(&text, false)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_permissions() -> Result<PermissionSnapshot, String> {
    Ok(voice_platform::inspect_permissions())
}

#[tauri::command]
pub async fn open_permission_settings(kind: String) -> Result<(), String> {
    voice_platform::open_permission_settings(&kind).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    Ok(state.settings.lock().await.clone())
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    *state.settings.lock().await = settings.clone();
    save_settings(&state.settings_path, &settings);
    state.engine.update_settings(settings.clone()).await;
    state.logger.log(
        "INFO",
        format!(
            "已更新配置: asr_provider={}, refine_enabled={}, llm_provider={}",
            settings.asr_provider, settings.refine_enabled, settings.llm_provider
        ),
    );
    state.activation.lock().await.update_config(
        settings.activation_mode,
        settings.hold_threshold_ms,
        settings.extra_recording_ms,
    );
    let _ = state.hotkey.update_binding(&settings.hotkey_binding);
    if settings.always_show_overlay {
        show_overlay_without_focus(&app);
    } else if matches!(state.engine.status().await.phase, DictationPhase::Idle) {
        hide_overlay_window(&app);
    }
    Ok(settings)
}

#[tauri::command]
pub async fn set_provider_secret(
    state: State<'_, AppState>,
    provider: String,
    api_key: String,
) -> Result<(), String> {
    state
        .logger
        .log("INFO", format!("已更新引擎密钥: {provider}"));
    state
        .secrets
        .set_secret(&provider, &api_key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_history(
    state: State<'_, AppState>,
    limit: Option<usize>,
    query: Option<String>,
) -> Result<Vec<HistoryEntry>, String> {
    state
        .storage
        .list_history(limit.unwrap_or(50), query.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_history_entry(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.storage.delete_history(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_dictionary(state: State<'_, AppState>) -> Result<Vec<DictionaryEntry>, String> {
    state.storage.list_dictionary().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn upsert_dictionary_term(
    state: State<'_, AppState>,
    term: String,
    enabled: Option<bool>,
) -> Result<DictionaryEntry, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let entry = state
        .storage
        .upsert_dictionary_term(&term, enabled.unwrap_or(true), now)
        .map_err(|e| e.to_string())?;

    if let Ok(all) = state.storage.list_dictionary() {
        let terms = all
            .into_iter()
            .filter(|e| e.enabled)
            .map(|e| e.term)
            .collect();
        state.engine.update_glossary(terms).await;
    }

    Ok(entry)
}

#[tauri::command]
pub async fn delete_dictionary_term(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state
        .storage
        .delete_dictionary_term(&id)
        .map_err(|e| e.to_string())?;
    if let Ok(all) = state.storage.list_dictionary() {
        let terms = all
            .into_iter()
            .filter(|e| e.enabled)
            .map(|e| e.term)
            .collect();
        state.engine.update_glossary(terms).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn list_scene_mappings(
    state: State<'_, AppState>,
) -> Result<Vec<AppSceneMapping>, String> {
    state
        .storage
        .list_scene_mappings()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn upsert_scene_mapping(
    state: State<'_, AppState>,
    mapping: AppSceneMapping,
) -> Result<AppSceneMapping, String> {
    state
        .storage
        .upsert_scene_mapping(&mapping)
        .map_err(|e| e.to_string())?;
    if let Ok(all) = state.storage.list_scene_mappings() {
        state.engine.update_scene_router(SceneRouter::new(all)).await;
    }
    Ok(mapping)
}

#[tauri::command]
pub async fn hide_overlay(app: AppHandle) -> Result<(), String> {
    hide_overlay_window(&app);
    Ok(())
}

#[tauri::command]
pub async fn enter_floating_mode(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    let mut guard = state.settings.lock().await;
    guard.always_show_overlay = true;
    let updated = guard.clone();
    drop(guard);
    save_settings(&state.settings_path, &updated);
    state.engine.update_settings(updated.clone()).await;
    enter_floating_window_mode(&app);
    Ok(updated)
}

#[tauri::command]
pub async fn show_main_window(app: AppHandle, _tab: Option<String>) -> Result<(), String> {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.set_focus();
    }
    Ok(())
}

#[tauri::command]
pub async fn hide_main_to_tray(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    let mut guard = state.settings.lock().await;
    guard.always_show_overlay = false;
    let updated = guard.clone();
    drop(guard);
    save_settings(&state.settings_path, &updated);
    state.engine.update_settings(updated.clone()).await;
    hide_overlay_window(&app);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    Ok(updated)
}

#[tauri::command]
pub async fn toggle_devtools(app: AppHandle) -> Result<bool, String> {
    let Some(main) = app.get_webview_window("main") else {
        return Err("未找到主窗口".into());
    };
    if main.is_devtools_open() {
        main.close_devtools();
        Ok(false)
    } else {
        main.open_devtools();
        Ok(true)
    }
}

#[tauri::command]
pub async fn open_log_viewer(state: State<'_, AppState>) -> Result<(), String> {
    let log_path = state.logger.log_path();
    #[cfg(target_os = "macos")]
    {
        let escaped = log_path.replace('\'', "'\\''");
        let script = format!(
            "tell application \"Terminal\" to do script \"tail -n 120 -f '{}'\" & return & \"activate\"",
            escaped
        );
        let launched = std::process::Command::new("osascript")
            .arg("-e")
            .arg(format!(
                "tell application \"Terminal\"\nactivate\ndo script \"tail -n 120 -f '{}'\"\nend tell",
                escaped
            ))
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let _ = script;
        if !launched {
            std::process::Command::new("open")
                .arg("-a")
                .arg("Console")
                .arg(&log_path)
                .status()
                .map_err(|e| format!("打开系统日志失败: {e}"))?;
        }
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        let escaped = log_path.replace('\'', "''");
        std::process::Command::new("powershell")
            .args([
                "-NoExit",
                "-Command",
                &format!("Get-Content -Path '{}' -Tail 120 -Wait", escaped),
            ])
            .spawn()
            .map_err(|e| format!("打开 PowerShell 日志窗口失败: {e}"))?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = log_path;
        Ok(())
    }
}

#[derive(serde::Serialize)]
pub struct RuntimeLogSnapshot {
    pub log_path: String,
    pub lines: Vec<String>,
}

#[tauri::command]
pub async fn get_runtime_logs(state: State<'_, AppState>) -> Result<RuntimeLogSnapshot, String> {
    Ok(RuntimeLogSnapshot {
        log_path: state.logger.log_path(),
        lines: state.logger.recent_lines(),
    })
}

#[tauri::command]
pub async fn list_openrouter_models(
    state: State<'_, AppState>,
    base_url: Option<String>,
) -> Result<voice_asr::OpenRouterModelsSnapshot, String> {
    let key = state
        .secrets
        .get_secret("openrouter")
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let effective_base = match base_url {
        Some(u) if !u.trim().is_empty() => u,
        _ => state.settings.lock().await.openrouter_base_url.clone(),
    };
    let snapshot = voice_asr::fetch_openrouter_user_models(&effective_base, &key)
        .await
        .map_err(|e| e.to_string())?;
    state.logger.log(
        "INFO",
        format!(
            "已从 {} 拉取账号可用模型：语音 {} 个，文本润色 {} 个",
            snapshot.source_endpoint,
            snapshot.asr_models.len(),
            snapshot.llm_models.len()
        ),
    );
    Ok(snapshot)
}

#[derive(serde::Serialize)]
pub struct LocalAsrStatusSnapshot {
    pub model_id: String,
    pub model_dir: String,
    pub installed: bool,
    pub downloading: bool,
    pub extracting: bool,
    pub progress_pct: u8,
    pub downloaded_mb: f64,
    pub total_mb: f64,
    pub error: Option<String>,
}

fn snapshot_local_asr_status(state: &AppState) -> LocalAsrStatusSnapshot {
    let files = LocalModelFiles::resolve(&state.models_dir);
    let dl = state
        .local_download
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let progress_pct = if files.is_ready() && !dl.downloading {
        100
    } else if dl.extracting {
        99
    } else if dl.total_bytes > 0 {
        ((dl.downloaded_bytes.saturating_mul(100)) / dl.total_bytes).min(98) as u8
    } else {
        0
    };
    LocalAsrStatusSnapshot {
        model_id: LOCAL_PARAFORMER_MODEL_ID.to_string(),
        model_dir: files.dir.to_string_lossy().into_owned(),
        installed: files.is_ready(),
        downloading: dl.downloading,
        extracting: dl.extracting,
        progress_pct,
        downloaded_mb: (dl.downloaded_bytes as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0,
        total_mb: (dl.total_bytes as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0,
        error: dl.error,
    }
}

#[tauri::command]
pub async fn get_local_asr_status(
    state: State<'_, AppState>,
) -> Result<LocalAsrStatusSnapshot, String> {
    Ok(snapshot_local_asr_status(&state))
}

#[tauri::command]
pub async fn download_local_asr_model(
    state: State<'_, AppState>,
) -> Result<LocalAsrStatusSnapshot, String> {
    {
        let mut dl = state
            .local_download
            .lock()
            .map_err(|e| format!("下载状态锁异常: {e}"))?;
        if dl.downloading {
            drop(dl);
            return Ok(snapshot_local_asr_status(&state));
        }
        dl.downloading = true;
        dl.extracting = false;
        dl.downloaded_bytes = 0;
        dl.total_bytes = 0;
        dl.error = None;
    }

    let models_dir = state.models_dir.clone();
    let download_state = Arc::clone(&state.local_download);
    let local_sherpa = Arc::clone(&state.local_sherpa);
    let logger = Arc::clone(&state.logger);

    logger.log(
        "INFO",
        format!("开始下载本地离线流式语音模型: {LOCAL_PARAFORMER_MODEL_ID}"),
    );

    tauri::async_runtime::spawn(async move {
        let progress_state = Arc::clone(&download_state);
        let res = download_local_paraformer_model(&models_dir, move |done, total| {
            if let Ok(mut g) = progress_state.lock() {
                g.downloaded_bytes = done;
                g.total_bytes = total;
                if total > 0 && done >= total {
                    g.extracting = true;
                }
            }
        })
        .await;

        match res {
            Ok(files) => {
                local_sherpa.invalidate_cache();
                logger.log(
                    "INFO",
                    format!("本地离线模型下载并解压完成: {}", files.dir.display()),
                );
                let _ = local_sherpa
                    .connect(AsrSessionConfig {
                        provider: "local_sherpa".into(),
                        language_hints: vec!["zh".into(), "en".into()],
                        hotwords: vec![],
                        sample_rate_hz: 16_000,
                    })
                    .await;
                if let Ok(mut g) = download_state.lock() {
                    g.downloading = false;
                    g.extracting = false;
                    g.error = None;
                }
            }
            Err(err) => {
                logger.log("ERROR", format!("本地离线模型下载失败: {err}"));
                if let Ok(mut g) = download_state.lock() {
                    g.downloading = false;
                    g.extracting = false;
                    g.error = Some(err.to_string());
                }
            }
        }
    });

    Ok(snapshot_local_asr_status(&state))
}
