import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  AppSceneMapping,
  AppSettings,
  DesktopBridge,
  DictationStatus,
  DictionaryEntry,
  HistoryEntry,
  LevelFrame,
  LocalAsrStatusSnapshot,
  PermissionKind,
  PermissionSnapshot,
  OpenRouterModelsSnapshot,
  RuntimeLogEvent,
  RuntimeLogSnapshot,
  Unsubscribe,
} from './types';

export const tauriBridge: DesktopBridge = {
  isMock: false,

  getDictationStatus: () => invoke<DictationStatus>('get_dictation_status'),
  triggerManualToggle: () => invoke<DictationStatus>('trigger_manual_toggle'),
  cancelDictation: () => invoke<void>('cancel_dictation'),
  retryPasteLast: () => invoke<DictationStatus>('retry_paste_last'),
  copyTextToClipboard: (text) => invoke<void>('copy_text_to_clipboard', { text }),
  getPermissions: () => invoke<PermissionSnapshot>('get_permissions'),
  openPermissionSettings: (kind: PermissionKind) =>
    invoke<void>('open_permission_settings', { kind }),
  getSettings: () => invoke<AppSettings>('get_settings'),
  updateSettings: (settings) => invoke<AppSettings>('update_settings', { settings }),
  setProviderSecret: (provider, apiKey) =>
    invoke<void>('set_provider_secret', { provider, apiKey }),
  listHistory: (limit, query) => invoke<HistoryEntry[]>('list_history', { limit, query }),
  deleteHistoryEntry: (id) => invoke<void>('delete_history_entry', { id }),
  listDictionary: () => invoke<DictionaryEntry[]>('list_dictionary'),
  upsertDictionaryTerm: (term, enabled) =>
    invoke<DictionaryEntry>('upsert_dictionary_term', { term, enabled }),
  deleteDictionaryTerm: (id) => invoke<void>('delete_dictionary_term', { id }),
  listSceneMappings: () => invoke<AppSceneMapping[]>('list_scene_mappings'),
  upsertSceneMapping: (mapping) => invoke<AppSceneMapping>('upsert_scene_mapping', { mapping }),
  hideOverlay: () => invoke<void>('hide_overlay'),
  enterFloatingMode: () => invoke<AppSettings>('enter_floating_mode'),
  showMainWindow: (tab) => invoke<void>('show_main_window', { tab }),
  hideMainToTray: () => invoke<AppSettings>('hide_main_to_tray'),
  openLogViewer: () => invoke<void>('open_log_viewer'),
  toggleDevtools: () => invoke<boolean>('toggle_devtools'),
  getRuntimeLogs: () => invoke<RuntimeLogSnapshot>('get_runtime_logs'),
  listOpenRouterModels: (baseUrl) =>
    invoke<OpenRouterModelsSnapshot>('list_openrouter_models', { baseUrl }),
  getLocalAsrStatus: () => invoke<LocalAsrStatusSnapshot>('get_local_asr_status'),
  downloadLocalAsrModel: () => invoke<LocalAsrStatusSnapshot>('download_local_asr_model'),

  async onStatus(listener): Promise<Unsubscribe> {
    return listen<DictationStatus>('dictation:status', (event) => listener(event.payload));
  },

  async onLevel(listener): Promise<Unsubscribe> {
    return listen<LevelFrame>('dictation:level', (event) => listener(event.payload));
  },

  async onRuntimeLog(listener): Promise<Unsubscribe> {
    return listen<RuntimeLogEvent>('runtime:log', (event) => listener(event.payload));
  },
};
