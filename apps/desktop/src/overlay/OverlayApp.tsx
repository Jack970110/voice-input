import { useEffect, useState } from 'react';
import { bridge } from '../ipc/bridge';
import { simulateOverlayState } from '../ipc/mockBridge';
import type { DictationStatus, FallbackReason, LevelFrame } from '../ipc/types';

const FALLBACK_LABELS: Record<FallbackReason, string> = {
  target_window_changed: '窗口已切换，文字已复制到剪贴板',
  secure_input_locked: '当前处于安全输入模式，文字已复制',
  elevated_window_uipi: '管理员窗口受系统保护，已复制，请按 Ctrl+V',
  paste_timeout: '自动粘贴超时，文字已保留在剪贴板',
  user_clipboard_only_mode: '已复制到剪贴板',
  no_focused_input: '未检测到聚焦输入框 · 已复制到剪贴板',
};

const BAR_WEIGHTS = [0.28, 0.48, 0.72, 0.9, 1.0, 0.82, 0.82, 1.0, 0.9, 0.72, 0.48, 0.28];

const HOTKEY_LABEL: Record<string, string> = {
  RightOption: '右 Option',
  RightCommand: '右 Command',
  LeftOption: '左 Option',
  RightAlt: '右 Alt',
  F8: 'F8',
};

function formatElapsed(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  const m = String(Math.floor(sec / 60)).padStart(2, '0');
  const s = String(sec % 60).padStart(2, '0');
  return `${m}:${s}`;
}

