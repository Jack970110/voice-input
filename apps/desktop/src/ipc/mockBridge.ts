import type {
  AppSceneMapping,
  AppSettings,
  DesktopBridge,
  DictationStatus,
  DictionaryEntry,
  FallbackReason,
  HistoryEntry,
  LevelFrame,
  PermissionSnapshot,
  Unsubscribe,
} from './types';

let sessionSeq = 1;
let currentStatus: DictationStatus = { session: 0, phase: 'idle' };
let levelTimer: ReturnType<typeof setInterval> | null = null;

let settings: AppSettings = {
  hotkey_binding: 'RightOption',
  activation_mode: 'hold_or_toggle',
  hold_threshold_ms: 300,
  extra_recording_ms: 150,
  preferred_mic_id: null,
  openrouter_base_url: 'https://openrouter.ai/api/v1',
  asr_provider: 'google/gemini-3.1-flash-lite',
  llm_provider: 'google/gemini-3.1-flash-lite',
  refine_enabled: true,
  refine_timeout_ms: 2800,
  clipboard_only_mode: false,
  reliable_paste_enabled: true,
  fixed_restore_delay_ms: 120,
  play_sound_cues: true,
  save_history: true,
  always_show_overlay: false,
};

let dictionary: DictionaryEntry[] = [
  { id: 'd1', term: 'Tauri v2', enabled: true, created_at_ms: Date.now() - 3600_000 },
  { id: 'd2', term: 'Silero VAD', enabled: true, created_at_ms: Date.now() - 1800_000 },
  { id: 'd3', term: 'NSPanel', enabled: true, created_at_ms: Date.now() - 900_000 },
];

let sceneMappings: AppSceneMapping[] = [
  { app_id: 'com.microsoft.VSCode', scene_id: 'code', custom_prompt: null },
  { app_id: 'com.tencent.xinWeChat', scene_id: 'chat', custom_prompt: null },
  { app_id: 'com.apple.mail', scene_id: 'email', custom_prompt: null },
];

let history: HistoryEntry[] = [
  {
    id: 'h1',
    created_at_ms: Date.now() - 600_000,
    raw_text: '嗯那个把评审会议改到周四不对周五下午三点吧',
    final_text: '把评审会议改到周五下午三点吧。',
    refined: true,
    app_id: 'com.tencent.xinWeChat',
    scene_id: 'chat',
    asr_provider: 'volcengine_doubao',
    llm_provider: 'aliyun_qwen_flash',
    duration_ms: 2400,
    asr_ms: 210,
    refine_ms: 410,
    delivery_via: 'pasted',
    fallback_reason: null,
    starred: false,
  },
];

const statusListeners = new Set<(status: DictationStatus) => void>();
const levelListeners = new Set<(frame: LevelFrame) => void>();

function emitStatus(next: DictationStatus) {
  currentStatus = next;
  statusListeners.forEach((fn) => fn(next));
}

function stopLevelTimer() {
  if (levelTimer) {
    clearInterval(levelTimer);
    levelTimer = null;
  }
}

