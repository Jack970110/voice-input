import { useEffect, useRef, useState } from 'react';
import { bridge } from '../ipc/bridge';
import type {
  AppSceneMapping,
  AppSettings,
  DictationStatus,
  DictionaryEntry,
  FailureCode,
  HistoryEntry,
  LocalAsrStatusSnapshot,
  OpenRouterModelsSnapshot,
  PermissionKind,
  PermissionSnapshot,
  PermissionState,
  ProcessingStage,
  SceneCategory,
} from '../ipc/types';

type TabKey = 'overview' | 'history' | 'dictionary' | 'scenes' | 'settings';

const PERM_LABEL: Record<PermissionState, string> = {
  granted: '已授权',
  denied: '未授权',
  not_determined: '待授权',
  not_required: '无需授权',
};

const STAGE_LABEL: Record<ProcessingStage, string> = {
  finalizing: '收尾录音中',
  transcribing: '语音识别中',
  refining: '书面润色中',
  inserting: '正在插入文本',
};

const FAILURE_LABEL: Record<FailureCode, string> = {
  no_speech: '未检测到语音',
  permission: '缺少系统权限',
  audio: '音频采集异常',
  asr: '语音识别异常',
  inject: '文本插入异常',
};

const SCENE_LABEL: Record<SceneCategory, string> = {
  chat: '即时通讯',
  email: '邮件',
  doc: '文档笔记',
  code: '研发代码',
  terminal: '终端',
  custom: '自定义',
};

const HOTKEY_LABEL: Record<string, string> = {
  RightOption: '右 Option',
  RightCommand: '右 Command',
  LeftOption: '左 Option',
  RightAlt: '右 Alt',
  F8: 'F8',
};

function formatStatusLabel(status: DictationStatus): string {
  switch (status.phase) {
    case 'idle':
      return '待命';
    case 'listening':
      return status.locked ? '持续录音中' : '正在聆听';
    case 'processing':
      return STAGE_LABEL[status.stage] ?? '处理中';
    case 'done':
      return status.via === 'pasted' ? '已完成并插入' : '已完成（已复制）';
    case 'failed':
      return '执行失败';
    case 'cancelled':
      return '已取消';
  }
}

function formatDeliveryLabel(via: string): string {
  if (via === 'pasted') return '已自动插入';
  if (via === 'clipboard' || via === 'clipboard_fallback') return '已复制到剪贴板';
  return via;
}