export function OverlayApp() {
  const [status, setStatus] = useState<DictationStatus>({ session: 0, phase: 'idle' });
  const [level, setLevel] = useState<LevelFrame>({
    session: 0,
    rms: 0.1,
    peak: 0.1,
    speech_active: false,
  });
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [hotkeyLabel, setHotkeyLabel] = useState('RightOption');
  const [alwaysShow, setAlwaysShow] = useState(false);
  const [copiedToast, setCopiedToast] = useState(false);

  useEffect(() => {
    let disposed = false;
    let unsubStatus: (() => void) | undefined;
    let unsubLevel: (() => void) | undefined;

    bridge.getDictationStatus().then((st) => {
      if (!disposed) setStatus(st);
    });
    bridge.getSettings().then((cfg) => {
      if (disposed) return;
      setHotkeyLabel(cfg.hotkey_binding);
      setAlwaysShow(cfg.always_show_overlay);
    });
    bridge
      .onStatus((next) => {
        if (disposed) return;
        setStatus((prev) => (next.session < prev.session ? prev : next));
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unsubStatus = fn;
        }
      });
    bridge
      .onLevel((frame) => {
        if (disposed) return;
        setLevel((prev) => (frame.session < prev.session ? prev : frame));
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unsubLevel = fn;
        }
      });

    return () => {
      disposed = true;
      unsubStatus?.();
      unsubLevel?.();
    };
  }, []);

  useEffect(() => {
    if (status.phase !== 'listening') return;
    const id = setInterval(() => setNowMs(Date.now()), 250);
    return () => clearInterval(id);
  }, [status.phase]);

  useEffect(() => {
    if (status.phase !== 'done' || status.via !== 'pasted') return;
    let cancelled = false;
    const timer = setTimeout(async () => {
      const cfg = await bridge.getSettings().catch(() => null);
      if (cancelled) return;
      const keepVisible = cfg ? cfg.always_show_overlay : alwaysShow;
      if (cfg) {
        setHotkeyLabel(cfg.hotkey_binding);
        setAlwaysShow(cfg.always_show_overlay);
      }
      if (keepVisible) {
        setStatus((prev) => ({ session: prev.session, phase: 'idle' }));
      } else {
        bridge.hideOverlay();
      }
    }, 1400);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [status, alwaysShow]);

  const bars = BAR_WEIGHTS.map((weight, idx) => {
    const jitter = ((idx * 17 + Math.round(level.peak * 100)) % 5) * 0.04;
    return Math.max(4, Math.min(26, Math.round((level.rms + jitter) * 26 * weight + 4)));
  });

  return (
    <div className="overlay-stage">
      {(status.phase === 'idle' || status.phase === 'cancelled') && (
        <div className="capsule idle-pill" data-tauri-drag-region>
          <div className="capsule-header" data-tauri-drag-region>
            <span className="dot green" data-tauri-drag-region />
            <span className="drag-title" data-tauri-drag-region>
              {HOTKEY_LABEL[hotkeyLabel] ?? hotkeyLabel}
            </span>
            <div className="idle-actions">
              <button onClick={() => bridge.triggerManualToggle()}>说话</button>
              <button className="ghost" onClick={() => bridge.showMainWindow('overview')}>
                设置
              </button>
            </div>
          </div>
        </div>
      )}

      {status.phase !== 'idle' && status.phase !== 'cancelled' && (
        <div className="capsule" data-tauri-drag-region>
          {status.phase === 'listening' && (
            <>
              <div className="capsule-header" data-tauri-drag-region>
                <span className={status.ready ? 'dot green' : 'dot amber'} />
                <span>
                  {status.locked ? '持续录音' : '正在聆听'} ·{' '}
                  {formatElapsed(nowMs - status.started_at_ms)}
                </span>
                <button onClick={() => bridge.triggerManualToggle()}>完成</button>
                <button className="ghost" onClick={() => bridge.cancelDictation()}>
                  Esc 取消
                </button>
              </div>
              <div className="wave">
                {bars.map((h, i) => (
                  <span
                    key={i}
                    className={level.speech_active ? 'bar active' : 'bar'}
                    style={{ height: `${h}px` }}
                  />
                ))}
              </div>
              {status.live_text && <p className="live-text">{status.live_text}</p>}
            </>
          )}

          {status.phase === 'processing' && (
            <div className="capsule-header">
              <span className="dot blue" />
              <span>
                {status.stage === 'refining' ? '正在整理为书面表达…' : '正在识别并注入…'}
              </span>
            </div>
          )}

          {status.phase === 'done' && (
            <div className="fallback-card">
              <div className="capsule-header">
                <span className={status.via === 'pasted' ? 'dot green' : 'dot amber'} />
                <span>
                  {status.via === 'pasted'
                    ? `已插入 · ${status.timings.asr_ms + (status.timings.refine_ms ?? 0) + status.timings.inject_ms}ms`
                    : FALLBACK_LABELS[status.fallback_reason ?? 'user_clipboard_only_mode']}
                </span>
              </div>
              <p className="live-text">{status.text}</p>
              {status.via === 'clipboard_fallback' && (
                <div className="actions">
                  <button
                    onClick={async () => {
                      await bridge.copyTextToClipboard(status.text);
                      setCopiedToast(true);
                      setTimeout(() => setCopiedToast(false), 1200);
                    }}
                  >
                    {copiedToast ? '已复制 ✓' : '复制'}
                  </button>
                  <button onClick={() => bridge.retryPasteLast()}>粘贴到当前输入框</button>
                  <button
                    className="ghost"
                    onClick={() => {
                      if (alwaysShow) {
                        setStatus((prev) => ({ session: prev.session, phase: 'idle' }));
                      } else {
                        bridge.hideOverlay();
                      }
                    }}
                  >
                    关闭
                  </button>
                </div>
              )}
            </div>
          )}

          {status.phase === 'failed' && (
            <div className="fallback-card">
              <div className="capsule-header">
                <span className="dot red" />
                <span>{status.message}</span>
              </div>
              <div className="actions">
                <button onClick={() => bridge.showMainWindow('overview')}>打开诊断</button>
                <button className="ghost" onClick={() => bridge.hideOverlay()}>
                  关闭
                </button>
              </div>
            </div>
          )}
        </div>
      )}

      {bridge.isMock && (
        <div className="mock-toolbar">
          <button onClick={() => simulateOverlayState('listening')}>录音态</button>
          <button onClick={() => simulateOverlayState('processing')}>润色态</button>
          <button onClick={() => simulateOverlayState('done_pasted')}>已粘贴</button>
          <button onClick={() => simulateOverlayState('done_fallback', 'secure_input_locked')}>
            安全输入兜底
          </button>
          <button onClick={() => simulateOverlayState('failed')}>权限失败</button>
        </div>
      )}
    </div>
  );
}
