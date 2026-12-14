# IPC 契约与前后端并行开发边界

本文档定义 `apps/desktop/src`（前端）与 `crates/*` + `apps/desktop/src-tauri`（后端）之间的唯一接口边界。只要不破坏下述数据结构和事件语义，前后端可以完全并行开发并在各自轨道独立验证。

## 1. 目录与所有权边界

| 并行轨道 | 负责目录 | 可独立运行的验证方式 |
| --- | --- | --- |
| **前端轨道（UI / 交互）** | `apps/desktop/src/**`, `index.html`, `overlay.html` | `pnpm dev:ui`（MockBridge 浏览器实时预览）+ `pnpm typecheck` |
| **Rust 核心与 AI 轨道** | `crates/core/**`, `crates/audio/**`, `crates/asr/**`, `crates/refine/**` | `cargo test -p voice-core -p voice-refine` |
| **系统适配与存储轨道** | `crates/platform/**`, `crates/storage/**` | 平台单测 + `cargo check --workspace` |
| **Tauri 装配轨道** | `apps/desktop/src-tauri/**` | `pnpm dev:desktop` 端到端集成 |

## 2. 后端向前端推送事件（Events）

| 事件名 | 频率 | 载荷类型 | 说明 |
| --- | --- | --- | --- |
| `dictation:status` | 状态变更时 | `DictationStatus` | 携带单调递增 `session: number`，前端忽略 `session < currentSession` 的过期事件 |
| `dictation:level` | 限频 30 Hz | `LevelFrame` | `{ session, rms, peak, speech_active }`，仅在 `Listening` 阶段推送给 Overlay 画波形 |

`DictationPhase` 使用 Rust `#[serde(tag = "phase", rename_all = "snake_case")]` 扁平标签序列化：
- `idle`
- `listening` (`started_at_ms`, `ready`, `locked`, `live_text`, `target_switched`)
- `processing` (`stage`: `finalizing` | `transcribing` | `refining` | `inserting`, `preview`)
- `done` (`text`, `raw_text`, `refined`, `via`: `pasted` | `clipboard_fallback`, `fallback_reason`, `timings`)
- `failed` (`code`: `no_speech` | `permission` | `audio` | `asr` | `inject`, `message`, `recoverable_text`)
- `cancelled`

## 3. 前端调用后端命令（Commands）

| 命令名 | 入参 | 返回值 | 说明 |
| --- | --- | --- | --- |
| `get_dictation_status` | 无 | `DictationStatus` | 窗口初始化时拉取一次当前状态 |
| `trigger_manual_toggle` | 无 | `DictationStatus` | 手动开始/停止（练习沙箱、胶囊按钮用） |
| `cancel_dictation` | 无 | `void` | 取消当前录音或中止尚未进入注入的会话 |
| `retry_paste_last` | 无 | `DictationStatus` | 兜底卡片“重试粘贴”按钮 |
| `copy_text_to_clipboard` | `{ text: string }` | `void` | 兜底卡片一键复制 |
| `get_permissions` | 无 | `PermissionSnapshot` | 查询麦克风、辅助功能、输入监控权限状态 |
| `open_permission_settings` | `{ kind: PermissionKind }` | `void` | 跳转系统对应权限面板 |
| `get_settings` | 无 | `AppSettings` | 读取快捷键、激活模式、引擎与隐私配置（不含明文 API Key） |
| `update_settings` | `{ settings: AppSettings }` | `AppSettings` | 更新配置并即时生效 |
| `set_provider_secret` | `{ provider: string, api_key: string }` | `void` | 写入系统钥匙串，不回传明文 |
| `list_history` | `{ limit?: number, query?: string }` | `HistoryEntry[]` | 分页/检索历史记录 |
| `delete_history_entry` | `{ id: string }` | `void` | 删除单条历史 |
| `list_dictionary` | 无 | `DictionaryEntry[]` | 读取个人专有名词词典 |
| `upsert_dictionary_term` | `{ term: string, enabled?: boolean }` | `DictionaryEntry` | 新增或更新词条 |
| `delete_dictionary_term` | `{ id: string }` | `void` | 删除词条 |
| `list_scene_mappings` | 无 | `AppSceneMapping[]` | 读取应用到润色场景的映射规则 |
| `upsert_scene_mapping` | `{ mapping: AppSceneMapping }` | `AppSceneMapping` | 新增或更新应用场景映射 |
| `hide_overlay` | 无 | `void` | 主动收起结果兜底卡片 |
| `show_main_window` | `{ tab?: string }` | `void` | 从胶囊或托盘唤起主窗口并定位到指定标签页 |
