# AI Token HUD

<div align="center">

[![Release](https://img.shields.io/badge/Release-v0.5.0-0ea5e9?style=flat-square&logo=github)](https://github.com/WuDuKangBaZi/ai-token-hud/releases/tag/v0.5.0)
![Rust](https://img.shields.io/badge/Language-Rust-orange?style=flat-square&logo=rust)
![Platform](https://img.shields.io/badge/Platform-Linux%20Desktop%20%7C%20Windows%2010%2F11-blue?style=flat-square&logo=linux)
![GUI](https://img.shields.io/badge/GUI-eframe%20%2F%20egui-purple?style=flat-square)
![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)

**桌面悬浮的 AI Token 与费用实时监视器 · 多维统计工作台**

一条 38px 高的置顶 HUD 悬浮横条，内置 **Modern Glass（极客暗色玻璃）** 与 **Cyber OSD（硬核遥测监视器）** 双视觉主题。  
实时监控 Claude Code、Codex、Antigravity、GitHub Copilot、Gemini 等 AI 编程工具的输出流速、当天花费、周期累计与缓存命中率。  
基于操作系统原生文件事件驱动刷新（Linux `inotify` / Windows `ReadDirectoryChangesW`），空闲时零轮询、0% CPU 占用与极低磁盘 I/O，内存自动修剪至 ~15–30 MB。

[前往 GitHub Releases 下载 v0.5.0 绿色免安装版](https://github.com/WuDuKangBaZi/ai-token-hud/releases/latest)

</div>

<div align="center">

![HUD Bar](https://cdn.jsdelivr.net/gh/WuDuKangBaZi/ai-token-hud@master/assets/hud-bar.png)

> 上图及下文的金额均为示例数据。
</div>

---

## 核心功能

- **双视觉主题与原生窗口特效**：
  - 随时在 **极客暗色玻璃（Modern Glass）** 与 **硬核遥测监视器（Cyber OSD）** 间切换，采用全自绘矢量图标、跨平台分层字体栈（Linux `Ubuntu / Noto Sans / JetBrains Mono / Noto Sans CJK`；Windows `Segoe UI / Cascadia Mono / 微软雅黑`）与千分位等宽数字。
  - 支持桌面合成器透明圆角（Windows 11 DWM 亚克力 / Linux X11 & Wayland 合成器透明），以及 **鼠标点击穿透模式（`Ctrl+Alt+T`）**，不遮挡底层 IDE 或全屏操作。
- **HUD 实时悬浮横条（全中英文国际化）**：
  - 中文模式下显示 **速率 (`T/s`)**、**当天**、**全部/本周/本月**、**缓存命中 (`%`)**，并在 `速率` 右侧绘制最近请求 Sparkline 实时速率波形图；支持内联可选双币种副金额。
  - 三种展示模式：**按工具**（仅显示当天活跃使用的工具）、**按模型**（仅显示当天实际调用的模型）、**仅金额**（搭配自由开关周期统计）。
  - 支持 `TOTAL` 统计范围切换（**本周 / 本月 / 全部**）及五方位屏幕停靠预设（**左上角 / 居中 / 右上角 / 左下角 / 右下角**）与边缘磁吸（避让任务栏）；切换模式或范围时自动校准位置，底部停靠时面板与右键菜单自动**向上**展开。
- **四合一可固定遥测展开面板**：
  - 默认通过点击右侧展开 / 固定按钮或全局快捷键 `Ctrl+Alt+F` 展开面板（亦可在设置中开启「悬停 HUD 自动展开」），支持拖拽外缘抓手或设置滑块**自定义面板高度（200–720 px）**；展开后横条自动拉伸至与面板同宽，核心指标对称居中并均匀分布分隔线留白。
  - **多周期矩阵**：横向对比各模型在今日、本周、本月、上月、累计五个周期的费用，零磁盘 I/O 增量更新。
  - **今日分布**：展示输入 / 输出 / 缓存读取占比堆叠条、Prompt 缓存省钱总额与工具消耗排行。
  - **实时请求流**：按时间倒序展示单次请求明细，Tokens 拆分为 **输入 / 输出 / 缓存创建 / 缓存命中** 四列，展示 **思考强度**（`low` / `medium` / `high` / `xhigh` / `max`），联动真实生成速率与高额消费标红提醒。
  - **渠道切换**：按已安装工具优先展示各渠道胶囊，点击即可直接切换本地 CLI 配置。
- **本地渠道切换器与共享接口中枢（Shared Keys，直连配置文件，无代理网关）**：
  - **共享接口中枢（Shared Keys）**：按三大基础协议（OpenAI 兼容 / Anthropic / Gemini）统一维护一份 API Key 与 Base URL，支持按工具差异覆盖（模型、端点选项等）、一键同步下发至多个已安装 CLI/Desktop 工具，并支持从既有预设和本机当前配置一键同步合并。
  - 支持 **9 大主流 AI 工具**：**Claude Code**（`~/.claude/settings.json`）、**OpenAI Codex CLI / Desktop**（`~/.codex/config.toml` + `auth.json`）、**Gemini CLI**（`~/.gemini/.env` + `settings.json`）、**OpenCode CLI / Desktop**（`opencode.json` + `auth.json`）、**Qwen Code（通义千问）**（`~/.qwen/settings.json`）、**Kimi Code（月之暗面）**（`~/.kimi-code/config.toml`）、**iFlow CLI（阿里心流）**（`~/.iflow/settings.json`）、**CodeBuddy / WorkBuddy（腾讯）**（`~/.codebuddy/settings.json` + `models.json`）以及 **OpenClaw**（`~/.openclaw/openclaw.json`）。
  - **双信号零子进程安装检测**：自动扫描可执行文件与核心配置文件，**未在本机安装的工具在工作台、Flyout 与系统托盘中自动隐藏**（已有预设无损保留）。
  - 采用字段级无损合并（Codex / Kimi 基于 `toml_edit` 保留所有注释、插件/项目配置节与 ChatGPT OAuth `tokens`，支持在保留 Codex 官方账户登录的同时通过 `experimental_bearer_token` 转发 API）与临时文件原子写入；首次修改自动备份初始配置至 `~/.ai-token-hud/switcher_backups/`，检测到 `127.0.0.1` / `localhost` 本地代理时主动预警。
  - 内置 **DeepSeek / 智谱 GLM / Kimi / MiniMax / 阿里百炼 / 硅基流动** 国产大模型快捷模板，支持**一键只读导入** [CC Switch](https://github.com/farion1231/cc-switch)（`~/.cc-switch/cc-switch.db`）与 [Codex Plus Plus](https://github.com/BigPizzaV3/CodexPlusPlus)（`~/.codex-session-delete/settings.json`）已有渠道、捕获本机当前配置、新增/编辑页**自动拉取渠道模型列表**（兼容 `/v1/models` 与 `/v1beta/models`）、API 连通性测试、合规渠道余额查询与异步延迟测速；新增 DeepSeek Harness（DSH）与 Codex 后台临时子任务/子代理扫描支持。
  - **全入口一键切换**：可在 **工作台「渠道切换」页**、**HUD 展开面板「渠道切换」标签** 以及 **系统托盘右键「快速切换本地渠道」子菜单** 随时切换。
- **GitHub Releases 自动更新与无缝自替换重启**：
  - 支持启动后台自动检查（含 6 小时冷却防限流）与手动检查更新，检测到新版本后在工作台侧边栏/顶部横幅及系统托盘温和提示（支持「立即更新」、「查看说明」、「跳过此版本」）。
  - 点击「立即更新」后后台流式下载安装包、解压并校验平台可执行文件魔数（Windows `MZ` / Linux `\x7fELF`），随后自动清理/回滚保护下替换原程序、释放单实例互斥锁并无缝重启。
- **会话健康监控与实时预警**：
  - **上下文膨胀预警**：基于模型上下文窗口动态评估占用比例（默认 60% 预警 / 80% 高危），自动识别 `/compact` 重置与 1M/2M 窗口升级。
  - **Prompt Cache 断层与 TTL 倒计时**：隔离主链与子代理（`agent-*`），精准归因缓存失效断层；支持 Claude 5m/1h 缓存 TTL 到期倒计时提醒。
  - **高频烧钱 Burst 预警与 HUD 常驻遥测**：结合近期历史基线检测 5 分钟高频烧钱突发波动；HUD 横条支持常驻展示最新活跃会话上下文占比与近期每小时烧钱速率（`$/h`），并在「今日分布」中统计高单价模型与子代理花费占比。
- **预算与异常处理**：
  - 支持 **每日预算** 与 **月度预算**（HUD 底部实时绘制进度条，≥80% 橙色预警，超支标红）及 **单次高额请求标记阈值**；过滤低于 100ms 与异常毛刺耗时，超过 60 秒无请求指示灯自动置灰。
- **模型单价、在线目录同步与双币种汇率**：
  - 内置 2026 主流大模型官方单价表（Claude、OpenAI/Codex、Gemini、DeepSeek、Qwen、GLM、EXAONE、Grok、MiniMax 等），支持一键同步 `models.dev` 与 OpenRouter 在线定价目录。
  - 支持行内修改或手动新增自定义模型，变更后**纯内存回溯重算历史缓存与所有报表**；支持 USD / CNY 实时汇率同步与开机自动更新。
- **原生与 CC Switch 双引擎驱动**：
  - 自动探测系统环境，支持智能切换或手动强制 **CC Switch SQLite** / **原生会话日志扫描**，底层采用嵌入式 **SQLite WAL 增量缓存库（`native_cache.db`）** 持久化游标、多日汇总、会话日明细与今日快照，跨零点与重启零数据丢失（旧版 `native_*.json` 首次启动自动无损迁移为 `.bak`），并支持工作台与右键菜单一键触发**后台非阻塞「全量重新扫描」**。
  - **极低磁盘 I/O**：`ReadDirectoryChangesW` 活跃期间零空闲目录轮询；原生缓存基于脏键追踪与 10 秒合并节流落盘，仅对发生变更的游标与归档行执行 O(1) SQLite 点写（彻底消除大 JSON 整包写放大），退出、最小化至托盘及跨零点自动立即刷盘并执行被动 WAL checkpoint。

---

## 界面示意

### 多周期明细面板

<div align="center">

![多周期明细面板](https://cdn.jsdelivr.net/gh/WuDuKangBaZi/ai-token-hud@master/assets/detail-panel.jpg)

</div>

### 独立统计与设置工作台

双击横条、点击 `📅` / 滑块图标或右键托盘打开，共 **8 个选项卡**（支持 `--settings <序号>` 直达）：

| 序号 | 选项卡 | 核心功能 |
| :--- | :--- | :--- |
| 0 | **日历与趋势** | 月历热力图、每日柱状趋势图、8 档预设时间范围 + 日历自选起止日期、可排序自适应模型明细表、**一键复制 TSV 与 UTF-8 BOM CSV 账单导出** |
| 1 | **消耗全景下钻透视** | **工具 / 模型双视角下钻透视**、顶部费用份额彩带、日历同款 8 档时间筛选 + 「同步日历自定义」筛选 |
| 5 | **项目与会话消耗排行榜** | 按项目/按会话排行、关键词过滤，精确关联 Antigravity / Copilot / Codex / Claude Code 的代码仓库路径与会话标题 |
| 2 | **模型单价与汇率** | USD/CNY 汇率在线同步、在线模型目录同步（`models.dev` / OpenRouter）、筛选/行内修改/手动新增自定义模型 |
| 3 | **外观与悬浮窗** | Modern Glass / Cyber OSD 预览切换、展示模式、`TOTAL` 范围、停靠位置、展开面板高度、DWM 模糊、点击穿透、全局快捷键、预算与会话健康预警阈值、开机自启动 |
| 4 | **数据源与工具** | 采集驱动策略（智能自适应 / 强制 CC Switch / 强制原生扫描）、内核监听路径状态、已安装工具探测与显隐开关 |
| 6 | **渠道切换** | **共享接口中枢（Shared Keys）一键多工具下发与自动合并**；自动检测已安装的 9 大国内外 CLI / Desktop 工具（隐藏未安装项），一键切换配置、导入 CC Switch / Codex++、国产模型快捷模板、自动获取模型、API 连通性测试、余额查询与延迟测速 |
| 7 | **省钱与效率诊断** | 基于历史记录的 **What-If 模型替换降本模拟器** 与效率诊断分析 |

---

## 数据来源

统计支持两种驱动模式（默认自适应优先 CC Switch，未安装或强制原生时启用本地会话日志增量解析）：

| 数据源 | 读取位置 | 说明 |
| :--- | :--- | :--- |
| [CC Switch](https://github.com/farion1231/cc-switch) | `~/.cc-switch/cc-switch.db` | 只读 URI 打开，联合查询 `proxy_request_logs` 与 `usage_daily_rollups` |
| Claude Code | `~/.claude/projects/<dir>/*.jsonl` 与 `subagents/*.jsonl` | 增量游标解析 + 按 `message.id` 去重 + 同目录真实工作区路径（保留连字符） |
| Google Antigravity | `~/.gemini/antigravity/brain/`、`conversation_summaries.db`（含 `-cli`） | 增量扫描 `PLANNER_RESPONSE`，通过摘要库 + 父子链继承关联项目名与会话标题 |
| OpenAI Codex | `~/.codex/sessions/YYYY/MM/DD/*.jsonl` 及 `.jsonl.zst` | 增量读取与 `.zst` 解压索引、UUID 提取、`last_session_id` 游标续传 |
| GitHub Copilot CLI | `~/.copilot/session-state/<uuid>/events.jsonl` 与 `workspace.yaml` | 增量解析 `session.usage_record`，解析仓库/目录路径与会话标题 |

> `~` 即 `$HOME`（Windows 为 `%USERPROFILE%`）。原生模式会自动在 `~/.ai-token-hud/` 归档历史日数据与今日缓存。

---

## 隐私与安全

- 所有统计扫描器的工具日志与 SQLite 数据库均以**只读方式**打开，绝不被动篡改第三方会话目录；仅当用户在「渠道切换」中显式点击切换时，才以原子合并方式写入对应 CLI 的本地配置文件（并在首次修改前自动备份原配置）。
- 全部使用统计、渠道预设与自定义配置仅保存在本机 `~/.ai-token-hud/`（Linux 下敏感文件自动限制为 `0600` 权限），不上传任何遥测数据或代码内容。
- 仅有的**可选 / 按需联网请求**（统计同步项均可在设置中关闭）：
  1. 汇率获取：Linux 使用纯 Rust `ureq` + `rustls`（Windows 使用 WinHTTP API），不拉起任何外部命令行进程，访问 `open.er-api.com` / `api.exchangerate-api.com`。
  2. 在线模型定价同步：同样通过 `ureq` + `rustls`（Windows 为 WinHTTP）访问 `models.dev` / `openrouter.ai` 获取公开模型目录单价。
  3. 渠道测试与模型拉取：仅在用户手动点击「测速」或「获取模型」时，向用户配置的渠道地址发起单次 HTTP/HTTPS `GET` 请求。

### 代码签名与构建透明性

- 本仓库通过 GitHub Actions（[`.github/workflows/ci.yml`](.github/workflows/ci.yml) 与 [`.github/workflows/release.yml`](.github/workflows/release.yml)）在干净的托管构建环境中自动编译发布 Windows 与 Linux 二进制包，并附带 `SHA256SUMS.txt` 校验文件与构建来源证明（Build Provenance）。
- Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)。Windows 签名发行版的受信任发布者将显示为 **SignPath Foundation**，完整签名策略与隐私说明请参见 [`CODE_SIGNING_POLICY.md`](CODE_SIGNING_POLICY.md)。

---

## 编译与运行

### Linux 桌面版 (Ubuntu 22.04 / 24.04+ · X11 / Wayland)

环境要求：Rust 1.85+（Edition 2024）、基础 C 工具链（`build-essential`、`pkg-config`）。托盘采用纯 Rust `ksni`（StatusNotifierItem D-Bus），网络采用纯 Rust `ureq + rustls`，**无需安装 GTK3、libappindicator 或 OpenSSL 开发头**。

```bash
# 仅需基础编译工具与系统运行时库 (Ubuntu / Debian)
sudo apt update && sudo apt install -y build-essential pkg-config

git clone https://github.com/WuDuKangBaZi/ai-token-hud.git
cd ai-token-hud
cargo test
cargo build --release
```

快速启动或安装至用户桌面菜单 (`~/.local/bin/ai-token-hud` 与 `~/.local/share/applications/ai-token-hud.desktop`)：

```bash
./start-linux.sh
# 或安装到系统应用菜单：
bash scripts/install-linux.sh
```

> **X11 与 Wayland 说明**：
> - **置顶与屏幕停靠**：Ubuntu / GNOME Wayland 桌面默认会忽略客户端的置顶和全局坐标请求，因此程序在检测到 `DISPLAY` 可用时会自动走 X11/XWayland 通道，并在窗口映射后通过 EWMH（`_NET_WM_STATE_ABOVE` / `_NET_WM_STATE_STICKY` / `_NET_WM_STATE_SKIP_TASKBAR`）确保始终置顶悬浮（如需强制纯 Wayland 后端可设置环境变量 `AI_TOKEN_HUD_WAYLAND=1`）。
> - **系统托盘**：使用 Freedesktop StatusNotifierItem (`ksni`)，KDE Plasma 与 XFCE 原生支持；Ubuntu GNOME 桌面默认自带 Ubuntu AppIndicators 扩展（若精简环境未启用，请开启 `gnome-shell-extension-appindicator`）。
> - **全局快捷键**：X11 会话原生监听 `Ctrl+Alt+H / T / F`；Wayland 会话下出于桌面安全隔离限制，可在「系统设置 → 键盘快捷键」中绑定以下命令行 IPC 动作（零延迟控制已运行实例）：
>   - `ai-token-hud --toggle`（显隐 HUD）
>   - `ai-token-hud --click-through`（切换鼠标穿透）
>   - `ai-token-hud --flyout`（展开/固定遥测面板）
>   - `ai-token-hud --settings 0`（打开工作台指定页签）
> - **开机自启动**：在设置开启后写入 `~/.config/autostart/ai-token-hud.desktop`，移动可执行文件后自动校正 `Exec` 路径。

### Windows 版 (兼容保留)

环境要求：Windows 10 / 11 (x64) + Rust 1.85+（MSVC 工具链，Edition 2024）。

```bash
cargo test
cargo build --release
target/release/ai-token-hud.exe --settings 0
```

### 本地配置文件与缓存

| 文件 | 位置 | 内容 |
| :--- | :--- | :--- |
| `config.json` | `~/.ai-token-hud/` | 主题、停靠位置、面板高度、`TOTAL` 范围、汇率、自定义单价、驱动与工具开关 |
| `providers.json` | `~/.ai-token-hud/` | 本地渠道切换器预设列表与当前各工具激活渠道 ID |
| `switcher_backups/` | `~/.ai-token-hud/` | 首次切换渠道前自动保留的各 CLI 初始配置文件备份（`.initial.bak`） |
| `history_cache.json` | `~/.ai-token-hud/` | T-1 历史统计加速缓存（采用 `.tmp` + rename 原子写入） |
| `native_cache.db` | `~/.ai-token-hud/` | 嵌入式 SQLite WAL 增量缓存库（存储文件游标、多日汇总、会话日明细与今日快照；旧版 `native_*.json` 首次启动自动迁移为 `.bak`） |
| `pricing_catalog.json` | `~/.ai-token-hud/` | 本地缓存的在线模型定价目录 |

删除以上文件即可恢复出厂初始状态。开启「开机自动启动」在 Linux 写入 `~/.config/autostart/ai-token-hud.desktop`（Windows 写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\AiTokenHud`），卸载前在设置关闭该开关即可清理。

---

## 操作与快捷键速查

| 操作 / 快捷键 | 效果 |
| :--- | :--- |
| `Ctrl+Alt+H` | 全局显示 / 隐藏 HUD 悬浮条 |
| `Ctrl+Alt+T` | 全局开启 / 关闭鼠标点击穿透模式 |
| `Ctrl+Alt+F` | 全局展开 / 固定遥测面板 |
| 左键拖拽横条 / 抓手 | 自由移动停靠位置，静止后自动磁吸与记忆 |
| 双击横条 / 点击设置图标 | 打开或关闭统计与设置工作台 |
| 拖拽展开面板上/下外缘把手 | 实时调整展开面板高度（`200–720 px`） |
| 右键横条 | 快捷菜单：模式、币种、语言、主题、累计范围（周/月/全）、五方位停靠、穿透、工作台、本地渠道切换入口、退出 |
| 右键系统托盘图标 | 显隐横条、**快速切换本地渠道**、取消穿透、切换主题、复位位置、打开设置、退出 |
| 日历中依次点击两个日期 | 自选日历与趋势统计区间 |

---

## 代码结构

```text
build.rs                 # 编译期生成多尺寸应用图标、UAC Manifest 与 PE VERSIONINFO 元数据
src/
├── main.rs            # 单实例互斥、无边框透明窗口初始化、按停靠预设定位、分层字体加载
├── app.rs             # 应用主状态、事件唤醒循环、窗口尺寸与位置自适应、单测冒烟套件
├── app_async.rs       # 异步任务派发与结果回收（全量重扫、在线目录/汇率同步、测速、更新）
├── app_switcher.rs    # 渠道切换器与共享接口中枢（Shared Keys）状态编排与批量部署
├── collector.rs       # 采集调度（CC Switch / 原生模式）与严格按时间序的实时速率追踪
├── config.rs          # 配置持久化、模型单价表与别名解析、有效成本与缓存节省计算、汇率同步
├── http_client.rs     # 跨平台 HTTPS 客户端（Linux ureq + rustls / Windows 原生 WinHTTP、自定义头与延迟测速）
├── pricing_catalog.rs # models.dev / OpenRouter 在线定价目录异步拉取、合并与本地缓存
├── updater.rs         # GitHub Releases 自动检查更新、流式下载、魔数校验与自替换重启
├── detector.rs        # 本机已安装 AI 编程工具探测
├── switcher/          # 本地配置文件直连渠道切换引擎（无损合并、原子写入与首次自动备份）
│   ├── mod.rs         # SwitchTool(9 工具) / ProviderStore / 双信号零子进程安装检测
│   ├── hub.rs         # 共享接口中枢（ApiKeyEndpoint / 三大协议映射 / 按工具差异覆盖与合并）
│   ├── presets.rs     # DeepSeek / 智谱 GLM / Kimi / MiniMax / 阿里百炼 / 硅基流动快捷模板
│   ├── claude.rs      # Claude Code (~/.claude/settings.json) 适配器
│   ├── codex.rs       # OpenAI Codex CLI / Desktop (~/.codex/config.toml & auth.json) 适配器
│   ├── gemini.rs      # Gemini CLI (~/.gemini/.env & settings.json，隔离 Antigravity) 适配器
│   ├── opencode.rs    # OpenCode CLI / Desktop (opencode.json / jsonc & auth.json) 适配器
│   ├── qwen.rs        # Qwen Code (~/.qwen/settings.json) 适配器
│   ├── kimi.rs        # Kimi Code (~/.kimi-code/config.toml) 适配器
│   ├── iflow.rs       # iFlow CLI (~/.iflow/settings.json) 适配器
│   ├── codebuddy.rs   # CodeBuddy / WorkBuddy (~/.codebuddy/settings.json & models.json) 适配器
│   ├── openclaw.rs    # OpenClaw (~/.openclaw/openclaw.json) 适配器
│   ├── importers.rs   # CC Switch (cc-switch.db) 与 Codex Plus Plus (settings.json) 只读导入器
│   └── models.rs      # 渠道可用模型列表拉取 (/v1/models, /v4/models, /v1beta/models) 与响应解析
├── history_cache.rs   # T-1 历史累计加速缓存与单价变更内存重算
├── cache_db.rs        # 嵌入式 SQLite WAL 增量缓存库（O(1) 脏键点写、事务原子性与旧 JSON 自动迁移）
├── native_scanner.rs  # Claude(+subagents) / Antigravity / Codex(.zst) / Copilot 增量解析与归档
├── project_stats.rs   # 跨工具项目路径、Antigravity 摘要 DB 与会话标题索引、项目排行榜引擎
├── range_stats.rs     # 日历热力、多周期区间摘要与消耗全景下钻（RangeBreakdown）引擎、CSV/TSV 导出
├── session_health.rs  # 会话健康引擎（上下文膨胀、Cache 断层归因与 TTL 倒计时、Burst 烧钱预警）
├── stats.rs           # 今日按工具/按模型切片、PeriodBaseCache 多周期模型矩阵聚合
├── theme.rs           # Modern Glass & Cyber OSD 视觉令牌与高光/准星表面装饰
├── i18n.rs            # 简体中文 / English 国际化字典与时间相对格式
├── tray.rs            # 跨平台系统托盘（Linux KSNI D-Bus / Windows 托盘）、动态悬停汇总与渠道切换子菜单
├── hotkeys.rs         # 全局热键后台监听（Linux X11 grab_key / Windows RegisterHotKey）
├── watcher.rs         # 基于原生文件事件（Linux inotify / Windows ReadDirectoryChangesW）的多目录监听
├── win_fx.rs          # 跨平台单实例锁与 Unix IPC、屏幕工作区几何、边缘磁吸与穿透控制
├── autostart.rs       # 跨平台开机自启动（Linux XDG Autostart / Windows HKCU Run）与路径自愈
└── ui/
    ├── mod.rs           # 通用表格单元格、胶囊标签、切换开关、Sparkline 波形绘图组件
    ├── hud_bar.rs       # 紧凑/多模式 HUD 横条排版与预算进度条渲染
    ├── flyout.rs        # 可固定/可调高四合一遥测弹出面板（多周期矩阵 / 今日分布 / 实时请求流 / 渠道切换）
    ├── context_menu.rs  # HUD 右键上下文快捷菜单
    ├── analytics.rs     # 工作台：日历与趋势页、消耗全景下钻页、项目与会话排行页
    ├── pricing_page.rs  # 工作台：汇率与模型定价目录行内编辑/新增页
    ├── switcher_hub.rs  # 工作台：共享接口中枢（Shared Keys）卡片、差异覆盖配置与多工具一键部署
    ├── switcher_page.rs # 工作台：本地渠道管理、CC Switch / Codex++ 导入、自动获取模型与延迟测速页
    └── studio.rs        # 工作台框架、侧边栏导航、外观与驱动设置页
```

---

## 致谢

感谢开源项目 [CC Switch](https://github.com/farion1231/cc-switch)。本项目支持直接只读读取其数据库中的请求日志与每日归档表，并在此基础上补充了全量原生扫描与双视图工作台。

## 许可证

[MIT License](LICENSE)。欢迎提交 Issue 与 Pull Request。
