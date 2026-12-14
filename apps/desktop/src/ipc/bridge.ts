import { mockBridge } from './mockBridge';
import { tauriBridge } from './tauriBridge';
import type { DesktopBridge } from './types';

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export const bridge: DesktopBridge = isTauriRuntime() ? tauriBridge : mockBridge;