export function simulateOverlayState(
  mode: 'listening' | 'processing' | 'done_pasted' | 'done_fallback' | 'failed',
  reason: FallbackReason = 'target_window_changed',
) {
  stopLevelTimer();
  const session = ++sessionSeq;

  if (mode === 'listening') {
    emitStatus({
      session,
      phase: 'listening',
      started_at_ms: Date.now(),
      ready: true,
      locked: true,
      live_text: '嗯我们先把 Tauri v2 的前后端接口契约固定下来…',
      target_switched: false,
    });
    levelTimer = setInterval(() => {
      const rms = 0.15 + Math.random() * 0.65;
      levelListeners.forEach((fn) =>
        fn({ session, rms, peak: Math.min(1, rms + 0.15), speech_active: rms > 0.25 }),
      );
    }, 33);
    return;
  }

  if (mode === 'processing') {
    emitStatus({
      session,
      phase: 'processing',
      stage: 'refining',
      preview: '我们先把 Tauri v2 的前后端接口契约固定下来',
    });
    return;
  }

  if (mode === 'done_pasted' || mode === 'done_fallback') {
    emitStatus({
      session,
      phase: 'done',
      raw_text: '嗯我们先把那个 Tauri v2 的前后端接口契约固定下来然后并行开发',
      text: '我们先固定 Tauri v2 的前后端接口契约，再并行开发。',
      refined: true,
      via: mode === 'done_pasted' ? 'pasted' : 'clipboard_fallback',
      fallback_reason: mode === 'done_pasted' ? null : reason,
      timings: { record_ms: 2100, asr_ms: 195, refine_ms: 380, inject_ms: 52 },
    });
    return;
  }

  emitStatus({
    session,
    phase: 'failed',
    code: 'permission',
    message: '未检测到辅助功能权限，请前往系统设置重新开启。',
    recoverable_text: null,
  });
}

