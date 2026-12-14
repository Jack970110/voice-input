export type ProcessingStage = 'finalizing' | 'transcribing' | 'refining' | 'inserting';

export type DeliveryVia = 'pasted' | 'clipboard_fallback';

export type FallbackReason =
  | 'target_window_changed'
  | 'secure_input_locked'
  | 'elevated_window_uipi'
  | 'paste_timeout'
  | 'user_clipboard_only_mode'
  | 'no_focused_input';

export type FailureCode = 'no_speech' | 'permission' | 'audio' | 'asr' | 'inject';

export interface TakeTimings {
  record_ms: number;
  asr_ms: number;
  refine_ms: number | null;
  inject_ms: number;
}

export type DictationPhase =
  | { phase: 'idle' }
  | {
      phase: 'listening';
      started_at_ms: number;
      ready: boolean;
      locked: boolean;
      live_text: string | null;
      target_switched: boolean;
    }
  | {
      phase: 'processing';
      stage: ProcessingStage;
      preview: string | null;
    }
  | {
      phase: 'done';
      text: string;
      raw_text: string;
      refined: boolean;
      via: DeliveryVia;
      fallback_reason: FallbackReason | null;
      timings: TakeTimings;
    }
  | {
      phase: 'failed';
      code: FailureCode;
      message: string;
      recoverable_text: string | null;
    }
  | { phase: 'cancelled' };

export type DictationStatus = { session: number } & DictationPhase;

export interface LevelFrame {
  session: number;
  rms: number;
  peak: number;
  speech_active: boolean;
}

export type ActivationMode = 'hold_or_toggle' | 'hold_only' | 'toggle_only';

export type SceneCategory = 'chat' | 'email' | 'doc' | 'code' | 'terminal' | 'custom';

export interface AppSettings {
  hotkey_binding: string;
  activation_mode: ActivationMode;
  hold_threshold_ms: number;
  extra_recording_ms: number;
  preferred_mic_id: string | null;
  openrouter_base_url: string;
  asr_provider: string;
  llm_provider: string;
  refine_enabled: boolean;
  refine_timeout_ms: number;
  clipboard_only_mode: boolean;
  reliable_paste_enabled: boolean;
  fixed_restore_delay_ms: number;
  play_sound_cues: boolean;
  save_history: boolean;
  always_show_overlay: boolean;
}

export interface HistoryEntry {
  id: string;
  created_at_ms: number;
  raw_text: string;
  final_text: string;
  refined: boolean;
  app_id: string | null;
  scene_id: string | null;
  asr_provider: string;
  llm_provider: string | null;
  duration_ms: number;
  asr_ms: number;
  refine_ms: number | null;
  delivery_via: string;
  fallback_reason: string | null;
  starred: boolean;
}

export interface DictionaryEntry {
  id: string;
  term: string;
  enabled: boolean;
  created_at_ms: number;
}

export interface AppSceneMapping {
  app_id: string;
  scene_id: SceneCategory;
  custom_prompt: string | null;
}

export type PermissionState = 'granted' | 'denied' | 'not_determined' | 'not_required';

export type PermissionKind = 'microphone' | 'accessibility' | 'input_monitoring';

export interface PermissionSnapshot {
  microphone: PermissionState;
  accessibility: PermissionState;
  input_monitoring: PermissionState;
  platform: string;
}

export interface RuntimeLogSnapshot {
  log_path: string;
  lines: string[];
}

export interface RuntimeLogEvent {
  level: string;
  message: string;
  line: string;
}

export interface OpenRouterModelOption {
  id: string;
  name: string;
  mode: 'stt' | 'chat_audio' | 'text';
}

export interface OpenRouterModelsSnapshot {
  asr_models: OpenRouterModelOption[];
  llm_models: OpenRouterModelOption[];
  source_endpoint: string;
}

export interface LocalAsrStatusSnapshot {
  model_id: string;
  model_dir: string;
  installed: boolean;
  downloading: boolean;
  extracting: boolean;
  progress_pct: number;
  downloaded_mb: number;
  total_mb: number;
  error: string | null;
}

export type Unsubscribe = () => void;

export interface DesktopBridge {
  readonly isMock: boolean;
  getDictationStatus(): Promise<DictationStatus>;
  triggerManualToggle(): Promise<DictationStatus>;
  cancelDictation(): Promise<void>;
  retryPasteLast(): Promise<DictationStatus>;
  copyTextToClipboard(text: string): Promise<void>;
  getPermissions(): Promise<PermissionSnapshot>;
  openPermissionSettings(kind: PermissionKind): Promise<void>;
  getSettings(): Promise<AppSettings>;
  updateSettings(settings: AppSettings): Promise<AppSettings>;
  setProviderSecret(provider: string, apiKey: string): Promise<void>;
  listHistory(limit?: number, query?: string): Promise<HistoryEntry[]>;
  deleteHistoryEntry(id: string): Promise<void>;
  listDictionary(): Promise<DictionaryEntry[]>;
  upsertDictionaryTerm(term: string, enabled?: boolean): Promise<DictionaryEntry>;
  deleteDictionaryTerm(id: string): Promise<void>;
  listSceneMappings(): Promise<AppSceneMapping[]>;
  upsertSceneMapping(mapping: AppSceneMapping): Promise<AppSceneMapping>;
  hideOverlay(): Promise<void>;
  enterFloatingMode(): Promise<AppSettings>;
  showMainWindow(tab?: string): Promise<void>;
  hideMainToTray(): Promise<AppSettings>;
  openLogViewer(): Promise<void>;
  toggleDevtools(): Promise<boolean>;
  getRuntimeLogs(): Promise<RuntimeLogSnapshot>;
  listOpenRouterModels(baseUrl?: string): Promise<OpenRouterModelsSnapshot>;
  getLocalAsrStatus(): Promise<LocalAsrStatusSnapshot>;
  downloadLocalAsrModel(): Promise<LocalAsrStatusSnapshot>;
  onStatus(listener: (status: DictationStatus) => void): Promise<Unsubscribe>;
  onLevel(listener: (frame: LevelFrame) => void): Promise<Unsubscribe>;
  onRuntimeLog(listener: (event: RuntimeLogEvent) => void): Promise<Unsubscribe>;
}
