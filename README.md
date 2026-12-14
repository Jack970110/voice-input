<p align="center">
  <img src="apps/desktop/src-tauri/icons/icon.png" alt="VoiceInput Logo" width="96" height="96" />
</p>

<h1 align="center">VoiceInput</h1>

<p align="center">
  <strong>系统级跨平台桌面语音输入工具（macOS / Windows）</strong><br />
  在任意桌面应用中按下全局快捷键，实时听写、忠实还原并自然插入当前光标位置。
</p>

---

## 产品介绍视频

- [观看 VoiceInput 产品介绍视频 (VoiceInput-Promo.mp4)](/Users/wangjianping/work/Manus/exports/export_7b996796d6f5/VoiceInput-Promo.mp4)

> 本地视频路径：`/Users/wangjianping/work/Manus/exports/export_7b996796d6f5/VoiceInput-Promo.mp4`

---

## 产品定位

VoiceInput 是一款**体验优先、跨应用无缝衔接**的桌面端系统级语音输入产品，基于 **Tauri v2（Rust 原生核心 + 双 WebView 轻量化前端）** 构建，覆盖 **macOS 12+（Apple Silicon / Intel）** 与 **Windows 10/11**。

与传统需要切窗口、复制粘贴或只服务单一编辑器的语音转写工具不同，VoiceInput 的核心目标是：

1. **随叫随用，零焦点打断**：在聊天软件、文档编辑器、邮件、IDE、浏览器甚至终端中，按下全局单键即可开始说话；悬浮胶囊自动跟随当前操作屏幕（含外接扩展屏），不抢占键盘焦点。
2. **字字忠实，可选书面整理**：默认严格保留说话人原词原意，不随意改写或概括；需要书面表达时，可开启轻量级标点补全与口癖清理。
3. **离线低延迟与云端高弹性兼得**：内置跨平台 `sherpa-onnx` 本地离线流式模型实现毫秒级实时出字，同时支持接入 OpenRouter 云端多模态识别与轻纠错。

---

## 核心功能

### 1. 全局快捷键与融合激活体验
- 支持 `右 Option / 右 Alt`、`右 Command`、`左 Option` 等常用单键热键（可在设置中切换）。
- **按住 / 轻按自动融合（Hold-or-Toggle）**：长按说话松手即上屏，短按锁定进入持续听写、再次按下结束，任意时刻按 `Esc` 立即取消；按住热键期间组合其他按键自动防误触取消。

### 2. 三种工作模式一键切换
- **纯本地极速直出（离线流式）**：基于本机 `sherpa-onnx` 流式 Paraformer 中英双语模型，说话过程中每 60ms 实时刷新字幕，松手后几十毫秒内直接上屏；模型一键下载后持久保存在系统应用数据目录，重启应用无需重复下载。
- **本地实时识别 + OpenRouter 轻纠错**：说话时享受本地实时字幕，松手后调用 OpenRouter 文本模型仅做标点补全、去口癖与轻度书面化整理。
- **OpenRouter 云端识别**：支持自定义 OpenRouter 接口地址，自动拉取当前账号可用（且通过 Guardrails 策略过滤）的语音与文本模型。

### 3. 个人词典与零延迟本地纠偏
- 支持添加专有名词、人名、产品名与英文术语。
- 内置纯本地拼音精确/近音模糊匹配与英文大小写纠正引擎，在所有三种模式（含纯本地离线直出）下均能对实时字幕和最终文本生效。

### 4. 跨应用事务级文本插入与多屏适配
- **无损剪贴板事务**：自动备份原有剪贴板多格式内容、标记瞬态写入并模拟系统粘贴，粘贴完成后自动恢复原剪贴板，不污染剪贴板历史。
- **外接扩展屏深度适配**：三层跨屏无障碍焦点探测（支持 macOS 独立空间及 Electron / Chromium / WebView 懒加载无障碍树），悬浮胶囊自动定位到当前活动窗口或鼠标所在屏幕。
- **无聚焦输入框友好兜底**：当焦点在桌面或非输入区域时，自动保留文本至剪贴板并弹出可操作卡片，支持一键复制或点击目标输入框后「粘贴到当前输入框」。

### 5. 场景路由、历史记录与系统集成
- **按应用区分场景**：可为即时通讯、邮件、文档笔记、研发代码、终端等应用配置不同润色策略。
- **本地历史与检索**：所有听写记录、耗时与交付状态存储在本地 SQLite 数据库，支持关键词检索与一键复用。
- **原生常驻交互**：主窗口关闭后最小化至顶部菜单栏 / 系统托盘，可通过菜单栏图标、托盘菜单或 macOS 程序坞（Dock）随时呼出；支持按 `Cmd+Option+I`（Windows `Ctrl+Shift+I`）打开原生开发者工具控制台排查运行日志。

---

## 安装与打包

### macOS（Apple Silicon）
构建完成后会生成以下安装包产物：
- 拖拽安装包：`target/release/bundle/dmg/VoiceInput_0.1.0_aarch64.dmg`
- 独立应用包：`target/release/bundle/macos/VoiceInput.app`

> 首次打开后，请在「系统设置 → 隐私与安全性」中依次授权 **麦克风**、**辅助功能** 与 **输入监控**，授权完成后即可在任意应用中按下热键使用。

### 从源码打包安装包

```bash
# 安装前端依赖
pnpm install

# 构建当前平台的正式安装包（macOS 生成 .app/.dmg；Windows 生成 .msi/.exe）
pnpm build:desktop
```

---

## 工程架构

```text
voice-input/
├── docs/ipc-contract.md          # 前后端 IPC 契约文档
├── apps/desktop/
│   ├── src/                      # React + TypeScript 双入口前端（主设置页 + 悬浮胶囊）
│   └── src-tauri/                # Tauri v2 原生壳层：双窗口、托盘、热键调度、命令与事件桥接
└── crates/
    ├── core/                     # 纯领域核心：激活机、听写状态机、个人词典本地纠偏、场景路由
    ├── audio/                    # 音频采集管线：cpal 采音、16kHz 重采样、RMS 电平与备份环
    ├── asr/                      # 语音识别：本地 sherpa-onnx 流式模型、OpenRouter 与云端兜底
    ├── refine/                   # 文本轻纠错与确定性格式清洗
    ├── platform/                 # macOS / Windows 全局热键、跨屏焦点探测、非激活悬浮窗与事务粘贴
    └── storage/                  # SQLite 持久化（历史/词典/场景/替换规则）与本机安全密钥存储
```

## 本地开发命令

```bash
pnpm dev:desktop    # 启动完整 Tauri v2 桌面端开发模式（端口 14210）
pnpm dev:ui         # 仅启动前端 Vite 独立预览（自动启用 MockBridge）
pnpm build:ui       # 仅校验 TypeScript 与打包前端资源
pnpm rust:test      # 运行 Rust Workspace 全部单元测试
```