export const mockBridge: DesktopBridge = {
  isMock: true,

  async getDictationStatus() {
    return currentStatus;
  },

  async triggerManualToggle() {
    if (currentStatus.phase === 'listening') {
      stopLevelTimer();
      const session = currentStatus.session;
      emitStatus({
        session,
        phase: 'processing',
        stage: 'refining',
        preview: '正在整理为书面表达…',
      });
      await new Promise((r) => setTimeout(r, 450));
      const done: DictationStatus = {
        session,
        phase: 'done',
        raw_text: '嗯那个今天下午三点同步一下前端和后端的联调进度',
        text: '今天下午三点同步一下前后端的联调进度。',
        refined: settings.refine_enabled,
        via: settings.clipboard_only_mode ? 'clipboard_fallback' : 'pasted',
        fallback_reason: settings.clipboard_only_mode ? 'user_clipboard_only_mode' : null,
        timings: { record_ms: 1850, asr_ms: 190, refine_ms: 360, inject_ms: 48 },
      };
      history = [
        {
          id: `h-${Date.now()}`,
          created_at_ms: Date.now(),
          raw_text: done.raw_text,
          final_text: done.text,
          refined: done.refined,
          app_id: 'browser.mock',
          scene_id: 'doc',
          asr_provider: settings.asr_provider,
          llm_provider: settings.llm_provider,
          duration_ms: done.timings.record_ms,
          asr_ms: done.timings.asr_ms,
          refine_ms: done.timings.refine_ms,
          delivery_via: done.via === 'pasted' ? 'pasted' : 'clipboard',
          fallback_reason: done.fallback_reason,
          starred: false,
        },
        ...history,
      ];
      emitStatus(done);
      return done;
    }

    simulateOverlayState('listening');
    return currentStatus;
  },

  async cancelDictation() {
    stopLevelTimer();
    emitStatus({ session: currentStatus.session, phase: 'cancelled' });
  },

  async retryPasteLast() {
    if (currentStatus.phase === 'done') {
      const next: DictationStatus = {
        ...currentStatus,
        via: 'pasted',
        fallback_reason: null,
      };
      emitStatus(next);
      return next;
    }
    return currentStatus;
  },

  async copyTextToClipboard(text: string) {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text).catch(() => undefined);
    }
  },

  async getPermissions(): Promise<PermissionSnapshot> {
    return {
      microphone: 'granted',
      accessibility: 'not_determined',
      input_monitoring: 'granted',
      platform: 'macos',
    };
  },

  async openPermissionSettings() {
    return;
  },

  async getSettings() {
    return { ...settings };
  },

  async updateSettings(next) {
    settings = { ...next };
    return { ...settings };
  },

  async setProviderSecret() {
    return;
  },

  async listHistory(limit = 50, query) {
    const q = query?.trim().toLowerCase();
    const filtered = q
      ? history.filter(
          (item) =>
            item.final_text.toLowerCase().includes(q) || item.raw_text.toLowerCase().includes(q),
        )
      : history;
    return filtered.slice(0, limit);
  },

  async deleteHistoryEntry(id) {
    history = history.filter((item) => item.id !== id);
  },

  async listDictionary() {
    return [...dictionary];
  },

  async upsertDictionaryTerm(term, enabled = true) {
    const trimmed = term.trim();
    const existing = dictionary.find((d) => d.term === trimmed);
    if (existing) {
      existing.enabled = enabled;
      return existing;
    }
    const created: DictionaryEntry = {
      id: `d-${Date.now()}`,
      term: trimmed,
      enabled,
      created_at_ms: Date.now(),
    };
    dictionary = [created, ...dictionary];
    return created;
  },

  async deleteDictionaryTerm(id) {
    dictionary = dictionary.filter((d) => d.id !== id);
  },

  async listSceneMappings() {
    return [...sceneMappings];
  },

  async upsertSceneMapping(mapping) {
    const idx = sceneMappings.findIndex((m) => m.app_id === mapping.app_id);
    if (idx >= 0) {
      sceneMappings[idx] = mapping;
    } else {
      sceneMappings = [mapping, ...sceneMappings];
    }
    return mapping;
  },

  async hideOverlay() {
    stopLevelTimer();
    emitStatus({ session: currentStatus.session, phase: 'idle' });
  },

  async enterFloatingMode() {
    settings = { ...settings, always_show_overlay: true };
    return { ...settings };
  },

  async showMainWindow() {
    return;
  },

  async hideMainToTray() {
    settings = { ...settings, always_show_overlay: false };
    return { ...settings };
  },

  async openLogViewer() {
    return;
  },

  async toggleDevtools() {
    return false;
  },

  async getRuntimeLogs() {
    return {
      log_path: '~/Library/Application Support/com.voiceinput.desktop/voice-input.log',
      lines: ['[mock] [INFO] VoiceInput running in browser MockBridge mode'],
    };
  },

  async listOpenRouterModels() {
    return {
      source_endpoint: 'https://openrouter.ai/api/v1/models/user?output_modalities=all',
      asr_models: [
        { id: 'google/gemini-3.5-transcribe', name: 'Google: Gemini 3.5 Transcribe', mode: 'stt' },
        { id: 'google/gemini-3.1-flash-lite', name: 'Google: Gemini 3.1 Flash Lite', mode: 'chat_audio' },
      ],
      llm_models: [
        { id: 'google/gemini-3.1-flash-lite', name: 'Google: Gemini 3.1 Flash Lite', mode: 'text' },
      ],
    };
  },

  async getLocalAsrStatus() {
    return {
      model_id: 'sherpa-onnx-streaming-paraformer-bilingual-zh-en',
      model_dir: '~/Library/Application Support/com.voiceinput.desktop/models/sherpa-onnx-streaming-paraformer-bilingual-zh-en',
      installed: false,
      downloading: false,
      extracting: false,
      progress_pct: 0,
      downloaded_mb: 0,
      total_mb: 0,
      error: null,
    };
  },

  async downloadLocalAsrModel() {
    return {
      model_id: 'sherpa-onnx-streaming-paraformer-bilingual-zh-en',
      model_dir: '~/Library/Application Support/com.voiceinput.desktop/models/sherpa-onnx-streaming-paraformer-bilingual-zh-en',
      installed: true,
      downloading: false,
      extracting: false,
      progress_pct: 100,
      downloaded_mb: 220,
      total_mb: 220,
      error: null,
    };
  },

  async onStatus(listener): Promise<Unsubscribe> {
    statusListeners.add(listener);
    return () => statusListeners.delete(listener);
  },

  async onLevel(listener): Promise<Unsubscribe> {
    levelListeners.add(listener);
    return () => levelListeners.delete(listener);
  },

  async onRuntimeLog(): Promise<Unsubscribe> {
    return () => undefined;
  },
};
