(function () {
  "use strict";

  var REPO_API = "https://api.github.com/repos/WuDuKangBaZi/ai-token-hud/releases/latest";
  var CACHE_KEY = "ai_token_hud_latest_release_v1";
  var CACHE_TTL_MS = 10 * 60 * 1000;
  var THEME_KEY = "ai_token_hud_site_theme";
  var LANG_KEY = "ai_token_hud_site_lang";
  var EXCHANGE_RATE = 7.24;

  var I18N = {
    zh: {
      skip: "跳到主要内容",
      nav_features: "核心能力",
      nav_switcher: "渠道切换",
      nav_install: "下载安装",
      nav_sources: "数据源与快捷键",
      nav_security: "隐私与签名",
      eyebrow: "Rust 原生桌面 HUD · 0% 空闲轮询 · MIT 开源",
      hero_title: "桌面悬浮的 AI Token 与费用实时监视器",
      hero_lead: "一条 38px 置顶悬浮横条，内置 Modern Glass 与 Cyber OSD 双视觉主题。实时监控 Claude Code、Codex、Antigravity、GitHub Copilot 与 Gemini 的输出速率、上下文健康、缓存倒计时、当天花费与共享接口渠道切换。",
      cta_win: "下载 Windows (x64)",
      cta_lin: "下载 Linux (x64)",
      cta_gh: "查看 GitHub",
      sim_label: "实时 HUD 横条交互预览（点击右侧可切换 Glass / Cyber 主题与币种）",
      sim_rate_k: "速率",
      sim_today_k: "当天",
      sim_total_k: "本月",
      sim_cache_k: "缓存命中",
      shot1_title: "实机 HUD 悬浮横条",
      shot1_hint: "点击放大",
      shot2_title: "四合一可固定遥测面板",
      shot2_hint: "点击放大 · 支持拖拽高度",
      m1_label: "超紧凑置顶悬浮横条，避让任务栏与磁吸停靠",
      m2_label: "基于 inotify / ReadDirectoryChangesW，空闲 0% CPU",
      m3_label: "内存自动修剪 + SQLite WAL 增量点写防放大",
      m4_label: "直连配置文件的本地渠道切换器，零代理网关",
      feat_kicker: "CORE CAPABILITIES",
      feat_title: "为重度 AI 编程工作流打造的双视图工作台",
      feat_sub: "从桌面常驻 38px 极简遥测到 7 页签深度账单透视，兼顾零打扰与高精度统计。",
      f1_t: "双视觉主题与原生桌面特效",
      f1_d: "随时在 Modern Glass（暗色玻璃）与 Cyber OSD（赛博准星遥测）间切换，支持 Windows 11 DWM 亚克力、Linux X11/Wayland 透明与全局点击穿透。",
      f2_t: "四合一可固定遥测面板",
      f2_d: "一键展开多周期模型矩阵、今日分布（含上下文占比、每小时烧钱速率与高价模型/子代理分布）、按时间序的实时请求流（含推理思考强度与健康标签）与快速渠道胶囊。",
      f3_t: "SQLite WAL 增量缓存与极低 I/O",
      f3_d: "底层采用嵌入式 SQLite WAL 持久化文件游标与每日汇总，结合脏键追踪与 10 秒合并落盘，跨零点与重启零丢失。",
      f4_t: "7 页签统计与账单工作台",
      f4_d: "包含月历热力图、消耗全景下钻透视、项目与会话排行、模型单价与汇率同步、外观停靠与预算阈值设置，并支持 CSV/TSV 账单导出。",
      f5_t: "2026 定价库、预算与会话健康预警",
      f5_d: "内置模型单价并支持同步 models.dev / OpenRouter，支持每日/月度预算与双币种；实时监控上下文膨胀（60%/80%）、Cache 断层归因与 TTL 倒计时、以及 5 分钟 Burst 烧钱预警。",
      f6_t: "GitHub Releases 无缝自动更新",
      f6_d: "支持后台定时检查与手动检查，下载后校验可执行文件头魔数（PE MZ / ELF），在回滚保护下自动替换并释放互斥锁无缝重启。",
      sw_kicker: "LOCAL PROVIDER SWITCHER",
      sw_title: "9 大主流 AI 工具直连渠道切换，无本地代理",
      sw_sub: "双信号零子进程扫描本机已安装工具，采用字段级无损合并（toml_edit 保留注释与 OAuth Token）及原子写入，并在首次修改前自动备份至 ~/.ai-token-hud/switcher_backups/。",
      sw_installed: "直连配置",
      sw_banner: "新增共享接口中枢（Shared Keys）：一次配置 API Key 按 OpenAI / Anthropic / Gemini 协议与差异覆盖一键下发多工具，支持从本机配置自动合并与快捷模板/CC Switch 导入。",
      inst_kicker: "GETTING STARTED",
      inst_title: "绿色免安装 · 开箱即用或源码编译",
      inst_sub: "同时支持 Windows 10/11 (x64) 与 Linux Desktop (Ubuntu 22.04/24.04+ · X11 / XWayland / Wayland)。",
      tab_win: "Windows (x64)",
      tab_lin: "Linux Desktop (x64)",
      copy_btn: "复制命令",
      copied_btn: "已复制",
      win_code_title: "从发布包启动或使用 Rust 工具链源码构建",
      win_notes_title: "Windows 运行说明",
      win_n1: "无需安装器：解压 ai-token-hud-v*-windows-x64.zip 即可运行 ai-token-hud.exe。",
      win_n2: "源码构建需 Rust 1.85+ (MSVC) 与 Windows SDK rc.exe（build.rs 自动嵌入图标、UAC Manifest 与 PE VERSIONINFO）。",
      win_n3: "可在工作台开启开机自启动（写入 HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\AiTokenHud）。",
      lin_code_title: "一键解压安装或源码编译（支持 Ubuntu 22.04+ / Debian）",
      lin_notes_title: "Linux 桌面与 Wayland 说明",
      lin_n1: "仅需基础 C 工具链（build-essential、pkg-config）及窗口库；系统托盘采用纯 Rust KSNI D-Bus，无需 GTK3/OpenSSL 开发头。",
      lin_n2: "GNOME/Ubuntu 下检测到 DISPLAY 时默认走 X11/XWayland + EWMH 确保稳定置顶（设 AI_TOKEN_HUD_WAYLAND=1 可强制纯 Wayland）。",
      lin_n3: "Wayland 下可在系统快捷键绑定 --toggle / --click-through / --flyout / --settings 0 实现零延迟 IPC 控制。",
      src_kicker: "TELEMETRY & CONTROLS",
      src_title: "支持的数据源与全局快捷键",
      src_sub: "所有会话日志与第三方 SQLite 数据库均以只读方式增量解析，绝不被动改动历史记录。",
      tbl_src_title: "本地会话日志与数据库数据源",
      tbl_src_cap: "ai-token-hud 支持读取的本地数据源路径与解析方式",
      tbl_src_c1: "数据源",
      tbl_src_c2: "读取路径",
      tbl_src_c3: "解析与归因方式",
      src_cc_desc: "只读 URI 打开，联合查询 proxy_request_logs 与 usage_daily_rollups",
      src_cl_desc: "增量游标 + 按 message.id 去重 + 工作区路径保留连字符归因",
      src_ag_desc: "增量扫描 PLANNER_RESPONSE，结合摘要库与父子链继承关联项目与会话标题",
      src_cx_desc: "增量读取与 .zst 解压索引、UUID 提取与 last_session_id 游标续传",
      src_cp_desc: "增量解析 session.usage_record 与 workspace.yaml，提取仓库与标题",
      tbl_hk_title: "全局快捷键与常用交互",
      tbl_hk_cap: "ai-token-hud 默认全局快捷键与窗口交互操作列表",
      tbl_hk_c1: "操作 / 快捷键",
      tbl_hk_c2: "适用范围",
      tbl_hk_c3: "效果说明",
      hk_all: "Windows / Linux X11",
      hk_ui: "悬浮横条 / 面板",
      hk_tray: "系统托盘",
      hk_h_desc: "全局显示或隐藏 38px HUD 悬浮横条（Wayland 可用 --toggle）",
      hk_t_desc: "开启或关闭鼠标点击穿透模式（Wayland 可用 --click-through）",
      hk_f_desc: "展开或固定四合一遥测面板（Wayland 可用 --flyout）",
      hk_drag_k: "左键拖拽横条 / 外缘把手",
      hk_drag_desc: "自由移动停靠位置与磁吸，并支持拖拽实时调节面板高度（200–720 px）",
      hk_dbl_k: "双击横条 / 右键托盘",
      hk_dbl_desc: "打开 7 页签工作台，或在系统托盘子菜单快速切换本地渠道与主题",
      sec_kicker: "PRIVACY & SIGNPATH",
      sec_title: "隐私承诺、构建透明性与 SignPath 代码签名",
      sec_sub: "开源透明可审计：所有 Release 二进制均由 GitHub Actions 公开环境直接从本仓库源码构建。",
      sec_p_title: "零遥测隐私保障",
      sec_p1: "零统计埋点、零广告标识、零后台崩溃上报；所有数据与配置仅保存在本机 ~/.ai-token-hud/。",
      sec_p2: "Linux 下自动限制含凭证配置文件为 0600 权限；修改第三方 CLI 配置前自动备份原始文件。",
      sec_p3: "仅有的可选 HTTPS 联网请求（全部可关闭或按需触发）：open.er-api.com 汇率、models.dev/openrouter.ai 公开单价、api.github.com 版本检查及用户自行配置的测速接口。",
      sec_s_title: "GitHub Actions 构建与 SignPath 签名",
      sec_s1: "每次发版通过 GitHub Actions 托管构建器编译 Windows 与 Linux 产物，并生成 SHA256SUMS.txt 与 Build Provenance 来源证明。",
      sec_s2: "Free code signing provided by SignPath.io, certificate by SignPath Foundation。签署后的 Windows 发行版受信任发布者将显示为 SignPath Foundation。",
      sec_s3: "完整的签名范围、角色治理与隐私合规声明请参阅仓库根目录 CODE_SIGNING_POLICY.md。",
      sec_btn_policy: "阅读签名策略 (CODE_SIGNING_POLICY.md)",
      sec_btn_releases: "查看全部 Releases 与校验和",
      footer_note: "MIT 协议开源项目 · Free code signing provided by SignPath.io, certificate by SignPath Foundation.",
      footer_policy: "签名与隐私策略",
      footer_releases: "Releases 下载",
      footer_issues: "问题反馈",
      close_btn: "关闭 (Esc)"
    },
    en: {
      skip: "Skip to main content",
      nav_features: "Features",
      nav_switcher: "Switcher",
      nav_install: "Install",
      nav_sources: "Sources & Keys",
      nav_security: "Privacy & Signing",
      eyebrow: "Rust Native Desktop HUD · 0% Idle Polling · MIT Open Source",
      hero_title: "Always-on-Top AI Token & Cost Telemetry HUD",
      hero_lead: "A sleek 38px desktop overlay with Modern Glass and Cyber OSD dual themes. Monitor live speed, session health, cache TTL countdowns, daily spend, and switch shared-key AI CLI providers in real time across Claude Code, Codex, Antigravity, Copilot, and Gemini.",
      cta_win: "Download Windows (x64)",
      cta_lin: "Download Linux (x64)",
      cta_gh: "View on GitHub",
      sim_label: "Interactive 38px HUD Simulator (toggle Glass / Cyber theme & currency)",
      sim_rate_k: "RATE",
      sim_today_k: "TODAY",
      sim_total_k: "MONTH",
      sim_cache_k: "CACHE",
      shot1_title: "Live 38px Floating HUD Bar",
      shot1_hint: "Click to zoom",
      shot2_title: "4-in-1 Pinnable Telemetry Flyout",
      shot2_hint: "Click to zoom · Resizable height",
      m1_label: "Ultra-compact top-most bar with edge snapping & taskbar avoidance",
      m2_label: "OS-native inotify / ReadDirectoryChangesW with 0% idle CPU",
      m3_label: "Auto-trimmed RAM + SQLite WAL O(1) dirty-key writes",
      m4_label: "Direct config provider switcher with zero proxy gateway",
      feat_kicker: "CORE CAPABILITIES",
      feat_title: "Built for High-Intensity AI Coding Workflows",
      feat_sub: "From an unobtrusive 38px floating bar to a 7-tab analytics & billing studio.",
      f1_t: "Dual Visual Themes & Native Effects",
      f1_d: "Switch between Modern Glass and Cyber OSD anytime. Supports Windows 11 DWM acrylic, Linux X11/Wayland compositor transparency, and global click-through mode.",
      f2_t: "4-in-1 Pinnable Telemetry Flyout",
      f2_d: "Expand multi-period cost matrix, today's distribution (context usage, burn rate $/h, expensive/subagent share), chronological live request stream with reasoning effort & health tags, and provider pills.",
      f3_t: "SQLite WAL Cache & Minimal Disk I/O",
      f3_d: "Embedded SQLite WAL incremental cache persists file cursors and daily rollups with dirty-key coalescing—surviving midnight rollovers and restarts with zero loss.",
      f4_t: "7-Tab Analytics & Settings Studio",
      f4_d: "Monthly heatmap calendar, tool/model drilldown breakdown, project & session cost leaderboards, model pricing & FX sync, docking controls, and CSV/TSV export.",
      f5_t: "2026 Pricing, Budgets & Session Health",
      f5_d: "Ships with 2026 rates & models.dev/OpenRouter sync, daily/monthly budgets, and USD/CNY display; monitors context bloat (60%/80%), cache cliffs & TTL countdowns, and 5-minute burn bursts.",
      f6_t: "Seamless GitHub Releases Auto-Updater",
      f6_d: "Checks GitHub Releases on a 6-hour cooldown or on demand, verifies PE MZ / ELF magic headers, safely replaces the binary with rollback protection, and restarts cleanly.",
      sw_kicker: "LOCAL PROVIDER SWITCHER",
      sw_title: "Switch 9 Major AI Tools Directly — Zero Local Proxy",
      sw_sub: "Zero-subprocess installation detection automatically hides uninstalled tools while preserving presets. Lossless field-level merging (toml_edit keeps comments & OAuth tokens) with atomic writes and first-edit backups.",
      sw_installed: "Direct Config",
      sw_banner: "New Shared Keys Hub: configure an API key once per protocol (OpenAI / Anthropic / Gemini) with per-tool overrides and deploy across multiple CLIs, auto-merge live configs, or import from CC Switch & Codex++.",
      inst_kicker: "GETTING STARTED",
      inst_title: "Portable Binary or Build from Source",
      inst_sub: "Supports Windows 10/11 (x64) and Linux Desktop (Ubuntu 22.04/24.04+ · X11 / XWayland / Wayland).",
      tab_win: "Windows (x64)",
      tab_lin: "Linux Desktop (x64)",
      copy_btn: "Copy",
      copied_btn: "Copied",
      win_code_title: "Run portable zip or build with Rust MSVC toolchain",
      win_notes_title: "Windows Notes",
      win_n1: "Portable archive: extract ai-token-hud-v*-windows-x64.zip and launch ai-token-hud.exe.",
      win_n2: "Building from source requires Rust 1.85+ (MSVC) and Windows SDK rc.exe for icon, UAC manifest, and VERSIONINFO.",
      win_n3: "Optional autostart writes HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\AiTokenHud cleanly from Settings.",
      lin_code_title: "Install release tarball or compile from source (Ubuntu 22.04+ / Debian)",
      lin_notes_title: "Linux & Wayland Notes",
      lin_n1: "Pure Rust KSNI D-Bus tray and ureq+rustls HTTPS—no GTK3, libappindicator, or OpenSSL dev headers required.",
      lin_n2: "Auto-prefers X11/XWayland + EWMH hints when DISPLAY is present for reliable always-on-top; set AI_TOKEN_HUD_WAYLAND=1 for native Wayland.",
      lin_n3: "Bind --toggle, --click-through, --flyout, or --settings 0 in GNOME/KDE shortcuts for instant Unix IPC control.",
      src_kicker: "TELEMETRY & CONTROLS",
      src_title: "Data Sources & Global Shortcuts",
      src_sub: "All session logs and third-party SQLite databases are opened read-only and parsed incrementally.",
      tbl_src_title: "Supported Local Log & Database Sources",
      tbl_src_cap: "Local telemetry sources, file paths, and parsing methods",
      tbl_src_c1: "Source",
      tbl_src_c2: "Path",
      tbl_src_c3: "Parsing & Attribution",
      src_cc_desc: "Read-only URI SQLite access joining proxy_request_logs and usage_daily_rollups",
      src_cl_desc: "Incremental cursor + message.id deduplication + hyphen-safe workspace path decoding",
      src_ag_desc: "Incremental PLANNER_RESPONSE parsing with summary DB & parent-child title inheritance",
      src_cx_desc: "Incremental JSONL & .zst decompression index, UUID extraction, and session cursor resume",
      src_cp_desc: "Incremental session.usage_record + workspace.yaml repository & title attribution",
      tbl_hk_title: "Global Hotkeys & Window Interactions",
      tbl_hk_cap: "Global keyboard shortcuts and mouse controls",
      tbl_hk_c1: "Action / Shortcut",
      tbl_hk_c2: "Scope",
      tbl_hk_c3: "Behavior",
      hk_all: "Windows / Linux X11",
      hk_ui: "HUD Bar / Flyout",
      hk_tray: "System Tray",
      hk_h_desc: "Show or hide the 38px HUD bar globally (use --toggle on Wayland)",
      hk_t_desc: "Toggle mouse click-through pass-through mode (use --click-through on Wayland)",
      hk_f_desc: "Expand or pin the 4-in-1 telemetry flyout (use --flyout on Wayland)",
      hk_drag_k: "Drag Bar / Resize Handle",
      hk_drag_desc: "Freely dock with screen-edge snapping and resize flyout height (200–720 px)",
      hk_dbl_k: "Double-click / Tray Menu",
      hk_dbl_desc: "Open the 7-tab Analytics Studio or switch local AI providers directly from the tray",
      sec_kicker: "PRIVACY & SIGNPATH",
      sec_title: "Privacy First, Transparent CI & SignPath Code Signing",
      sec_sub: "Publicly verifiable builds: official release binaries are compiled directly on GitHub-hosted runners from this repository.",
      sec_p_title: "Zero-Telemetry Privacy Guarantee",
      sec_p1: "Zero analytics, telemetry, ads, or crash reporting. All metrics and presets stay locally in ~/.ai-token-hud/.",
      sec_p2: "Sensitive credential configs on Linux enforce 0600 permissions; initial provider backups are preserved automatically.",
      sec_p3: "Outbound HTTPS requests occur only for optional/user-triggered features: exchange rates (open.er-api.com), model catalogs (models.dev / openrouter.ai), release checks (api.github.com), and user-triggered provider tests.",
      sec_s_title: "GitHub Actions & SignPath Foundation Signing",
      sec_s1: "Releases compile Windows and Linux binaries via GitHub Actions with combined SHA256SUMS.txt and build provenance attestations.",
      sec_s2: "Free code signing provided by SignPath.io, certificate by SignPath Foundation. Signed Windows releases list SignPath Foundation as the verified publisher.",
      sec_s3: "Full signing scope, governance roles, and privacy disclosures are documented in CODE_SIGNING_POLICY.md.",
      sec_btn_policy: "Read Code Signing Policy",
      sec_btn_releases: "View All Releases & Checksums",
      footer_note: "MIT Licensed Open Source · Free code signing provided by SignPath.io, certificate by SignPath Foundation.",
      footer_policy: "Code Signing Policy",
      footer_releases: "Releases",
      footer_issues: "Issues",
      close_btn: "Close (Esc)"
    }
  };

  var root = document.documentElement;
  var currentLang = "zh";
  var currentCurrency = "USD";
  var simIndex = 0;
  var simSamples = [
    { rate: 118.4, today: 4.82, total: 142.6, cache: 94.2, budget: 44, path: "M2,14 L10,11 L18,12 L26,7 L34,9 L42,4 L50,6 L56,3" },
    { rate: 132.7, today: 5.04, total: 142.82, cache: 94.8, budget: 46, path: "M2,13 L10,12 L18,8 L26,10 L34,6 L42,5 L50,3 L56,4" },
    { rate: 96.2, today: 5.19, total: 142.97, cache: 95.1, budget: 48, path: "M2,15 L10,13 L18,10 L26,8 L34,11 L42,7 L50,8 L56,6" }
  ];

  function safeStorageGet(storage, key) {
    try {
      return storage.getItem(key);
    } catch (_) {
      return null;
    }
  }

  function safeStorageSet(storage, key, val) {
    try {
      storage.setItem(key, val);
    } catch (_) {}
  }

  function applyTheme(theme) {
    var normalized = theme === "cyber" ? "cyber" : "glass";
    root.dataset.theme = normalized;
    safeStorageSet(window.localStorage, THEME_KEY, normalized);
    document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
      btn.setAttribute("aria-pressed", btn.dataset.themeSet === normalized ? "true" : "false");
    });
  }

  function updateTableLabels(dict) {
    var srcTable = document.getElementById("sources-table");
    if (srcTable) {
      srcTable.style.setProperty("--label-2", JSON.stringify(dict.tbl_src_c2));
      srcTable.style.setProperty("--label-3", JSON.stringify(dict.tbl_src_c3));
    }
    var hkTable = document.getElementById("hotkeys-table");
    if (hkTable) {
      hkTable.style.setProperty("--label-2", JSON.stringify(dict.tbl_hk_c2));
      hkTable.style.setProperty("--label-3", JSON.stringify(dict.tbl_hk_c3));
    }
  }

  function applyLang(lang) {
    currentLang = lang === "en" ? "en" : "zh";
    root.lang = currentLang === "en" ? "en" : "zh-CN";
    safeStorageSet(window.localStorage, LANG_KEY, currentLang);
    var dict = I18N[currentLang];

    document.querySelectorAll("[data-i18n]").forEach(function (el) {
      var key = el.dataset.i18n;
      if (Object.prototype.hasOwnProperty.call(dict, key)) {
        el.textContent = dict[key];
      }
    });

    document.querySelectorAll("[data-lang-set]").forEach(function (btn) {
      btn.setAttribute("aria-pressed", btn.dataset.langSet === currentLang ? "true" : "false");
    });

    updateTableLabels(dict);
  }

  function renderHudSimulator() {
    var sample = simSamples[simIndex % simSamples.length];
    var sym = currentCurrency === "CNY" ? "¥" : "$";
    var mult = currentCurrency === "CNY" ? EXCHANGE_RATE : 1;

    var elRate = document.getElementById("sim-rate");
    var elToday = document.getElementById("sim-today");
    var elTotal = document.getElementById("sim-total");
    var elCache = document.getElementById("sim-cache");
    var elBudget = document.getElementById("sim-budget");
    var elPath = document.getElementById("sim-spark-path");
    var btnCur = document.getElementById("currency-toggle");

    if (elRate) elRate.textContent = sample.rate.toFixed(1) + " T/s";
    if (elToday) elToday.textContent = sym + (sample.today * mult).toFixed(2);
    if (elTotal) elTotal.textContent = sym + (sample.total * mult).toFixed(2);
    if (elCache) elCache.textContent = sample.cache.toFixed(1) + "%";
    if (elBudget) elBudget.style.width = sample.budget + "%";
    if (elPath) elPath.setAttribute("d", sample.path);
    if (btnCur) btnCur.textContent = currentCurrency;
  }

  function setupTabs() {
    var tablist = document.querySelector('[role="tablist"]');
    if (!tablist) return;
    var tabs = Array.prototype.slice.call(tablist.querySelectorAll('[role="tab"]'));

    function activateTab(tab, focusTab) {
      tabs.forEach(function (t) {
        var selected = t === tab;
        t.setAttribute("aria-selected", selected ? "true" : "false");
        t.tabIndex = selected ? 0 : -1;
        var panelId = t.getAttribute("aria-controls");
        var panel = panelId ? document.getElementById(panelId) : null;
        if (panel) {
          panel.hidden = !selected;
        }
      });
      if (focusTab) tab.focus();
    }

    tabs.forEach(function (tab, idx) {
      tab.addEventListener("click", function () {
        activateTab(tab, false);
      });
      tab.addEventListener("keydown", function (e) {
        var nextIdx = -1;
        if (e.key === "ArrowRight") nextIdx = (idx + 1) % tabs.length;
        else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + tabs.length) % tabs.length;
        else if (e.key === "Home") nextIdx = 0;
        else if (e.key === "End") nextIdx = tabs.length - 1;
        if (nextIdx >= 0) {
          e.preventDefault();
          activateTab(tabs[nextIdx], true);
        }
      });
    });
  }

  function setupCopyButtons() {
    document.querySelectorAll("[data-copy-target]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var targetId = btn.dataset.copyTarget;
        var codeEl = targetId ? document.getElementById(targetId) : null;
        if (!codeEl) return;
        var text = codeEl.textContent || "";
        if (!navigator.clipboard || !navigator.clipboard.writeText) return;
        navigator.clipboard.writeText(text).then(function () {
          btn.textContent = I18N[currentLang].copied_btn;
          window.setTimeout(function () {
            btn.textContent = I18N[currentLang].copy_btn;
          }, 1600);
        }).catch(function () {});
      });
    });
  }

  function setupLightboxDialog() {
    var dialog = document.getElementById("lightbox");
    if (!dialog) return;

    var imgEl = document.getElementById("lightbox-img");
    var titleEl = document.getElementById("lightbox-title");
    var capEl = document.getElementById("lightbox-caption");
    var closeBtn = document.getElementById("lightbox-close");

    document.querySelectorAll("[data-lightbox-src]").forEach(function (trigger) {
      trigger.addEventListener("click", function () {
        if (imgEl) {
          imgEl.src = trigger.dataset.lightboxSrc || "";
          imgEl.alt = trigger.dataset.lightboxAlt || "";
          if (trigger.dataset.lightboxW) imgEl.width = Number(trigger.dataset.lightboxW);
          if (trigger.dataset.lightboxH) imgEl.height = Number(trigger.dataset.lightboxH);
        }
        var titleKey = trigger.dataset.lightboxTitleKey;
        if (titleEl && titleKey && I18N[currentLang][titleKey]) {
          titleEl.textContent = I18N[currentLang][titleKey];
        }
        if (capEl) {
          capEl.textContent = trigger.dataset.lightboxCaption || "";
        }
        if (typeof dialog.showModal === "function") {
          dialog.showModal();
        }
      });
    });

    if (closeBtn) {
      closeBtn.addEventListener("click", function () {
        dialog.close();
      });
    }

    // Mandatory fallback for browsers without <dialog closedby="any"> support (e.g. Safari)
    if (!("closedBy" in HTMLDialogElement.prototype)) {
      dialog.addEventListener("click", function (event) {
        if (event.target !== dialog) return;
        var rect = dialog.getBoundingClientRect();
        var isDialogContent = (
          rect.top <= event.clientY &&
          event.clientY <= rect.top + rect.height &&
          rect.left <= event.clientX &&
          event.clientX <= rect.left + rect.width
        );
        if (isDialogContent) return;
        dialog.close();
      });
    }
  }

  function isAuxAsset(lower) {
    return (
      lower.endsWith(".sha256") ||
      lower.endsWith(".sha512") ||
      lower.endsWith(".sig") ||
      lower.endsWith(".asc") ||
      lower.endsWith(".txt") ||
      lower.endsWith(".pdb")
    );
  }

  function applyLatestRelease(release) {
    if (!release || !release.tag_name) return;
    var verBadge = document.getElementById("nav-version");
    if (verBadge) verBadge.textContent = release.tag_name;

    var assets = Array.isArray(release.assets) ? release.assets : [];
    var candidates = assets.filter(function (a) {
      return a && a.name && a.browser_download_url && !isAuxAsset(a.name.toLowerCase());
    });

    var winAsset = candidates.find(function (a) {
      var l = a.name.toLowerCase();
      return l.endsWith(".zip") && (l.indexOf("windows") !== -1 || l.indexOf("win64") !== -1);
    });
    var linAsset = candidates.find(function (a) {
      var l = a.name.toLowerCase();
      return (l.endsWith(".tar.gz") || l.endsWith(".tgz")) && l.indexOf("linux") !== -1;
    });

    var winBtn = document.getElementById("cta-win");
    var linBtn = document.getElementById("cta-lin");
    if (winBtn && winAsset) winBtn.href = winAsset.browser_download_url;
    if (linBtn && linAsset) linBtn.href = linAsset.browser_download_url;
  }

  function fetchLatestRelease() {
    var raw = safeStorageGet(window.sessionStorage, CACHE_KEY);
    if (raw) {
      try {
        var parsed = JSON.parse(raw);
        if (parsed && Date.now() - parsed.ts < CACHE_TTL_MS && parsed.data) {
          applyLatestRelease(parsed.data);
          return;
        }
      } catch (_) {}
    }

    if (typeof window.fetch !== "function") return;
    window.fetch(REPO_API, {
      headers: { Accept: "application/vnd.github+json" }
    })
      .then(function (res) {
        if (!res.ok) throw new Error("HTTP " + res.status);
        return res.json();
      })
      .then(function (data) {
        safeStorageSet(window.sessionStorage, CACHE_KEY, JSON.stringify({ ts: Date.now(), data: data }));
        applyLatestRelease(data);
      })
      .catch(function () {});
  }

  document.addEventListener("DOMContentLoaded", function () {
    var savedTheme = safeStorageGet(window.localStorage, THEME_KEY) || "glass";
    var savedLang = safeStorageGet(window.localStorage, LANG_KEY) || "zh";

    applyTheme(savedTheme);
    applyLang(savedLang);
    renderHudSimulator();
    setupTabs();
    setupCopyButtons();
    setupLightboxDialog();
    fetchLatestRelease();

    document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        applyTheme(btn.dataset.themeSet);
      });
    });

    document.querySelectorAll("[data-lang-set]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        applyLang(btn.dataset.langSet);
      });
    });

    var curBtn = document.getElementById("currency-toggle");
    if (curBtn) {
      curBtn.addEventListener("click", function () {
        currentCurrency = currentCurrency === "USD" ? "CNY" : "USD";
        renderHudSimulator();
      });
    }

    var reducedMotion = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (!reducedMotion) {
      window.setInterval(function () {
        simIndex = (simIndex + 1) % simSamples.length;
        renderHudSimulator();
      }, 2400);
    }
  });
})();
