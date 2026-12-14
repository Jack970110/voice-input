use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;

use crate::error::CoreError;
use crate::glossary::apply_personal_dictionary;
use crate::ports::{
    AudioCapture, AudioSource, BatchAsr, EventSink, ForegroundProbe, HistoryStore, StreamingAsr,
    TextInjector, TextRefiner,
};
use crate::scene::SceneRouter;
use crate::types::{
    AppSettings, AsrSessionConfig, DeliveryVia, DictationPhase, DictationStatus, FailureCode,
    ForegroundTarget, HistoryEntry, InjectionOutcome, LevelFrame, ProcessingStage, RefineHints,
    TakeTimings,
};

const MIN_SPEECH_DURATION_MS: u64 = 300;
const FOREGROUND_PROBE_TIMEOUT_MS: u64 = 100;

/// Atomic race guard between late Cancel (`Esc`) and entering `Inserting`.
#[derive(Debug, Default)]
pub struct InsertGate {
    claimed: AtomicBool,
}

impl InsertGate {
    pub fn new() -> Self {
        Self {
            claimed: AtomicBool::new(false),
        }
    }

    /// Returns `true` if caller won the race (either starting injection or cancelling first).
    pub fn try_claim(&self) -> bool {
        self.claimed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn is_claimed(&self) -> bool {
        self.claimed.load(Ordering::Acquire)
    }
}

pub struct EngineDeps {
    pub audio: Arc<dyn AudioSource>,
    pub streaming_asr: Option<Arc<dyn StreamingAsr>>,
    pub batch_asr: Arc<dyn BatchAsr>,
    pub refiner: Arc<dyn TextRefiner>,
    pub foreground: Arc<dyn ForegroundProbe>,
    pub injector: Arc<dyn TextInjector>,
    pub history: Arc<dyn HistoryStore>,
    pub events: Arc<dyn EventSink>,
}

struct LiveStreamHandle {
    stop_tx: Option<oneshot::Sender<()>>,
    stopped: Arc<AtomicBool>,
    join_handle: tokio::task::JoinHandle<Option<String>>,
}

struct ActiveCapture {
    session: u64,
    started_at_ms: u64,
    locked: Arc<AtomicBool>,
    target: ForegroundTarget,
    capture: Box<dyn AudioCapture>,
    live_stream: Option<LiveStreamHandle>,
    insert_gate: Arc<InsertGate>,
}

pub struct DictationEngine {
    deps: EngineDeps,
    session_seq: AtomicU64,
    settings: Mutex<AppSettings>,
    scene_router: Mutex<SceneRouter>,
    glossary: Mutex<Vec<String>>,
    current_status: Mutex<DictationStatus>,
    active_capture: Mutex<Option<ActiveCapture>>,
    active_gate: Mutex<Option<Arc<InsertGate>>>,
}

impl DictationEngine {
    pub fn new(deps: EngineDeps, settings: AppSettings, scene_router: SceneRouter) -> Self {
        Self {
            deps,
            session_seq: AtomicU64::new(0),
            settings: Mutex::new(settings),
            scene_router: Mutex::new(scene_router),
            glossary: Mutex::new(Vec::new()),
            current_status: Mutex::new(DictationStatus::idle(0)),
            active_capture: Mutex::new(None),
            active_gate: Mutex::new(None),
        }
    }

    pub async fn status(&self) -> DictationStatus {
        self.current_status.lock().await.clone()
    }