export function App() {
  const [tab, setTab] = useState<TabKey>('overview');
  const [status, setStatus] = useState<DictationStatus>({ session: 0, phase: 'idle' });
  const [permissions, setPermissions] = useState<PermissionSnapshot | null>(null);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [historyQuery, setHistoryQuery] = useState('');
  const [dictionary, setDictionary] = useState<DictionaryEntry[]>([]);
  const [scenes, setScenes] = useState<AppSceneMapping[]>([]);
  const [newTerm, setNewTerm] = useState('');
  const [newAppId, setNewAppId] = useState('');
  const [newScene, setNewScene] = useState<SceneCategory>('doc');
  const [sandboxText, setSandboxText] = useState('');
  const [secretProvider, setSecretProvider] = useState('openrouter');
  const [secretValue, setSecretValue] = useState('');
  const [secretSavedMsg, setSecretSavedMsg] = useState('');
  const [orModels, setOrModels] = useState<OpenRouterModelsSnapshot | null>(null);
  const [orModelsLoading, setOrModelsLoading] = useState(false);
  const [orModelsError, setOrModelsError] = useState('');
  const [localAsr, setLocalAsr] = useState<LocalAsrStatusSnapshot | null>(null);
  const settingsRef = useRef<AppSettings | null>(null);
  const [modeSavedHint, setModeSavedHint] = useState('');

  async function refreshPermissions() {
    setPermissions(await bridge.getPermissions());
  }

  async function refreshHistory(query = historyQuery) {
    setHistory(await bridge.listHistory(50, query || undefined));
  }

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    let unsubLog: (() => void) | undefined;

    Promise.all([
      bridge.getDictationStatus(),
      bridge.getPermissions(),
      bridge.getSettings(),
      bridge.listHistory(50),
      bridge.listDictionary(),
      bridge.listSceneMappings(),
      bridge.getLocalAsrStatus(),
    ]).then(([st, perm, cfg, hist, dict, sc, lasr]) => {
      if (disposed) return;
      setStatus(st);
      setPermissions(perm);
      settingsRef.current = cfg;
      setSettings(cfg);
      setHistory(hist);
      setDictionary(dict);
      setScenes(sc);
      setLocalAsr(lasr);
    });

    bridge
      .onStatus((next) => {
        if (disposed) return;
        setStatus((prev) => (next.session < prev.session ? prev : next));
        if (next.phase === 'done') {
          if (bridge.isMock) {
            setSandboxText((prev) => (prev ? `${prev}\n${next.text}` : next.text));
          }
          bridge.listHistory(50).then(setHistory);
        }
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unsub = fn;
        }
      });

    bridge
      .onRuntimeLog((entry) => {
        if (disposed) return;
        if (entry.level === 'ERROR') {
          console.error(`[VoiceInput] ${entry.line}`);
        } else if (entry.level === 'WARN') {
          console.warn(`[VoiceInput] ${entry.line}`);
        } else {
          console.info(`[VoiceInput] ${entry.line}`);
        }
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unsubLog = fn;
        }
      });

    return () => {
      disposed = true;
      unsub?.();
      unsubLog?.();
    };
  }, []);

  useEffect(() => {
    const onKeyDown = async (e: KeyboardEvent) => {
      const key = e.key.toLowerCase();
      const isMacDevtools = e.metaKey && e.altKey && key === 'i';
      const isWinDevtools = e.ctrlKey && e.shiftKey && key === 'i';
      const isF12 = e.key === 'F12';
      const isLogAlias = (e.metaKey || e.ctrlKey) && e.shiftKey && key === 'l';

      if (isMacDevtools || isWinDevtools || isF12 || isLogAlias) {
        e.preventDefault();
        try {
          const opened = await bridge.toggleDevtools();
          if (opened) {
            const snap = await bridge.getRuntimeLogs();
            console.groupCollapsed(`[VoiceInput] 历史后台日志 (${snap.log_path})`);
            for (const line of snap.lines) {
              console.info(line);
            }
            console.groupEnd();
          }
        } catch (err) {
          console.warn('[VoiceInput] 打开开发者工具失败:', err);
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  useEffect(() => {
    if (!localAsr?.downloading) return;
    const id = setInterval(async () => {
      const snap = await bridge.getLocalAsrStatus();
      setLocalAsr(snap);
      if (!snap.downloading && snap.installed) {
        clearInterval(id);
        const latest = settingsRef.current;
        if (latest && latest.asr_provider !== 'local_sherpa') {
          await handleSettingPatch({ asr_provider: 'local_sherpa', refine_enabled: false });
        }
      }
    }, 600);
    return () => clearInterval(id);
  }, [localAsr?.downloading]);

  async function handleDownloadLocalAsr() {
    const snap = await bridge.downloadLocalAsrModel();
    setLocalAsr(snap);
    if (snap.installed) {
      await handleSettingPatch({ asr_provider: 'local_sherpa', refine_enabled: false });
    }
  }

  async function handleAddTerm() {
    if (!newTerm.trim()) return;
    await bridge.upsertDictionaryTerm(newTerm.trim(), true);
    setNewTerm('');
    setDictionary(await bridge.listDictionary());
  }

  async function handleAddScene() {
    if (!newAppId.trim()) return;
    await bridge.upsertSceneMapping({
      app_id: newAppId.trim(),
      scene_id: newScene,
      custom_prompt: null,
    });
    setNewAppId('');
    setScenes(await bridge.listSceneMappings());
  }

  async function handleSaveSecret() {
    if (!secretValue.trim()) return;
    await bridge.setProviderSecret(secretProvider, secretValue.trim());
    setSecretValue('');
    setSecretSavedMsg('密钥已安全保存到本机。');
    setTimeout(() => setSecretSavedMsg(''), 2500);
    if (secretProvider === 'openrouter') {
      handleFetchOpenRouterModels();
    }
  }

  async function handleFetchOpenRouterModels() {
    setOrModelsLoading(true);
    setOrModelsError('');
    try {
      const snap = await bridge.listOpenRouterModels(settings?.openrouter_base_url);
      setOrModels(snap);
      if (settings) {
        const patch: Partial<AppSettings> = {};
        if (
          settings.asr_provider !== 'local_sherpa' &&
          snap.asr_models.length > 0 &&
          !snap.asr_models.some((m) => m.id === settings.asr_provider)
        ) {
          patch.asr_provider = snap.asr_models[0].id;
        }
        if (
          snap.llm_models.length > 0 &&
          !snap.llm_models.some((m) => m.id === settings.llm_provider)
        ) {
          patch.llm_provider = snap.llm_models[0].id;
        }
        if (Object.keys(patch).length > 0) {
          await handleSettingPatch(patch);
        }
      }
    } catch (err) {
      setOrModelsError(String(err));
    } finally {
      setOrModelsLoading(false);
    }
  }

  async function handleSettingPatch(patch: Partial<AppSettings>) {
    const current = settingsRef.current ?? settings;
    if (!current) return;
    const merged = { ...current, ...patch };
    settingsRef.current = merged;
    setSettings(merged);
    const updated = await bridge.updateSettings(merged);
    settingsRef.current = updated;
    setSettings(updated);
  }

  async function handleSelectWorkMode(mode: 'local_direct' | 'local_plus_or' | 'cloud_or') {
    const fallbackCloudAsr =
      orModels?.asr_models[0]?.id ||
      (settings?.asr_provider && settings.asr_provider !== 'local_sherpa'
        ? settings.asr_provider
        : 'google/gemini-3.1-flash-lite');
    if (mode === 'local_direct') {
      await handleSettingPatch({ asr_provider: 'local_sherpa', refine_enabled: false });
      setModeSavedHint('已切换为「纯本地极速直出」：语音识别走本机 sherpa-onnx，润色已关闭，全程不调用 OpenRouter。');
    } else if (mode === 'local_plus_or') {
      await handleSettingPatch({ asr_provider: 'local_sherpa', refine_enabled: true });
      setModeSavedHint('已切换为「本地实时识别 + OpenRouter 轻纠错」：边说边出字，松手后调用 OpenRouter 补标点去口癖。');
    } else {
      await handleSettingPatch({ asr_provider: fallbackCloudAsr });
      setModeSavedHint(`已切换为「OpenRouter 云端识别」：语音转写模型 ${fallbackCloudAsr}。`);
    }
    setTimeout(() => setModeSavedHint(''), 4000);
  }

  function renderPermissionCard(label: string, kind: PermissionKind, state: PermissionState) {
    const ok = state === 'granted' || state === 'not_required';
    return (
      <div className="card">
        <div className="row-between">
          <div className="card-label">{label}</div>
          <span className={ok ? 'pill ok' : 'pill warn'}>{PERM_LABEL[state]}</span>
        </div>
        {!ok && (
          <button className="secondary-btn" onClick={() => bridge.openPermissionSettings(kind)}>
            前往系统设置
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <strong>VoiceInput</strong>
          {bridge.isMock && <span className="badge">Mock 独立前端模式</span>}
        </div>
        <nav className="nav">
          {(
            [
              ['overview', '概览与沙箱'],
              ['history', '历史记录'],
              ['dictionary', '个人词典'],
              ['scenes', '应用场景'],
              ['settings', '设置与密钥'],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              className={tab === key ? 'nav-item active' : 'nav-item'}
              onClick={() => setTab(key)}
            >
              {label}
            </button>
          ))}
        </nav>
        <div className="sidebar-footer">
          {bridge.isMock ? (
            <a href="/overlay.html" target="_blank" rel="noreferrer">
              打开悬浮胶囊预览
            </a>
          ) : (
            <button
              type="button"
              className="primary"
              style={{ width: '100%' }}
              onClick={async () => {
                const updated = await bridge.hideMainToTray();
                settingsRef.current = updated;
                setSettings(updated);
              }}
            >
              收起到菜单栏（按热键随叫随到）
            </button>
          )}
        </div>
      </aside>

      <main className="content">
        {tab === 'overview' && (
          <section className="panel">
            <div className="row-between section-head">
              <h2>三步权限诊断与体验沙箱</h2>
              <button className="secondary-btn" onClick={refreshPermissions}>
                刷新权限状态
              </button>
            </div>
            {permissions && (
              <div className="grid-3">
                {renderPermissionCard('1. 麦克风权限', 'microphone', permissions.microphone)}
                {renderPermissionCard('2. 辅助功能', 'accessibility', permissions.accessibility)}
                {renderPermissionCard('3. 输入监控', 'input_monitoring', permissions.input_monitoring)}
              </div>
            )}

            <div className="sandbox">
              <div className="sandbox-bar">
                <span>
                  当前状态：<strong>{formatStatusLabel(status)}</strong> · 默认热键{' '}
                  <code>
                    {HOTKEY_LABEL[settings?.hotkey_binding ?? 'RightOption'] ??
                      settings?.hotkey_binding ??
                      '右 Option'}
                  </code>
                </span>
                <button className="primary" onClick={() => bridge.triggerManualToggle()}>
                  {status.phase === 'listening' ? '停止并处理' : '手动开始录音'}
                </button>
              </div>
              {status.phase === 'failed' && (
                <div className="error-banner">
                  <strong>执行失败（{FAILURE_LABEL[status.code] ?? status.code}）：</strong>
                  {status.message}
                </div>
              )}
              <textarea
                rows={7}
                placeholder="在此练习语音输入：按住热键说话，或点击上方按钮测试识别、润色与插入闭环。"
                value={sandboxText}
                onChange={(e) => setSandboxText(e.target.value)}
              />
            </div>
          </section>
        )}

        {tab === 'history' && (
          <section className="panel">
            <div className="row-between section-head">
              <h2>历史记录 ({history.length})</h2>
              <div className="row">
                <input
                  className="compact-input"
                  value={historyQuery}
                  onChange={(e) => {
                    setHistoryQuery(e.target.value);
                    refreshHistory(e.target.value);
                  }}
                  placeholder="搜索历史文本…"
                />
              </div>
            </div>
            <div className="list">
              {history.map((item) => (
                <article key={item.id} className="list-item">
                  <div className="row-between">
                    <p className="final-text">{item.final_text}</p>
                    <div className="row">
                      <button
                        className="secondary-btn"
                        onClick={() => bridge.copyTextToClipboard(item.final_text)}
                      >
                        复制
                      </button>
                      <button
                        className="secondary-btn"
                        onClick={async () => {
                          await bridge.deleteHistoryEntry(item.id);
                          refreshHistory();
                        }}
                      >
                        删除
                      </button>
                    </div>
                  </div>
                  <p className="meta">
                    原文：{item.raw_text} · 识别 {item.asr_ms}ms
                    {item.refine_ms != null ? ` · 润色 ${item.refine_ms}ms` : ' · 原文直出'} ·{' '}
                    {formatDeliveryLabel(item.delivery_via)}
                  </p>
                </article>
              ))}
            </div>
          </section>
        )}

        {tab === 'dictionary' && (
          <section className="panel">
            <h2>个人专有名词词典</h2>
            <div className="row">
              <input
                value={newTerm}
                onChange={(e) => setNewTerm(e.target.value)}
                onKeyDown={(e) => e.key === 'Enter' && handleAddTerm()}
                placeholder="输入专有名词，例如 Kubernetes / Tauri v2 / Silero VAD"
              />
              <button className="primary" onClick={handleAddTerm}>
                添加词条
              </button>
            </div>
            <div className="chips">
              {dictionary.map((d) => (
                <span key={d.id} className="chip">
                  {d.term}
                  <button
                    onClick={async () => {
                      await bridge.deleteDictionaryTerm(d.id);
                      setDictionary(await bridge.listDictionary());
                    }}
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
          </section>
        )}

        {tab === 'scenes' && (
          <section className="panel">
            <h2>本地应用感知与场景映射</h2>
            <div className="row" style={{ marginBottom: 14 }}>
              <input
                value={newAppId}
                onChange={(e) => setNewAppId(e.target.value)}
                placeholder="Bundle ID 或进程名，如 com.apple.Notes / Code.exe"
              />
              <select
                style={{ width: 160 }}
                value={newScene}
                onChange={(e) => setNewScene(e.target.value as SceneCategory)}
              >
                <option value="chat">即时通讯</option>
                <option value="email">邮件</option>
                <option value="doc">文档笔记</option>
                <option value="code">研发代码</option>
                <option value="terminal">终端</option>
              </select>
              <button className="primary" onClick={handleAddScene}>
                保存规则
              </button>
            </div>
            <div className="list">
              {scenes.map((s) => (
                <div key={s.app_id} className="list-item row-between">
                  <code>{s.app_id}</code>
                  <span className="badge">{SCENE_LABEL[s.scene_id] ?? s.scene_id}</span>
                </div>
              ))}
            </div>
          </section>
        )}

        {tab === 'settings' && settings && (
          <section className="panel">
            <h2>核心交互与密钥配置</h2>
            <div className="form">
              <div className="card" style={{ borderColor: settings.asr_provider === 'local_sherpa' ? '#2563eb' : undefined }}>
                <div className="row-between">
                  <div>
                    <div className="card-label" style={{ fontWeight: 600, color: '#0f172a' }}>
                      本地离线实时流式识别（sherpa-onnx Paraformer · macOS &amp; Windows 通用）
                    </div>
                    <p className="meta" style={{ marginTop: 4 }}>
                      边说边在悬浮胶囊实时出字、松手约 50~150ms 收尾上屏；完全免费离线运行，不消耗云端额度。
                    </p>
                  </div>
                  <span
                    className={
                      localAsr?.installed
                        ? settings.asr_provider === 'local_sherpa'
                          ? 'pill ok'
                          : 'pill'
                        : 'pill warn'
                    }
                  >
                    {localAsr?.downloading
                      ? localAsr.extracting
                        ? '解压中…'
                        : `下载中 ${localAsr.progress_pct}%`
                      : localAsr?.installed
                        ? settings.asr_provider === 'local_sherpa'
                          ? '已启用本地流式'
                          : '模型已就绪'
                        : '未下载'}
                  </span>
                </div>

                {localAsr?.downloading && (
                  <div style={{ marginTop: 10 }}>
                    <div
                      style={{
                        height: 8,
                        borderRadius: 999,
                        background: '#e2e8f0',
                        overflow: 'hidden',
                      }}
                    >
                      <div
                        style={{
                          width: `${localAsr.progress_pct}%`,
                          height: '100%',
                          background: '#2563eb',
                          transition: 'width 0.3s ease',
                        }}
                      />
                    </div>
                    <p className="meta" style={{ marginTop: 4 }}>
                      {localAsr.extracting
                        ? '下载完成，正在解压并预热本地 ONNX 模型…'
                        : `已下载 ${localAsr.downloaded_mb} MB${localAsr.total_mb > 0 ? ` / ${localAsr.total_mb} MB` : ''}`}
                    </p>
                  </div>
                )}

                {localAsr?.error && (
                  <div className="error-banner" style={{ marginTop: 8 }}>
                    {localAsr.error}
                  </div>
                )}

                <div className="row" style={{ marginTop: 10 }}>
                  {!localAsr?.installed ? (
                    <button
                      type="button"
                      className="primary"
                      disabled={Boolean(localAsr?.downloading)}
                      onClick={handleDownloadLocalAsr}
                    >
                      {localAsr?.downloading
                        ? '正在下载双语流式模型…'
                        : '一键下载并启用本地流式模型（~220MB）'}
                    </button>
                  ) : (
                    <div className="chips" style={{ width: '100%' }}>
                      <button
                        type="button"
                        className={
                          settings.asr_provider === 'local_sherpa' && !settings.refine_enabled
                            ? 'primary'
                            : 'secondary-btn'
                        }
                        style={{ marginTop: 0 }}
                        onClick={() => handleSelectWorkMode('local_direct')}
                      >
                        {settings.asr_provider === 'local_sherpa' && !settings.refine_enabled
                          ? '✓ 当前：纯本地极速直出（0 云端调用）'
                          : '切到：纯本地极速直出（0 云端调用）'}
                      </button>
                      <button
                        type="button"
                        className={
                          settings.asr_provider === 'local_sherpa' && settings.refine_enabled
                            ? 'primary'
                            : 'secondary-btn'
                        }
                        style={{ marginTop: 0 }}
                        onClick={() => handleSelectWorkMode('local_plus_or')}
                      >
                        {settings.asr_provider === 'local_sherpa' && settings.refine_enabled
                          ? '✓ 当前：本地识别 + OpenRouter 轻纠错'
                          : '切到：本地识别 + OpenRouter 轻纠错'}
                      </button>
                      <button
                        type="button"
                        className={
                          settings.asr_provider !== 'local_sherpa' ? 'primary' : 'secondary-btn'
                        }
                        style={{ marginTop: 0 }}
                        onClick={() => handleSelectWorkMode('cloud_or')}
                      >
                        {settings.asr_provider !== 'local_sherpa'
                          ? '✓ 当前：OpenRouter 云端识别'
                          : '切到：OpenRouter 云端识别'}
                      </button>
                    </div>
                  )}
                </div>
                {modeSavedHint && (
                  <p className="meta" style={{ marginTop: 8, color: '#1d4ed8' }}>
                    {modeSavedHint}
                  </p>
                )}
                {settings.asr_provider === 'local_sherpa' && !settings.refine_enabled && (
                  <p className="meta" style={{ marginTop: 6, color: '#15803d' }}>
                    已完全离线：本次语音识别与输出均在本地完成，下方 OpenRouter 配置不会触发任何网络请求。
                  </p>
                )}
              </div>

              <label>
                全局热键
                <select
                  value={settings.hotkey_binding}
                  onChange={(e) => handleSettingPatch({ hotkey_binding: e.target.value })}
                >
                  <option value="RightOption">右 Option（macOS 推荐）</option>
                  <option value="RightCommand">右 Command</option>
                  <option value="LeftOption">左 Option</option>
                  <option value="RightAlt">右 Alt（Windows 推荐）</option>
                  <option value="F8">F8</option>
                </select>
              </label>
              <label>
                激活模式
                <select
                  value={settings.activation_mode}
                  onChange={(e) =>
                    handleSettingPatch({
                      activation_mode: e.target.value as AppSettings['activation_mode'],
                    })
                  }
                >
                  <option value="hold_or_toggle">按住 / 轻按自动融合（轻按锁定 / 长按松手停）</option>
                  <option value="hold_only">仅按住说话</option>
                  <option value="toggle_only">仅按键切换</option>
                </select>
              </label>
              <label>
                OpenRouter 接口地址（默认官方地址，支持自定义网关或代理）
                <div className="row" style={{ marginTop: 6 }}>
                  <input
                    style={{ marginTop: 0 }}
                    type="text"
                    value={settings.openrouter_base_url || 'https://openrouter.ai/api/v1'}
                    onChange={(e) => handleSettingPatch({ openrouter_base_url: e.target.value })}
                    placeholder="https://openrouter.ai/api/v1"
                  />
                  <button
                    type="button"
                    className="primary"
                    disabled={orModelsLoading}
                    onClick={handleFetchOpenRouterModels}
                  >
                    {orModelsLoading ? '检测中…' : '检测账号可用模型'}
                  </button>
                </div>
                {orModels && (
                  <p className="meta" style={{ marginTop: 6 }}>
                    已从账号 Guardrails 放行列表拉取：语音可用 {orModels.asr_models.length} 个、文本润色可用{' '}
                    {orModels.llm_models.length} 个（若原模型失效已自动为你切到首个可用模型）。
                  </p>
                )}
                {orModelsError && (
                  <div className="error-banner" style={{ marginTop: 8 }}>
                    {orModelsError}
                  </div>
                )}
              </label>
              <label>
                语音识别模型 ID（可点上方「检测账号可用模型」自动列出你组织放行的在线语音模型，或直接输入）
                <input
                  list="openrouter-asr-models"
                  type="text"
                  value={settings.asr_provider}
                  onChange={(e) => handleSettingPatch({ asr_provider: e.target.value })}
                  placeholder="如 google/gemini-3.5-transcribe 或 google/gemini-3.1-flash-lite"
                />
                <datalist id="openrouter-asr-models">
                  {orModels && orModels.asr_models.length > 0 ? (
                    orModels.asr_models.map((m) => (
                      <option key={m.id} value={m.id}>
                        [{m.mode === 'stt' ? 'STT' : '多模态音频'}] {m.name}
                      </option>
                    ))
                  ) : (
                    <>
                      <option value="google/gemini-3.1-flash-lite">[多模态音频] Gemini 3.1 Flash Lite（推荐）</option>
                      <option value="google/gemini-3.5-transcribe">[STT] Google Gemini 3.5 Transcribe</option>
                      <option value="microsoft/mai-transcribe-2.5">[STT] Microsoft MAI-Transcribe 2.5</option>
                      <option value="cohere/transcribe-2-nano">[STT] Cohere Transcribe 2 Nano</option>
                      <option value="elevenlabs/scribe-v2">[STT] ElevenLabs Scribe v2</option>
                      <option value="google/gemini-3-flash-preview">[多模态音频] Gemini 3 Flash Preview</option>
                      <option value="xiaomi/mimo-v2.6-flash">[多模态音频] Xiaomi MiMo-V2.6-Flash</option>
                      <option value="qwen/qwen-audio-3.1-asr-flash">[STT] Qwen Audio 3.1 ASR Flash</option>
                    </>
                  )}
                </datalist>
                {orModels && orModels.asr_models.length > 0 && (
                  <div className="chips" style={{ marginTop: 8 }}>
                    {orModels.asr_models.slice(0, 12).map((m) => (
                      <button
                        key={m.id}
                        type="button"
                        className={settings.asr_provider === m.id ? 'primary' : 'secondary-btn'}
                        style={{ marginTop: 0, padding: '4px 10px', fontSize: 12 }}
                        onClick={() => handleSettingPatch({ asr_provider: m.id })}
                      >
                        [{m.mode === 'stt' ? 'STT' : '音频'}] {m.id}
                      </button>
                    ))}
                  </div>
                )}
              </label>
              <label>
                书面润色模型 ID（可下拉选择或手填组织白名单中的任意模型）
                <input
                  list="openrouter-llm-models"
                  type="text"
                  value={settings.llm_provider}
                  onChange={(e) => handleSettingPatch({ llm_provider: e.target.value })}
                  placeholder="如 google/gemini-3.1-flash-lite"
                />
                <datalist id="openrouter-llm-models">
                  {orModels && orModels.llm_models.length > 0 ? (
                    orModels.llm_models.slice(0, 60).map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.name}
                      </option>
                    ))
                  ) : (
                    <>
                      <option value="google/gemini-3.1-flash-lite">Google Gemini 3.1 Flash Lite（推荐）</option>
                      <option value="google/gemini-3-flash-preview">Google Gemini 3 Flash Preview</option>
                      <option value="xiaomi/mimo-v2.6-flash">Xiaomi MiMo-V2.6-Flash</option>
                      <option value="meta/muse-ember-1.1:free">Meta Muse Ember 1.1 (free)</option>
                    </>
                  )}
                </datalist>
                {orModels && orModels.llm_models.length > 0 && (
                  <div className="chips" style={{ marginTop: 8 }}>
                    {orModels.llm_models.slice(0, 10).map((m) => (
                      <button
                        key={m.id}
                        type="button"
                        className={settings.llm_provider === m.id ? 'primary' : 'secondary-btn'}
                        style={{ marginTop: 0, padding: '4px 10px', fontSize: 12 }}
                        onClick={() => handleSettingPatch({ llm_provider: m.id })}
                      >
                        {m.id}
                      </button>
                    ))}
                  </div>
                )}
              </label>
              <label className="checkbox">
                <input
                  type="checkbox"
                  checked={settings.refine_enabled}
                  onChange={(e) => handleSettingPatch({ refine_enabled: e.target.checked })}
                />
                启用保真轻纠错（仅去口癖/修错字/补标点，不改写原意；关闭则 100% 逐字原话直出）
              </label>
              <label className="checkbox">
                <input
                  type="checkbox"
                  checked={settings.reliable_paste_enabled}
                  onChange={(e) => handleSettingPatch({ reliable_paste_enabled: e.target.checked })}
                />
                启用全格式剪贴板事务粘贴与防历史污染标记
              </label>
              <label className="checkbox">
                <input
                  type="checkbox"
                  checked={settings.clipboard_only_mode}
                  onChange={(e) => handleSettingPatch({ clipboard_only_mode: e.target.checked })}
                />
                仅复制到剪贴板模式（不自动触发模拟粘贴）
              </label>
              <label className="checkbox">
                <input
                  type="checkbox"
                  checked={settings.always_show_overlay}
                  onChange={(e) => handleSettingPatch({ always_show_overlay: e.target.checked })}
                />
                空闲时常驻迷你悬浮胶囊（默认关闭：仅按热键说话时无焦点浮现，上屏后自动隐退）
              </label>

              <div className="card" style={{ marginTop: 8 }}>
                <div className="card-label">
                  云端引擎 API Key（仅保存在本机当前用户目录下）
                </div>
                <div className="row" style={{ marginTop: 8 }}>
                  <select
                    style={{ width: 220, marginTop: 0 }}
                    value={secretProvider}
                    onChange={(e) => setSecretProvider(e.target.value)}
                  >
                    <option value="openrouter">OpenRouter（一钥双用：识别 + 润色）</option>
                    <option value="aliyun_dashscope">阿里云百炼（Fun-ASR + Qwen）</option>
                    <option value="volcengine_doubao">火山引擎豆包 ASR</option>
                    <option value="openai_asr">OpenAI 兼容 HTTP ASR</option>
                  </select>
                  <input
                    style={{ marginTop: 0 }}
                    type="password"
                    value={secretValue}
                    onChange={(e) => setSecretValue(e.target.value)}
                    placeholder="输入 sk-or-v1-... 或对应厂商 Key"
                  />
                  <button className="primary" onClick={handleSaveSecret}>
                    保存密钥
                  </button>
                </div>
                {secretSavedMsg && <p className="meta" style={{ marginTop: 8 }}>{secretSavedMsg}</p>}
              </div>
            </div>
          </section>
        )}
      </main>
    </div>
  );
}