    /// Re-attempts pasting the latest recognized text into whichever input box is currently focused.
    pub async fn retry_paste_last(&self) -> Result<DictationStatus, CoreError> {
        let current = self.current_status.lock().await.clone();
        let (session, text, raw_text, refined, mut timings) = match current.phase {
            DictationPhase::Done {
                text,
                raw_text,
                refined,
                timings,
                ..
            } => (current.session, text, raw_text, refined, timings),
            DictationPhase::Failed {
                recoverable_text: Some(text),
                ..
            } => (
                current.session,
                text.clone(),
                text,
                false,
                TakeTimings::default(),
            ),
            _ => return Ok(current),
        };

        let target = self
            .deps
            .foreground
            .current_target()
            .unwrap_or_else(|_| ForegroundTarget {
                app_id: "unknown".into(),
                app_name: "Unknown".into(),
                process_id: 0,
                window_id: 0,
            });

        let inject_start = Instant::now();
        let outcome = self.deps.injector.inject(&text, &target, false)?;
        timings.inject_ms = inject_start.elapsed().as_millis() as u64;

        let (via, fallback_reason) = match outcome {
            InjectionOutcome::Pasted { .. } => (DeliveryVia::Pasted, None),
            InjectionOutcome::ClipboardFallback { reason, .. } => {
                (DeliveryVia::ClipboardFallback, Some(reason))
            }
        };

        let next = DictationStatus {
            session,
            phase: DictationPhase::Done {
                text,
                raw_text,
                refined,
                via,
                fallback_reason,
                timings,
            },
        };
        self.publish(next.clone()).await;
        Ok(next)
    }

    pub async fn update_settings(&self, next: AppSettings) {
        *self.settings.lock().await = next;
    }

    pub async fn update_glossary(&self, terms: Vec<String>) {
        *self.glossary.lock().await = terms;
    }

    pub async fn update_scene_router(&self, router: SceneRouter) {
        *self.scene_router.lock().await = router;
    }

    async fn publish(&self, status: DictationStatus) {
        *self.current_status.lock().await = status.clone();
        self.deps.events.emit_status(status);
    }

    pub async fn start_listening(&self, locked: bool) -> Result<DictationStatus, CoreError> {
        let mut active_slot = self.active_capture.lock().await;
        if active_slot.is_some() {
            return Err(CoreError::InvalidState("a dictation session is already active".into()));
        }

        let session = self.session_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let started_at_ms = now_ms();
        let settings = self.settings.lock().await.clone();

        // Bound foreground probe to 100ms so slow target windows never delay audio start.
        let fg_probe = Arc::clone(&self.deps.foreground);
        let target = tokio::time::timeout(
            Duration::from_millis(FOREGROUND_PROBE_TIMEOUT_MS),
            tokio::task::spawn_blocking(move || fg_probe.current_target()),
        )
        .await
        .ok()
        .and_then(|res| res.ok())
        .and_then(|res| res.ok())
        .unwrap_or(ForegroundTarget {
            app_id: "unknown".into(),
            app_name: "Unknown".into(),
            process_id: 0,
            window_id: 0,
        });

        let (ready_tx, ready_rx) = oneshot::channel();
        let events_for_level = Arc::clone(&self.deps.events);
        let mut capture = self.deps.audio.start(
            settings.preferred_mic_id.as_deref(),
            Box::new(move |mut frame: LevelFrame| {
                frame.session = session;
                events_for_level.emit_level(frame);
            }),
            ready_tx,
        )?;

        let locked_flag = Arc::new(AtomicBool::new(locked));
        let live_stream = if let (Some(streaming), Some(mut consumer)) = (
            self.deps.streaming_asr.clone(),
            capture.take_live_consumer(),
        ) {
            let glossary = self.glossary.lock().await.clone();
            let glossary_for_live = glossary.clone();
            let asr_cfg = AsrSessionConfig {
                provider: settings.asr_provider.clone(),
                language_hints: vec!["zh".into(), "en".into()],
                hotwords: glossary,
                sample_rate_hz: 16_000,
            };
            let events_for_partial = Arc::clone(&self.deps.events);
            let locked_for_partial = Arc::clone(&locked_flag);
            let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
            let stopped_flag = Arc::new(AtomicBool::new(false));
            let stopped_for_partial = Arc::clone(&stopped_flag);

            let join_handle = tokio::spawn(async move {
                let mut stream = match streaming.connect(asr_cfg).await {
                    Ok(s) => s,
                    Err(_) => return None,
                };
                let mut last_emitted = String::new();

                loop {
                    while let Some(chunk) = consumer.next_chunk() {
                        if stream.send_audio(&chunk).await.is_err() {
                            return None;
                        }
                    }
                    if let Ok(Some(partial)) = stream.poll_partial().await {
                        let normalized =
                            apply_personal_dictionary(partial.trim(), &glossary_for_live);
                        let trimmed = normalized.as_str();
                        if !stopped_for_partial.load(Ordering::Acquire)
                            && !trimmed.is_empty()
                            && trimmed != last_emitted
                        {
                            last_emitted = trimmed.to_string();
                            events_for_partial.emit_status(DictationStatus {
                                session,
                                phase: DictationPhase::Listening {
                                    started_at_ms,
                                    ready: true,
                                    locked: locked_for_partial.load(Ordering::Acquire),
                                    live_text: Some(last_emitted.clone()),
                                    target_switched: false,
                                },
                            });
                        }
                    }
                    tokio::select! {
                        _ = &mut stop_rx => break,
                        _ = tokio::time::sleep(Duration::from_millis(25)) => {}
                    }
                }

                // Drain any final chunks produced right before capture.stop().
                while let Some(chunk) = consumer.next_chunk() {
                    let _ = stream.send_audio(&chunk).await;
                }
                stream
                    .finish()
                    .await
                    .ok()
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
            });

            Some(LiveStreamHandle {
                stop_tx: Some(stop_tx),
                stopped: stopped_flag,
                join_handle,
            })
        } else {
            None
        };

        let insert_gate = Arc::new(InsertGate::new());
        *self.active_gate.lock().await = Some(Arc::clone(&insert_gate));

        *active_slot = Some(ActiveCapture {
            session,
            started_at_ms,
            locked: Arc::clone(&locked_flag),
            target,
            capture,
            live_stream,
            insert_gate,
        });
        drop(active_slot);

        let initial = DictationStatus {
            session,
            phase: DictationPhase::Listening {
                started_at_ms,
                ready: false,
                locked,
                live_text: None,
                target_switched: false,
            },
        };
        self.publish(initial.clone()).await;

        // Oneshot guarantees CaptureReady is never dropped under backpressure.
        let events_for_ready = Arc::clone(&self.deps.events);
        tokio::spawn(async move {
            if ready_rx.await.is_ok() {
                events_for_ready.emit_status(DictationStatus {
                    session,
                    phase: DictationPhase::Listening {
                        started_at_ms,
                        ready: true,
                        locked,
                        live_text: None,
                        target_switched: false,
                    },
                });
            }
        });

        Ok(initial)
    }

    pub async fn mark_locked(&self) {
        let mut active_slot = self.active_capture.lock().await;
        if let Some(active) = active_slot.as_mut() {
            active.locked.store(true, Ordering::Release);
            let status = DictationStatus {
                session: active.session,
                phase: DictationPhase::Listening {
                    started_at_ms: active.started_at_ms,
                    ready: true,
                    locked: true,
                    live_text: None,
                    target_switched: false,
                },
            };
            drop(active_slot);
            self.publish(status).await;
        }
    }

    pub async fn cancel(&self) -> bool {
        if let Some(gate) = self.active_gate.lock().await.as_ref() {
            if !gate.try_claim() {
                // Injection already started; ignore late cancel to prevent half-baked paste.
                return false;
            }
        }
        let prev = self.active_capture.lock().await.take();
        let session = prev
            .map(|c| {
                if let Some(live) = c.live_stream {
                    live.join_handle.abort();
                }
                let _ = c.capture.stop();
                c.session
            })
            .unwrap_or_else(|| self.session_seq.load(Ordering::Acquire));

        self.publish(DictationStatus {
            session,
            phase: DictationPhase::Cancelled,
        })
        .await;
        true
    }

    pub async fn stop_and_process(
        &self,
        extra_recording_ms: u64,
    ) -> Result<DictationStatus, CoreError> {
        if extra_recording_ms > 0 {
            tokio::time::sleep(Duration::from_millis(extra_recording_ms)).await;
        }

        let active = self
            .active_capture
            .lock()
            .await
            .take()
            .ok_or_else(|| CoreError::InvalidState("no active capture to stop".into()))?;

        let session = active.session;
        let target = active.target;
        let insert_gate = active.insert_gate;
        let mut live_stream = active.live_stream;
        if let Some(live) = live_stream.as_ref() {
            live.stopped.store(true, Ordering::Release);
        }

        if insert_gate.is_claimed() {
            if let Some(live) = live_stream {
                live.join_handle.abort();
            }
            let _ = active.capture.stop();
            return Ok(DictationStatus {
                session,
                phase: DictationPhase::Cancelled,
            });
        }

        self.publish(DictationStatus {
            session,
            phase: DictationPhase::Processing {
                stage: ProcessingStage::Finalizing,
                preview: None,
            },
        })
        .await;

        let recorded = match active.capture.stop() {
            Ok(rec) => rec,
            Err(err) => {
                tracing::error!(session, error = %err, "audio capture stop failed");
                self.publish(DictationStatus {
                    session,
                    phase: DictationPhase::Failed {
                        code: err.failure_code(),
                        message: err.to_string(),
                        recoverable_text: None,
                    },
                })
                .await;
                return Err(err);
            }
        };
        tracing::info!(
            session,
            duration_ms = recorded.duration_ms,
            bytes = recorded.pcm_i16_le.len(),
            speech_detected = recorded.speech_detected,
            "audio capture finalized"
        );
        if recorded.duration_ms < MIN_SPEECH_DURATION_MS || !recorded.speech_detected {
            if let Some(live) = live_stream {
                live.join_handle.abort();
            }
            let status = DictationStatus {
                session,
                phase: DictationPhase::Failed {
                    code: FailureCode::NoSpeech,
                    message: "未检测到有效语音".into(),
                    recoverable_text: None,
                },
            };
            self.publish(status.clone()).await;
            return Ok(status);
        }

        let settings = self.settings.lock().await.clone();
        let glossary = self.glossary.lock().await.clone();

        self.publish(DictationStatus {
            session,
            phase: DictationPhase::Processing {
                stage: ProcessingStage::Transcribing,
                preview: None,
            },
        })
        .await;

        let asr_cfg = AsrSessionConfig {
            provider: settings.asr_provider.clone(),
            language_hints: vec!["zh".into(), "en".into()],
            hotwords: glossary.clone(),
            sample_rate_hz: recorded.sample_rate_hz,
        };

        let asr_start = Instant::now();
        let live_result = if let Some(mut live) = live_stream.take() {
            if let Some(tx) = live.stop_tx.take() {
                let _ = tx.send(());
            }
            live.join_handle.await.ok().flatten()
        } else {
            None
        };

        let raw_text = match live_result {
            Some(text) if !text.trim().is_empty() => text,
            _ => match self.transcribe_with_fallback(&recorded, &asr_cfg).await {
                Ok(text) => text,
                Err(err) => {
                    tracing::error!(session, error = %err, "ASR transcription failed");
                    self.publish(DictationStatus {
                        session,
                        phase: DictationPhase::Failed {
                            code: err.failure_code(),
                            message: err.to_string(),
                            recoverable_text: None,
                        },
                    })
                    .await;
                    return Err(err);
                }
            }
        };
        let asr_ms = asr_start.elapsed().as_millis() as u64;
        tracing::info!(session, asr_ms, raw_len = raw_text.chars().count(), "ASR completed");

        let raw_trimmed = apply_personal_dictionary(raw_text.trim(), &glossary);
        if raw_trimmed.is_empty() {
            let status = DictationStatus {
                session,
                phase: DictationPhase::Failed {
                    code: FailureCode::NoSpeech,
                    message: "识别结果为空".into(),
                    recoverable_text: None,
                },
            };
            self.publish(status.clone()).await;
            return Ok(status);
        }

        let scene_res = self.scene_router.lock().await.resolve(&target.app_id);

        let (final_text, refined, refine_ms) = if settings.refine_enabled {
            self.publish(DictationStatus {
                session,
                phase: DictationPhase::Processing {
                    stage: ProcessingStage::Refining,
                    preview: Some(raw_trimmed.clone()),
                },
            })
            .await;

            let hints = RefineHints {
                scene: scene_res.scene,
                scene_instruction: scene_res.instruction,
                glossary,
                selected_text: None,
                timeout_ms: settings.refine_timeout_ms,
            };

            let refine_start = Instant::now();
            match tokio::time::timeout(
                Duration::from_millis(settings.refine_timeout_ms),
                self.deps.refiner.refine(&raw_trimmed, &hints),
            )
            .await
            {
                Ok(Ok(polished)) if !polished.trim().is_empty() => (
                    polished.trim().to_string(),
                    true,
                    Some(refine_start.elapsed().as_millis() as u64),
                ),
                // Hard timeout or LLM failure degrades cleanly to raw ASR text without dropping words.
                _ => (raw_trimmed.clone(), false, None),
            }
        } else {
            (raw_trimmed.clone(), false, None)
        };

        // Atomic CAS gate before entering Inserting so Esc cannot race with clipboard paste.
        if !insert_gate.try_claim() {
            let status = DictationStatus {
                session,
                phase: DictationPhase::Cancelled,
            };
            self.publish(status.clone()).await;
            return Ok(status);
        }

        self.publish(DictationStatus {
            session,
            phase: DictationPhase::Processing {
                stage: ProcessingStage::Inserting,
                preview: Some(final_text.clone()),
            },
        })
        .await;

        let inject_start = Instant::now();
        let outcome = match self
            .deps
            .injector
            .inject(&final_text, &target, settings.clipboard_only_mode)
        {
            Ok(out) => out,
            Err(err) => {
                tracing::error!(session, error = %err, "text injection failed");
                self.publish(DictationStatus {
                    session,
                    phase: DictationPhase::Failed {
                        code: err.failure_code(),
                        message: err.to_string(),
                        recoverable_text: Some(final_text),
                    },
                })
                .await;
                return Err(err);
            }
        };
        let inject_ms = inject_start.elapsed().as_millis() as u64;
        tracing::info!(session, inject_ms, ?outcome, "dictation session finished");

        let (via, fallback_reason) = match outcome {
            InjectionOutcome::Pasted { .. } => (DeliveryVia::Pasted, None),
            InjectionOutcome::ClipboardFallback { reason, .. } => {
                (DeliveryVia::ClipboardFallback, Some(reason))
            }
        };

        let timings = TakeTimings {
            record_ms: recorded.duration_ms,
            asr_ms,
            refine_ms,
            inject_ms,
        };

        if settings.save_history {
            let entry = HistoryEntry {
                id: Uuid::new_v4().to_string(),
                created_at_ms: now_ms() as i64,
                raw_text: raw_trimmed.clone(),
                final_text: final_text.clone(),
                refined,
                app_id: Some(target.app_id),
                scene_id: Some(format!("{:?}", scene_res.scene).to_lowercase()),
                asr_provider: settings.asr_provider,
                llm_provider: if refined {
                    Some(settings.llm_provider)
                } else {
                    None
                },
                duration_ms: recorded.duration_ms,
                asr_ms,
                refine_ms,
                delivery_via: match via {
                    DeliveryVia::Pasted => "pasted".into(),
                    DeliveryVia::ClipboardFallback => "clipboard".into(),
                },
                fallback_reason: fallback_reason.map(|r| format!("{r:?}").to_lowercase()),
                starred: false,
            };
            let _ = self.deps.history.insert_history(&entry);
        }

        let done = DictationStatus {
            session,
            phase: DictationPhase::Done {
                text: final_text,
                raw_text: raw_trimmed,
                refined,
                via,
                fallback_reason,
                timings,
            },
        };
        self.publish(done.clone()).await;
        Ok(done)
    }

    async fn transcribe_with_fallback(
        &self,
        audio: &crate::types::RecordedAudio,
        cfg: &AsrSessionConfig,
    ) -> Result<String, CoreError> {
        if let Some(streaming) = &self.deps.streaming_asr {
            if let Ok(mut stream) = streaming.connect(cfg.clone()).await {
                if stream.send_audio(&audio.pcm_i16_le).await.is_ok() {
                    if let Ok(text) = stream.finish().await {
                        if !text.trim().is_empty() {
                            return Ok(text);
                        }
                    }
                }
            }
        }
        self.deps.batch_asr.transcribe(audio, cfg).await
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::PcmConsumer;
    use crate::types::{FallbackReason, RecordedAudio};

    struct FakeCapture(RecordedAudio);
    impl AudioCapture for FakeCapture {
        fn take_live_consumer(&mut self) -> Option<Box<dyn PcmConsumer>> {
            None
        }
        fn stop(self: Box<Self>) -> Result<RecordedAudio, CoreError> {
            Ok(self.0)
        }
    }

    struct FakeAudio(RecordedAudio);
    impl AudioSource for FakeAudio {
        fn start(
            &self,
            _device_id: Option<&str>,
            _on_level: Box<dyn Fn(LevelFrame) + Send + Sync>,
            on_ready: oneshot::Sender<()>,
        ) -> Result<Box<dyn AudioCapture>, CoreError> {
            let _ = on_ready.send(());
            Ok(Box::new(FakeCapture(self.0.clone())))
        }
    }

    struct FakeBatchAsr(String);
    #[async_trait::async_trait]
    impl BatchAsr for FakeBatchAsr {
        async fn transcribe(
            &self,
            _audio: &RecordedAudio,
            _cfg: &AsrSessionConfig,
        ) -> Result<String, CoreError> {
            Ok(self.0.clone())
        }
    }

    struct SlowFailingRefiner;
    #[async_trait::async_trait]
    impl TextRefiner for SlowFailingRefiner {
        async fn refine(&self, _raw_text: &str, _hints: &RefineHints) -> Result<String, CoreError> {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Err(CoreError::Refine("simulated timeout".into()))
        }
    }

    struct FakeProbe(ForegroundTarget);
    impl ForegroundProbe for FakeProbe {
        fn current_target(&self) -> Result<ForegroundTarget, CoreError> {
            Ok(self.0.clone())
        }
    }

    struct FakeInjector(InjectionOutcome);
    impl TextInjector for FakeInjector {
        fn inject(
            &self,
            _text: &str,
            _expected: &ForegroundTarget,
            _clipboard_only: bool,
        ) -> Result<InjectionOutcome, CoreError> {
            Ok(self.0.clone())
        }
    }

    struct NoopStore;
    impl HistoryStore for NoopStore {
        fn insert_history(&self, _entry: &HistoryEntry) -> Result<(), CoreError> {
            Ok(())
        }
    }

    struct NoopSink;
    impl EventSink for NoopSink {
        fn emit_status(&self, _status: DictationStatus) {}
        fn emit_level(&self, _frame: LevelFrame) {}
    }

    #[tokio::test]
    async fn refine_timeout_falls_back_to_raw_text_without_dropping_words() {
        let recorded = RecordedAudio {
            sample_rate_hz: 16_000,
            channels: 1,
            pcm_i16_le: vec![1, 2, 3, 4],
            duration_ms: 1_200,
            speech_detected: true,
        };
        let mut settings = AppSettings::default();
        settings.refine_timeout_ms = 50;

        let engine = DictationEngine::new(
            EngineDeps {
                audio: Arc::new(FakeAudio(recorded)),
                streaming_asr: None,
                batch_asr: Arc::new(FakeBatchAsr("嗯改到周五下午开会".into())),
                refiner: Arc::new(SlowFailingRefiner),
                foreground: Arc::new(FakeProbe(ForegroundTarget {
                    app_id: "com.microsoft.VSCode".into(),
                    app_name: "VS Code".into(),
                    process_id: 100,
                    window_id: 42,
                })),
                injector: Arc::new(FakeInjector(InjectionOutcome::ClipboardFallback {
                    reason: FallbackReason::TargetWindowChanged,
                    detail: None,
                })),
                history: Arc::new(NoopStore),
                events: Arc::new(NoopSink),
            },
            settings,
            SceneRouter::default(),
        );

        engine.start_listening(false).await.unwrap();
        let done = engine.stop_and_process(0).await.unwrap();
        match done.phase {
            DictationPhase::Done {
                text,
                refined,
                via,
                fallback_reason,
                ..
            } => {
                assert_eq!(text, "嗯改到周五下午开会");
                assert!(!refined);
                assert_eq!(via, DeliveryVia::ClipboardFallback);
                assert_eq!(fallback_reason, Some(FallbackReason::TargetWindowChanged));
            }
            other => panic!("expected Done phase, got {other:?}"),
        }
    }

    #[test]
    fn insert_gate_only_allows_single_winner() {
        let gate = InsertGate::new();
        assert!(gate.try_claim());
        assert!(!gate.try_claim());
    }
}
