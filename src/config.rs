use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use crate::detector::ToolDetector;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPrice {
    pub display_name: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    /// 缓存写入单价 (美元 / 100 万 Token)；旧配置文件中没有该字段时为 0
    #[serde(default)]
    pub cache_write: f64,
}

/// 单次请求 (或一组聚合记录) 的 Token 用量
#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

impl ModelPrice {
    pub fn cost(&self, u: Usage) -> f64 {
        (u.input as f64 * self.input
            + u.output as f64 * self.output
            + u.cache_read as f64 * self.cache_read
            + u.cache_write as f64 * self.cache_write)
            / 1_000_000.0
    }
}

fn default_currency() -> String {
    "USD".to_string()
}

fn default_usd_to_cny() -> f64 {
    7.25
}

fn default_auto_fetch_rate() -> bool {
    true
}

fn default_auto_fetch_pricing() -> bool {
    true
}

fn default_driver_mode() -> String {
    "auto".to_string()
}

fn default_language() -> String {
    "zh".to_string()
}

fn default_ui_theme() -> String {
    "glass".to_string()
}

fn default_true() -> bool {
    true
}

fn default_dock_position() -> String {
    "top_center".to_string()
}

fn default_flyout_height() -> f32 {
    330.0
}

fn default_total_scope() -> String {
    "all".to_string()
}

fn default_context_warn_pct() -> f32 {
    60.0
}

fn default_context_danger_pct() -> f32 {
    80.0
}

fn default_cache_cliff_min_loss_usd() -> f64 {
    0.10
}

fn default_burst_cooldown_mins() -> i64 {
    15
}

/// 为浮点数整数部分添加千分位逗号 (例如 41995.42 -> "41,995.42")
pub fn format_number_commas(val: f64, decimals: usize) -> String {
    let sign = if val < 0.0 { "-" } else { "" };
    let abs_val = val.abs();
    let formatted = format!("{:.*}", decimals, abs_val);
    let (int_part, frac_part) = match formatted.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (formatted.as_str(), None),
    };
    let mut int_with_commas = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (int_part.len() - idx) % 3 == 0 {
            int_with_commas.push(',');
        }
        int_with_commas.push(ch);
    }
    match frac_part {
        Some(f) => format!("{}{}.{}", sign, int_with_commas, f),
        None => format!("{}{}", sign, int_with_commas),
    }
}

pub fn format_int_commas(val: i64) -> String {
    format_number_commas(val as f64, 0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HudConfig {
    pub view_mode: String, // "tool" | "model" | "cost"
    pub opacity: f32,
    pub always_on_top: bool,
    pub mini_mode: bool,
    #[serde(default = "default_currency")]
    pub currency: String, // "USD" | "CNY"
    /// 美元兑人民币汇率 (默认 7.25，支持手动调整或从网络公开接口获取)
    #[serde(default = "default_usd_to_cny")]
    pub usd_to_cny_rate: f64,
    /// 是否在启动时自动从公开网络接口更新最新汇率
    #[serde(default = "default_auto_fetch_rate")]
    pub auto_fetch_rate: bool,
    /// 上次成功获取汇率的时间描述
    #[serde(default)]
    pub last_rate_fetch_time: Option<String>,
    /// 是否按 24 小时周期自动从公开网络接口同步最新模型列表与定价
    #[serde(default = "default_auto_fetch_pricing")]
    pub auto_fetch_pricing: bool,
    /// 上次成功同步模型列表的时间描述
    #[serde(default)]
    pub last_pricing_fetch_time: Option<String>,
    /// 数据源模式: "auto" (智能探测: 有 CC Switch 则优先，否则原生扫描), "ccswitch" (强制 CC Switch), "native" (强制原生扫描)
    #[serde(default = "default_driver_mode")]
    pub driver_mode: String,
    /// 界面语言: "zh" (简体中文) | "en" (English)
    #[serde(default = "default_language")]
    pub language: String,
    /// 每日预算 (美元，0 表示不启用)，HUD 横条按今日消耗占比着色并绘制进度线
    #[serde(default)]
    pub daily_budget_usd: f64,
    /// 上次退出时 HUD 横条的屏幕位置 (逻辑像素)，启动时恢复
    #[serde(default)]
    pub hud_pos: Option<[f32; 2]>,
    /// 视觉主题风格: "glass" (极客暗色玻璃) | "cyber" (硬核遥测监视器)
    #[serde(default = "default_ui_theme")]
    pub ui_theme: String,
    /// 是否启用 Windows 11 原生 DWM 背景模糊与圆角特效
    #[serde(default = "default_true")]
    pub backdrop_blur: bool,
    /// 是否开启 HUD 鼠标点击穿透模式 (WS_EX_TRANSPARENT)
    #[serde(default)]
    pub click_through: bool,
    /// 是否在 HUD 横条内绘制实时输出速率迷你波形图 (Sparkline)
    #[serde(default = "default_true")]
    pub show_sparkline: bool,
    /// 是否在 HUD 横条上同时内联展示双币种括号金额
    #[serde(default)]
    pub hud_dual_currency: bool,
    /// 每月预算 (美元，0 表示不启用)
    #[serde(default)]
    pub monthly_budget_usd: f64,
    /// 单次高额请求提醒阈值 (美元，0 表示不启用)
    #[serde(default)]
    pub spike_alert_usd: f64,
    /// 是否启用全局快捷键 (Ctrl+Alt+H/T/F)
    #[serde(default = "default_true")]
    pub global_hotkeys_enabled: bool,
    /// 拖拽停止时是否自动吸附到屏幕工作区边缘
    #[serde(default = "default_true")]
    pub edge_snap: bool,
    /// 停靠预设位置: "top_left" | "top_center" | "top_right" | "bottom_left" | "bottom_right" | "custom"
    #[serde(default = "default_dock_position")]
    pub dock_position: String,
    /// 展开面板内容区自定义高度 (逻辑像素 200..=720)
    #[serde(default = "default_flyout_height")]
    pub flyout_height: f32,
    /// HUD 横条 TOTAL 汇总显示周期: "week" | "month" | "all"
    #[serde(default = "default_total_scope")]
    pub total_scope: String,
    /// 在「仅金额」模式下悬停 HUD 是否自动展开遥测面板 (默认关闭以防鼠标路过误触放大)
    #[serde(default)]
    pub hover_expand_flyout: bool,
    /// 启动时是否在后台自动检查 GitHub Releases 新版本 (带 6 小时冷却防限流)
    #[serde(default = "default_true")]
    pub auto_check_update: bool,
    /// 用户选择跳过的更新版本号 (例如 "v0.3.1")
    #[serde(default)]
    pub skipped_update_version: Option<String>,
    /// 上次自动/手动检查更新的 Unix 秒级时间戳
    #[serde(default)]
    pub last_update_check_ts: Option<i64>,
    /// 启用会话健康监控与 HUD 实时预警（上下文膨胀、缓存倒计时/断层、高频烧钱）
    #[serde(default = "default_true")]
    pub session_health_enabled: bool,
    /// 启用 Prompt Cache 到期倒计时提醒（仅 Claude / 自适应支持 TTL 的链路）
    #[serde(default = "default_true")]
    pub cache_countdown_enabled: bool,
    /// 上下文膨胀弱预警阈值（占模型窗口百分比，默认 60%）
    #[serde(default = "default_context_warn_pct")]
    pub context_warn_pct: f32,
    /// 上下文膨胀高危预警阈值（占模型窗口百分比，默认 80%）
    #[serde(default = "default_context_danger_pct")]
    pub context_danger_pct: f32,
    /// 缓存断层 / 倒计时触发提醒的最低重算损失金额（美元，默认 0.10）
    #[serde(default = "default_cache_cliff_min_loss_usd")]
    pub cache_cliff_min_loss_usd: f64,
    /// 启用 5 分钟窗口高频烧钱 Burst 预警
    #[serde(default = "default_true")]
    pub burst_alert_enabled: bool,
    /// 同会话 Burst 预警冷却时间（分钟，默认 15）
    #[serde(default = "default_burst_cooldown_mins")]
    pub burst_cooldown_mins: i64,
    /// HUD 横条常驻显示最新活跃会话上下文占比 (默认开启)
    #[serde(default = "default_true")]
    pub show_hud_context: bool,
    /// HUD 横条常驻显示近期每小时烧钱速率 (默认开启)
    #[serde(default = "default_true")]
    pub show_hud_burn_rate: bool,
    pub visible_tools: HashMap<String, bool>,
    pub custom_pricing: HashMap<String, ModelPrice>,
}

impl Default for HudConfig {
    fn default() -> Self {
        let tools = ToolDetector::scan_installed_tools();
        let mut visible_tools = HashMap::new();
        for t in tools {
            visible_tools.insert(t.id, t.detected);
        }

        Self {
            view_mode: "tool".to_string(),
            opacity: 0.92,
            always_on_top: true,
            mini_mode: false,
            currency: "USD".to_string(),
            usd_to_cny_rate: 7.25,
            auto_fetch_rate: true,
            last_rate_fetch_time: None,
            auto_fetch_pricing: true,
            last_pricing_fetch_time: None,
            driver_mode: "auto".to_string(),
            language: "zh".to_string(),
            daily_budget_usd: 0.0,
            hud_pos: None,
            ui_theme: "glass".to_string(),
            backdrop_blur: true,
            click_through: false,
            show_sparkline: true,
            hud_dual_currency: false,
            monthly_budget_usd: 0.0,
            spike_alert_usd: 0.0,
            global_hotkeys_enabled: true,
            edge_snap: true,
            dock_position: default_dock_position(),
            flyout_height: default_flyout_height(),
            total_scope: default_total_scope(),
            hover_expand_flyout: false,
            auto_check_update: true,
            skipped_update_version: None,
            last_update_check_ts: None,
            session_health_enabled: true,
            cache_countdown_enabled: true,
            context_warn_pct: default_context_warn_pct(),
            context_danger_pct: default_context_danger_pct(),
            cache_cliff_min_loss_usd: default_cache_cliff_min_loss_usd(),
            burst_alert_enabled: true,
            burst_cooldown_mins: default_burst_cooldown_mins(),
            show_hud_context: true,
            show_hud_burn_rate: true,
            visible_tools,
            custom_pricing: HashMap::new(),
        }
    }
}

impl HudConfig {
    pub fn is_cc_switch_installed() -> bool {
        dirs::home_dir()
            .map(|h| h.join(".cc-switch").join("cc-switch.db").exists())
            .unwrap_or(false)
    }

    /// 取得当前生效的驱动模式: "ccswitch" 或 "native"
    pub fn resolved_driver_mode(&self) -> &str {
        match self.driver_mode.as_str() {
            "ccswitch" => "ccswitch",
            "native" => "native",
            _ => {
                if Self::is_cc_switch_installed() {
                    "ccswitch"
                } else {
                    "native"
                }
            }
        }
    }
    pub fn is_cny(&self) -> bool {
        self.currency == "CNY"
    }

    pub fn lang(&self) -> crate::i18n::Lang {
        crate::i18n::Lang::from_code(&self.language)
    }

    pub fn resolved_dock_position(&self) -> &str {
        match self.dock_position.as_str() {
            "top_left" | "top_center" | "top_right" | "bottom_left" | "bottom_right" | "custom" => {
                self.dock_position.as_str()
            }
            _ => "top_center",
        }
    }

    pub fn resolved_total_scope(&self) -> &str {
        match self.total_scope.as_str() {
            "week" | "month" | "all" => self.total_scope.as_str(),
            _ => "all",
        }
    }

    pub fn clamped_flyout_height(&self) -> f32 {
        self.flyout_height.clamp(200.0, 720.0)
    }

    /// 格式化主金额 (根据币种及配置汇率自动折算，自动支持千分位分隔)
    pub fn format_cost(&self, usd: f64) -> String {
        if self.is_cny() {
            format!("¥{}", format_number_commas(usd * self.usd_to_cny_rate, 2))
        } else {
            format!("${}", format_number_commas(usd, 2))
        }
    }

    /// 格式化副金额 (在括号中展示另一币种及配置汇率折算)
    pub fn format_secondary_cost(&self, usd: f64) -> String {
        if self.is_cny() {
            format!("(${})", format_number_commas(usd, 2))
        } else {
            format!("(¥{})", format_number_commas(usd * self.usd_to_cny_rate, 1))
        }
    }

    /// 格式化日历格子/图表紧凑金额 (跟随当前主币种 USD/CNY)
    pub fn format_cost_compact(&self, usd: f64) -> String {
        let (sym, v) = if self.is_cny() {
            ("¥", usd * self.usd_to_cny_rate)
        } else {
            ("$", usd)
        };
        if v >= 10_000.0 {
            format!("{}{:.1}w", sym, v / 10_000.0)
        } else if v >= 1_000.0 {
            format!("{}{:.1}k", sym, v / 1_000.0)
        } else if v >= 100.0 {
            format!("{}{:.0}", sym, v)
        } else {
            format!("{}{:.1}", sym, v)
        }
    }

    /// 从公开网络接口异步获取最新的美元兑人民币汇率
    pub fn fetch_online_exchange_rate() -> Result<f64, String> {
        let urls = [
            "https://open.er-api.com/v6/latest/USD",
            "https://api.exchangerate-api.com/v4/latest/USD",
        ];

        let mut last_err = String::new();
        for url in urls {
            match crate::http_client::get_bytes(url, 5) {
                Ok(bytes) => {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(rate) = val.get("rates").and_then(|r| r.get("CNY")).and_then(|c| c.as_f64()) {
                            if rate > 3.0 && rate < 20.0 {
                                return Ok(rate);
                            }
                        }
                    }
                    last_err = format!("解析汇率数据失败: {}", url);
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }

        Err(if last_err.is_empty() { "网络连接超时或无法访问汇率服务".to_string() } else { last_err })
    }

    /// 今日消耗占每日预算的比例 (未启用预算时为 None)
    pub fn budget_ratio(&self, today_usd: f64) -> Option<f64> {
        if self.daily_budget_usd > 0.0 {
            Some(today_usd / self.daily_budget_usd)
        } else {
            None
        }
    }

    /// 本月消耗占每月预算的比例 (未启用月度预算时为 None)
    pub fn monthly_budget_ratio(&self, month_usd: f64) -> Option<f64> {
        if self.monthly_budget_usd > 0.0 {
            Some(month_usd / self.monthly_budget_usd)
        } else {
            None
        }
    }

    /// 判断某条记录的模型是否处于未收录单价（且数据源也未给出金额）的状态
    pub fn is_unpriced(&self, model: &str, recorded_usd: f64) -> bool {
        recorded_usd <= 0.0
            && self.get_custom_price_if_any(model).is_none()
            && Self::official_price_exact(model).is_none()
    }

    /// 计算 Prompt 缓存读取相较于标准输入节省的金额 (USD)
    pub fn cache_savings_usd(&self, model: &str, cache_read_tokens: i64) -> f64 {
        if cache_read_tokens <= 0 {
            return 0.0;
        }
        let p = self.get_model_price(model);
        let diff = (p.input - p.cache_read).max(0.0);
        (cache_read_tokens as f64) * diff / 1_000_000.0
    }

    /// 新增或更新自定义模型单价 (自动归一化模型 ID 并落盘)
    pub fn add_or_update_custom_price(&mut self, raw_id: &str, price: ModelPrice) {
        let key = crate::pricing_catalog::normalize_model_id(raw_id);
        if !key.is_empty() {
            self.custom_pricing.insert(key, price);
            self.save();
        }
    }

    /// 当前币种前缀符号
    #[allow(dead_code)]
    pub fn currency_symbol(&self) -> &'static str {
        if self.is_cny() { "¥" } else { "$" }
    }

    /// 返回应用统一的数据/配置目录 (`~/.ai-token-hud`)，如不存在则自动创建
    pub fn app_dir() -> PathBuf {
        let dir = dirs::home_dir()
            .map(|h| h.join(".ai-token-hud"))
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn config_path() -> PathBuf {
        Self::app_dir().join("config.json")
    }

    pub fn load() -> Self {
        let p = Self::config_path();
        // 1. 优先读取全局配置 (~/.ai-token-hud/config.json)
        if p.exists() {
            if let Ok(content) = fs::read_to_string(&p) {
                if let Ok(mut cfg) = serde_json::from_str::<Self>(&content) {
                    // 补充未在配置中记录的扫描工具
                    let tools = ToolDetector::scan_installed_tools();
                    for t in tools {
                        cfg.visible_tools.entry(t.id).or_insert(t.detected);
                    }
                    return cfg;
                }
            }
        }

        // 2. 兼容迁移：如果全局配置尚不存在，尝试从旧位置 (exe 同级目录) 迁移
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                let legacy = parent.join("config.json");
                if legacy.exists() && legacy != p {
                    if let Ok(content) = fs::read_to_string(&legacy) {
                        if let Ok(mut cfg) = serde_json::from_str::<Self>(&content) {
                            let tools = ToolDetector::scan_installed_tools();
                            for t in tools {
                                cfg.visible_tools.entry(t.id).or_insert(t.detected);
                            }
                            cfg.save();
                            return cfg;
                        }
                    }
                }
            }
        }

        let default_cfg = Self::default();
        default_cfg.save();
        default_cfg
    }

    pub fn save(&self) {
        let p = Self::config_path();
        match serde_json::to_string_pretty(self) {
            Ok(content) => {
                if let Err(e) = crate::fs_util::atomic_write_file(&p, &content, false) {
                    crate::fs_util::log_error(
                        "config",
                        &format!("保存配置失败 ({}): {}", p.display(), e),
                    );
                }
            }
            Err(e) => {
                crate::fs_util::log_error("config", &format!("序列化配置失败: {}", e));
            }
        }
    }

    pub fn is_tool_visible(&self, tool_id: &str) -> bool {
        *self.visible_tools.get(tool_id).unwrap_or(&true)
    }

    pub fn get_custom_price_if_any(&self, model: &str) -> Option<&ModelPrice> {
        let clean = model.to_lowercase().replace("gtp", "gpt").replace('_', "-").replace(' ', "-");
        if let Some(p) = self.custom_pricing.get(&clean) {
            return Some(p);
        }
        if clean.contains('/') {
            let sub = clean.split('/').last().unwrap_or(&clean);
            if let Some(p) = self.custom_pricing.get(sub) {
                return Some(p);
            }
        }
        None
    }

    /// 单价表中与模型标识精确对应的条目 (含运行期在线缓存，允许带 `provider/` 前缀)。
    /// 不做模糊匹配：用于给数据源未计价的记录补算金额，宁可不算也不能套错单价。
    pub fn official_price_exact(model: &str) -> Option<ModelPrice> {
        crate::pricing_catalog::exact_price(model)
    }

    /// 内置表中单价为估算值、厂商并未公布官方价的模型。
    /// 这类模型在数据源未计价时保持 $0，不拿估算价去补算历史金额。
    fn is_estimated_price(model: &str) -> bool {
        const ESTIMATED: &[&str] = &["codex-auto-review"];
        let clean = model.trim().to_lowercase();
        ESTIMATED.contains(&clean.split('/').last().unwrap_or(&clean))
    }

    /// 一条记录最终采用的金额：
    /// 1. 用户为该模型设置了自定义单价 → 按自定义单价重算
    /// 2. 数据源没有给出金额 (为 0) 且内置单价表精确收录该模型 → 按内置单价补算
    /// 3. 其余情况沿用数据源记录的金额
    pub fn effective_cost(&self, model: &str, recorded_usd: f64, usage: Usage) -> f64 {
        if let Some(p) = self.get_custom_price_if_any(model) {
            return p.cost(usage);
        }
        if recorded_usd <= 0.0 && !Self::is_estimated_price(model) {
            if let Some(p) = Self::official_price_exact(model) {
                return p.cost(usage);
            }
        }
        recorded_usd
    }

    pub fn set_tool_visible(&mut self, tool_id: &str, visible: bool) {
        self.visible_tools.insert(tool_id.to_string(), visible);
        self.save();
    }

    pub fn get_model_price(&self, model: &str) -> ModelPrice {
        if let Some(p) = self.get_custom_price_if_any(model) {
            return p.clone();
        }

        if let Some(p) = crate::pricing_catalog::exact_price(model) {
            return p;
        }

        let clean = crate::pricing_catalog::normalize_model_id(model);

        // 特殊旗舰与系列别名快速匹配
        if clean.contains("astra") {
            let key = if clean.contains("6.3") || clean.contains("6-3") {
                "gpt-6.3-astra"
            } else if clean.contains("6.2") || clean.contains("6-2") {
                "gpt-6.2-astra"
            } else {
                "gpt-6-astra"
            };
            if let Some(p) = crate::pricing_catalog::exact_price(key) {
                return p;
            }
        }

        // 有序模式匹配：优先匹配更具体长名称模型（含在线目录）
        if let Some(p) = crate::pricing_catalog::fuzzy_price(&clean) {
            return p;
        }

        ModelPrice {
            display_name: model.to_string(),
            input: 1.0,
            output: 3.0,
            cache_read: 0.1,
            cache_write: 0.0,
        }
    }

    pub fn official_pricing_list() -> Vec<(&'static str, &'static str, ModelPrice)> {
        vec![
            // ================= 🟣 Anthropic Claude 系列 (对照 2026-11 官方价) =================
            ("claude-fable-5-2", "Anthropic Claude", ModelPrice { display_name: "Claude Fable 5.2".into(), input: 8.0, output: 40.0, cache_read: 0.2, cache_write: 10.0 }),
            ("claude-fable-5-1", "Anthropic Claude", ModelPrice { display_name: "Claude Fable 5.1".into(), input: 10.0, output: 50.0, cache_read: 0.25, cache_write: 12.5 }),
            ("claude-fable-5", "Anthropic Claude", ModelPrice { display_name: "Claude Fable 5".into(), input: 10.0, output: 50.0, cache_read: 1.0, cache_write: 12.5 }),
            ("claude-opus-5-5", "Anthropic Claude", ModelPrice { display_name: "Claude Opus 5.5".into(), input: 4.0, output: 20.0, cache_read: 0.2, cache_write: 5.0 }),
            ("claude-sonnet-5-5", "Anthropic Claude", ModelPrice { display_name: "Claude Sonnet 5.5".into(), input: 2.0, output: 10.0, cache_read: 0.1, cache_write: 2.5 }),
            ("claude-haiku-5-5", "Anthropic Claude", ModelPrice { display_name: "Claude Haiku 5.5".into(), input: 0.1, output: 0.5, cache_read: 0.01, cache_write: 0.125 }),
            ("claude-opus-5", "Anthropic Claude", ModelPrice { display_name: "Claude Opus 5".into(), input: 5.0, output: 25.0, cache_read: 0.5, cache_write: 6.25 }),
            ("claude-sonnet-5", "Anthropic Claude", ModelPrice { display_name: "Claude Sonnet 5".into(), input: 2.0, output: 10.0, cache_read: 0.2, cache_write: 2.5 }),
            ("claude-opus-4-8", "Anthropic Claude", ModelPrice { display_name: "Claude Opus 4.8".into(), input: 5.0, output: 25.0, cache_read: 0.5, cache_write: 6.25 }),
            ("claude-opus-4-7", "Anthropic Claude", ModelPrice { display_name: "Claude Opus 4.7".into(), input: 5.0, output: 25.0, cache_read: 0.5, cache_write: 6.25 }),
            ("claude-opus-4-6", "Anthropic Claude", ModelPrice { display_name: "Claude Opus 4.6".into(), input: 5.0, output: 25.0, cache_read: 0.5, cache_write: 6.25 }),
            ("claude-opus-4-5", "Anthropic Claude", ModelPrice { display_name: "Claude Opus 4.5".into(), input: 5.0, output: 25.0, cache_read: 0.5, cache_write: 6.25 }),
            ("claude-sonnet-4-6", "Anthropic Claude", ModelPrice { display_name: "Claude Sonnet 4.6".into(), input: 3.0, output: 15.0, cache_read: 0.3, cache_write: 3.75 }),
            ("claude-sonnet-4-5", "Anthropic Claude", ModelPrice { display_name: "Claude Sonnet 4.5".into(), input: 3.0, output: 15.0, cache_read: 0.3, cache_write: 3.75 }),
            ("claude-haiku-4-5", "Anthropic Claude", ModelPrice { display_name: "Claude Haiku 4.5".into(), input: 1.0, output: 5.0, cache_read: 0.1, cache_write: 1.25 }),
            ("claude-3-7-sonnet", "Anthropic Claude", ModelPrice { display_name: "Claude 3.7 Sonnet".into(), input: 3.0, output: 15.0, cache_read: 0.3, cache_write: 3.75 }),
            ("claude-3-5-sonnet", "Anthropic Claude", ModelPrice { display_name: "Claude 3.5 Sonnet".into(), input: 3.0, output: 15.0, cache_read: 0.3, cache_write: 3.75 }),
            ("claude-3-5-haiku", "Anthropic Claude", ModelPrice { display_name: "Claude 3.5 Haiku".into(), input: 0.8, output: 4.0, cache_read: 0.08, cache_write: 1.0 }),
            ("claude-3-opus", "Anthropic Claude", ModelPrice { display_name: "Claude 3 Opus".into(), input: 15.0, output: 75.0, cache_read: 1.5, cache_write: 18.75 }),
            ("claude-3-haiku", "Anthropic Claude", ModelPrice { display_name: "Claude 3 Haiku".into(), input: 0.25, output: 1.25, cache_read: 0.025, cache_write: 0.3125 }),

            // ================= 🟢 OpenAI 系列 =================
            ("gpt-6.3-astra", "OpenAI", ModelPrice { display_name: "GPT-6.3 Astra".into(), input: 8.0, output: 40.0, cache_read: 0.4, cache_write: 10.0 }),
            ("gpt-6.2-astra", "OpenAI", ModelPrice { display_name: "GPT-6.2 Astra".into(), input: 8.0, output: 40.0, cache_read: 0.4, cache_write: 10.0 }),
            ("gpt-6.2-sol", "OpenAI", ModelPrice { display_name: "GPT-6.2 Sol".into(), input: 2.0, output: 10.0, cache_read: 0.1, cache_write: 2.5 }),
            ("gpt-6.1-sol", "OpenAI", ModelPrice { display_name: "GPT-6.1 Sol (编程推理强化)".into(), input: 2.0, output: 10.0, cache_read: 0.1, cache_write: 2.5 }),
            ("gpt-6.1-terra", "OpenAI", ModelPrice { display_name: "GPT-6.1 Terra".into(), input: 1.0, output: 5.0, cache_read: 0.05, cache_write: 1.25 }),
            ("gpt-6-astra-fast", "OpenAI", ModelPrice { display_name: "GPT-6 Astra (Fast 高速版)".into(), input: 20.0, output: 100.0, cache_read: 2.0, cache_write: 0.0 }),
            ("gpt-6-astra", "OpenAI", ModelPrice { display_name: "GPT-6 Astra (旗舰基准)".into(), input: 10.0, output: 50.0, cache_read: 1.0, cache_write: 12.5 }),
            ("gpt-6-sol", "OpenAI", ModelPrice { display_name: "GPT-6 Sol".into(), input: 2.0, output: 10.0, cache_read: 0.2, cache_write: 2.5 }),
            ("gpt-6-luna", "OpenAI", ModelPrice { display_name: "GPT-6 Luna (极速轻量)".into(), input: 0.1, output: 0.5, cache_read: 0.01, cache_write: 0.125 }),
            ("gpt-6", "OpenAI", ModelPrice { display_name: "GPT-6".into(), input: 10.0, output: 50.0, cache_read: 1.0, cache_write: 12.5 }),
            ("gpt-5.6-sol", "OpenAI", ModelPrice { display_name: "GPT-5.6 Sol".into(), input: 4.0, output: 20.0, cache_read: 0.4, cache_write: 5.0 }),
            ("gpt-5.6-terra", "OpenAI", ModelPrice { display_name: "GPT-5.6 Terra".into(), input: 2.0, output: 12.0, cache_read: 0.2, cache_write: 2.5 }),
            ("gpt-5.6-luna", "OpenAI", ModelPrice { display_name: "GPT-5.6 Luna".into(), input: 0.2, output: 1.2, cache_read: 0.02, cache_write: 0.25 }),
            ("gpt-5.6", "OpenAI", ModelPrice { display_name: "GPT-5.6".into(), input: 4.0, output: 20.0, cache_read: 0.4, cache_write: 5.0 }),
            ("gpt-5.5-pro", "OpenAI", ModelPrice { display_name: "GPT-5.5 Pro".into(), input: 30.0, output: 180.0, cache_read: 0.0, cache_write: 0.0 }),
            ("gpt-5.5", "OpenAI", ModelPrice { display_name: "GPT-5.5".into(), input: 5.0, output: 30.0, cache_read: 0.5, cache_write: 0.0 }),
            ("gpt-5.4-pro", "OpenAI", ModelPrice { display_name: "GPT-5.4 Pro".into(), input: 30.0, output: 180.0, cache_read: 0.0, cache_write: 0.0 }),
            ("gpt-5.4", "OpenAI", ModelPrice { display_name: "GPT-5.4".into(), input: 2.5, output: 15.0, cache_read: 0.25, cache_write: 0.0 }),
            ("gpt-5.4-mini", "OpenAI", ModelPrice { display_name: "GPT-5.4 mini".into(), input: 0.75, output: 4.5, cache_read: 0.075, cache_write: 0.0 }),
            ("gpt-5.4-nano", "OpenAI", ModelPrice { display_name: "GPT-5.4 nano".into(), input: 0.2, output: 1.25, cache_read: 0.02, cache_write: 0.0 }),
            ("gpt-5.3-codex", "OpenAI", ModelPrice { display_name: "GPT-5.3 Codex".into(), input: 1.75, output: 14.0, cache_read: 0.175, cache_write: 0.0 }),
            ("gpt-5.2-pro", "OpenAI", ModelPrice { display_name: "GPT-5.2 Pro".into(), input: 21.0, output: 168.0, cache_read: 0.0, cache_write: 0.0 }),
            ("gpt-5.2", "OpenAI", ModelPrice { display_name: "GPT-5.2".into(), input: 1.75, output: 14.0, cache_read: 0.175, cache_write: 0.0 }),
            ("gpt-5.1", "OpenAI", ModelPrice { display_name: "GPT-5.1".into(), input: 1.25, output: 10.0, cache_read: 0.125, cache_write: 0.0 }),
            ("gpt-5-pro", "OpenAI", ModelPrice { display_name: "GPT-5 Pro".into(), input: 15.0, output: 120.0, cache_read: 0.0, cache_write: 0.0 }),
            ("gpt-5", "OpenAI", ModelPrice { display_name: "GPT-5".into(), input: 1.25, output: 10.0, cache_read: 0.125, cache_write: 0.0 }),
            ("gpt-5-mini", "OpenAI", ModelPrice { display_name: "GPT-5 Mini".into(), input: 0.25, output: 2.0, cache_read: 0.025, cache_write: 0.0 }),
            ("gpt-5-nano", "OpenAI", ModelPrice { display_name: "GPT-5 Nano".into(), input: 0.05, output: 0.4, cache_read: 0.005, cache_write: 0.0 }),
            ("gpt-4.5-preview", "OpenAI", ModelPrice { display_name: "GPT-4.5 Preview".into(), input: 75.0, output: 150.0, cache_read: 37.5, cache_write: 0.0 }),
            ("gpt-4.5", "OpenAI", ModelPrice { display_name: "GPT-4.5".into(), input: 75.0, output: 150.0, cache_read: 37.5, cache_write: 0.0 }),
            ("gpt-4.1", "OpenAI", ModelPrice { display_name: "GPT-4.1".into(), input: 2.0, output: 8.0, cache_read: 0.5, cache_write: 0.0 }),
            ("gpt-4.1-mini", "OpenAI", ModelPrice { display_name: "GPT-4.1 mini".into(), input: 0.4, output: 1.6, cache_read: 0.1, cache_write: 0.0 }),
            ("o3-pro", "OpenAI", ModelPrice { display_name: "OpenAI o3-pro".into(), input: 20.0, output: 80.0, cache_read: 0.0, cache_write: 0.0 }),
            ("o3", "OpenAI", ModelPrice { display_name: "OpenAI o3".into(), input: 2.0, output: 8.0, cache_read: 0.5, cache_write: 0.0 }),
            ("o3-mini", "OpenAI", ModelPrice { display_name: "OpenAI o3-mini".into(), input: 1.1, output: 4.4, cache_read: 0.55, cache_write: 0.0 }),
            ("o1-mini", "OpenAI", ModelPrice { display_name: "OpenAI o1-mini".into(), input: 3.0, output: 12.0, cache_read: 1.5, cache_write: 0.0 }),
            ("o1", "OpenAI", ModelPrice { display_name: "OpenAI o1".into(), input: 15.0, output: 60.0, cache_read: 7.5, cache_write: 0.0 }),
            ("gpt-4o-mini", "OpenAI", ModelPrice { display_name: "GPT-4o mini".into(), input: 0.15, output: 0.6, cache_read: 0.075, cache_write: 0.0 }),
            ("gpt-4o", "OpenAI", ModelPrice { display_name: "GPT-4o".into(), input: 2.5, output: 10.0, cache_read: 1.25, cache_write: 0.0 }),
            ("gpt-4-turbo", "OpenAI", ModelPrice { display_name: "GPT-4 Turbo".into(), input: 10.0, output: 30.0, cache_read: 5.0, cache_write: 0.0 }),
            ("gpt-4", "OpenAI", ModelPrice { display_name: "GPT-4 (8k)".into(), input: 30.0, output: 60.0, cache_read: 15.0, cache_write: 0.0 }),
            ("gpt-3.5-turbo", "OpenAI", ModelPrice { display_name: "GPT-3.5 Turbo".into(), input: 0.5, output: 1.5, cache_read: 0.25, cache_write: 0.0 }),
            ("codex-auto-review", "OpenAI", ModelPrice { display_name: "Codex Auto Review".into(), input: 2.0, output: 10.0, cache_read: 0.5, cache_write: 0.0 }),

            // ================= 🔵 Google Gemini 系列 =================
            ("gemini-4-neon", "Google Gemini", ModelPrice { display_name: "Gemini 4 Neon".into(), input: 3.0, output: 15.0, cache_read: 0.15, cache_write: 0.0 }),
            ("gemini-4-carbon", "Google Gemini", ModelPrice { display_name: "Gemini 4 Carbon".into(), input: 2.0, output: 10.0, cache_read: 0.1, cache_write: 0.0 }),
            ("gemini-4-argon", "Google Gemini", ModelPrice { display_name: "Gemini 4 Argon".into(), input: 2.0, output: 10.0, cache_read: 0.1, cache_write: 0.0 }),
            ("gemini-4-hydrogen", "Google Gemini", ModelPrice { display_name: "Gemini 4 Hydrogen".into(), input: 1.5, output: 7.5, cache_read: 0.075, cache_write: 0.0 }),
            ("gemini-3.8-flash-high", "Google Gemini", ModelPrice { display_name: "Gemini 3.8 Flash High".into(), input: 0.75, output: 3.75, cache_read: 0.075, cache_write: 0.0 }),
            ("gemini-3.8-flash", "Google Gemini", ModelPrice { display_name: "Gemini 3.8 Flash".into(), input: 0.75, output: 3.75, cache_read: 0.075, cache_write: 0.0 }),
            ("gemini-3.7-flash", "Google Gemini", ModelPrice { display_name: "Gemini 3.7 Flash".into(), input: 0.75, output: 3.75, cache_read: 0.075, cache_write: 0.0 }),
            ("gemini-3.6-flash", "Google Gemini", ModelPrice { display_name: "Gemini 3.6 Flash".into(), input: 0.75, output: 3.75, cache_read: 0.075, cache_write: 0.0 }),
            ("gemini-3.5-flash", "Google Gemini", ModelPrice { display_name: "Gemini 3.5 Flash".into(), input: 1.5, output: 9.0, cache_read: 0.15, cache_write: 0.0 }),
            ("gemini-3.5-flash-lite", "Google Gemini", ModelPrice { display_name: "Gemini 3.5 Flash Lite".into(), input: 0.3, output: 2.5, cache_read: 0.03, cache_write: 0.0 }),
            ("gemini-3.1-pro-preview", "Google Gemini", ModelPrice { display_name: "Gemini 3.1 Pro Preview".into(), input: 2.0, output: 12.0, cache_read: 0.2, cache_write: 0.0 }),
            ("gemini-3.1-flash-lite", "Google Gemini", ModelPrice { display_name: "Gemini 3.1 Flash Lite".into(), input: 0.25, output: 1.5, cache_read: 0.025, cache_write: 0.0 }),
            ("gemini-3-flash-preview", "Google Gemini", ModelPrice { display_name: "Gemini 3 Flash Preview".into(), input: 0.5, output: 3.0, cache_read: 0.05, cache_write: 0.0 }),
            ("gemini-2.5-pro", "Google Gemini", ModelPrice { display_name: "Gemini 2.5 Pro".into(), input: 1.25, output: 10.0, cache_read: 0.125, cache_write: 0.0 }),
            ("gemini-2.5-flash", "Google Gemini", ModelPrice { display_name: "Gemini 2.5 Flash".into(), input: 0.3, output: 2.5, cache_read: 0.03, cache_write: 0.0 }),
            ("gemini-2.5-flash-lite", "Google Gemini", ModelPrice { display_name: "Gemini 2.5 Flash-Lite".into(), input: 0.1, output: 0.4, cache_read: 0.01, cache_write: 0.0 }),
            ("gemini-2.0-flash-lite", "Google Gemini", ModelPrice { display_name: "Gemini 2.0 Flash-Lite".into(), input: 0.075, output: 0.3, cache_read: 0.01875, cache_write: 0.0 }),
            ("gemini-2.0-flash", "Google Gemini", ModelPrice { display_name: "Gemini 2.0 Flash".into(), input: 0.1, output: 0.4, cache_read: 0.025, cache_write: 0.0 }),
            ("gemini-2.0-pro", "Google Gemini", ModelPrice { display_name: "Gemini 2.0 Pro Exp".into(), input: 1.25, output: 5.0, cache_read: 0.3125, cache_write: 0.0 }),
            ("gemini-1.5-pro", "Google Gemini", ModelPrice { display_name: "Gemini 1.5 Pro".into(), input: 1.25, output: 5.0, cache_read: 0.3125, cache_write: 0.0 }),
            ("gemini-1.5-flash-8b", "Google Gemini", ModelPrice { display_name: "Gemini 1.5 Flash-8B".into(), input: 0.0375, output: 0.15, cache_read: 0.01, cache_write: 0.0 }),
            ("gemini-1.5-flash", "Google Gemini", ModelPrice { display_name: "Gemini 1.5 Flash".into(), input: 0.075, output: 0.3, cache_read: 0.01875, cache_write: 0.0 }),

            // ================= 🔴 DeepSeek 系列 =================
            ("deepseek-v4-pro", "DeepSeek", ModelPrice { display_name: "DeepSeek V4 Pro".into(), input: 0.66, output: 1.98, cache_read: 0.022, cache_write: 0.0 }),
            ("deepseek-v4.1-flash", "DeepSeek", ModelPrice { display_name: "DeepSeek V4.1 Flash".into(), input: 0.15, output: 0.6, cache_read: 0.003, cache_write: 0.0 }),
            ("deepseek-v4-flash", "DeepSeek", ModelPrice { display_name: "DeepSeek V4 Flash".into(), input: 0.15, output: 0.6, cache_read: 0.003, cache_write: 0.0 }),
            ("deepseek-v4-flash-vision-exp", "DeepSeek", ModelPrice { display_name: "DeepSeek V4 Flash Vision".into(), input: 0.15, output: 0.6, cache_read: 0.003, cache_write: 0.0 }),
            ("deepseek-reasoner", "DeepSeek", ModelPrice { display_name: "DeepSeek R1 (Reasoner)".into(), input: 0.55, output: 2.19, cache_read: 0.14, cache_write: 0.0 }),
            ("deepseek-chat", "DeepSeek", ModelPrice { display_name: "DeepSeek V3 (Chat)".into(), input: 0.14, output: 0.28, cache_read: 0.014, cache_write: 0.0 }),
            ("deepseek-coder", "DeepSeek", ModelPrice { display_name: "DeepSeek Coder V2".into(), input: 0.14, output: 0.28, cache_read: 0.014, cache_write: 0.0 }),

            // ================= 🟠 阿里通义千问 Qwen 系列 =================
            ("qwen3.8-max", "阿里通义千问", ModelPrice { display_name: "Qwen 3.8 Max".into(), input: 2.0, output: 6.0, cache_read: 0.25, cache_write: 2.5 }),
            ("qwen-3.8-27b", "阿里通义千问", ModelPrice { display_name: "Qwen 3.8 27B".into(), input: 0.3, output: 1.5, cache_read: 0.06, cache_write: 0.0 }),
            ("qwen3.8-flash", "阿里通义千问", ModelPrice { display_name: "Qwen 3.8 Flash".into(), input: 0.15, output: 0.47, cache_read: 0.016, cache_write: 0.2 }),
            ("qwen3.7-max", "阿里通义千问", ModelPrice { display_name: "Qwen 3.7 Max".into(), input: 2.5, output: 7.5, cache_read: 0.5, cache_write: 3.125 }),
            ("qwen3.7-plus", "阿里通义千问", ModelPrice { display_name: "Qwen 3.7 Plus".into(), input: 0.4, output: 1.6, cache_read: 0.08, cache_write: 0.5 }),
            ("qwen3.7-flash", "阿里通义千问", ModelPrice { display_name: "Qwen 3.7 Flash".into(), input: 0.03, output: 0.13, cache_read: 0.006, cache_write: 0.0375 }),
            ("qwen3.6-max-preview", "阿里通义千问", ModelPrice { display_name: "Qwen 3.6 Max Preview".into(), input: 1.3, output: 7.8, cache_read: 0.13, cache_write: 1.625 }),
            ("qwen-3.6-plus", "阿里通义千问", ModelPrice { display_name: "Qwen 3.6 Plus".into(), input: 0.5, output: 3.0, cache_read: 0.05, cache_write: 0.625 }),
            ("qwen3.6-flash", "阿里通义千问", ModelPrice { display_name: "Qwen 3.6 Flash".into(), input: 0.25, output: 1.5, cache_read: 0.025, cache_write: 0.3125 }),
            ("qwen3.5-plus", "阿里通义千问", ModelPrice { display_name: "Qwen 3.5 Plus".into(), input: 0.4, output: 2.4, cache_read: 0.0, cache_write: 0.0 }),
            ("qwen3.5-flash", "阿里通义千问", ModelPrice { display_name: "Qwen 3.5 Flash".into(), input: 0.1, output: 0.4, cache_read: 0.01, cache_write: 0.125 }),
            ("qwen3-max", "阿里通义千问", ModelPrice { display_name: "Qwen3 Max".into(), input: 1.2, output: 6.0, cache_read: 0.0, cache_write: 0.0 }),
            ("qwen3-coder-plus", "阿里通义千问", ModelPrice { display_name: "Qwen3 Coder Plus".into(), input: 1.0, output: 5.0, cache_read: 0.0, cache_write: 0.0 }),
            ("qwen3-coder-flash", "阿里通义千问", ModelPrice { display_name: "Qwen3 Coder Flash".into(), input: 0.3, output: 1.5, cache_read: 0.06, cache_write: 0.375 }),
            ("qwen-max", "阿里通义千问", ModelPrice { display_name: "Qwen Max (旗舰版)".into(), input: 1.6, output: 6.4, cache_read: 0.32, cache_write: 0.0 }),
            ("qwen-plus", "阿里通义千问", ModelPrice { display_name: "Qwen Plus (增强版)".into(), input: 0.4, output: 1.2, cache_read: 0.08, cache_write: 0.5 }),
            ("qwen-flash", "阿里通义千问", ModelPrice { display_name: "Qwen Flash".into(), input: 0.05, output: 0.4, cache_read: 0.01, cache_write: 0.0625 }),
            ("qwen-turbo", "阿里通义千问", ModelPrice { display_name: "Qwen Turbo (高速版)".into(), input: 0.05, output: 0.2, cache_read: 0.01, cache_write: 0.0 }),
            ("qwen-2.5-coder-32b", "阿里通义千问", ModelPrice { display_name: "Qwen 2.5 Coder 32B".into(), input: 0.3, output: 1.5, cache_read: 0.06, cache_write: 0.0 }),
            ("qwen-2.5-coder-7b", "阿里通义千问", ModelPrice { display_name: "Qwen 2.5 Coder 7B".into(), input: 0.1, output: 0.4, cache_read: 0.02, cache_write: 0.0 }),
            ("qwen-2.5-72b", "阿里通义千问", ModelPrice { display_name: "Qwen 2.5 72B".into(), input: 0.5, output: 2.0, cache_read: 0.1, cache_write: 0.0 }),
            ("qwq-32b-preview", "阿里通义千问", ModelPrice { display_name: "QwQ 32B (推理版)".into(), input: 0.4, output: 1.6, cache_read: 0.08, cache_write: 0.0 }),

            // ================= 🌙 月之暗面 Moonshot Kimi 系列 =================
            ("kimi-k3.1-pro-highspeed", "月之暗面 Kimi", ModelPrice { display_name: "Kimi K3.1 Pro Highspeed".into(), input: 4.0, output: 20.0, cache_read: 0.2, cache_write: 4.0 }),
            ("kimi-k3.1-pro", "月之暗面 Kimi", ModelPrice { display_name: "Kimi K3.1 Pro".into(), input: 2.0, output: 10.0, cache_read: 0.2, cache_write: 2.0 }),
            ("kimi-k3", "月之暗面 Kimi", ModelPrice { display_name: "Kimi K3".into(), input: 3.0, output: 15.0, cache_read: 0.3, cache_write: 3.0 }),
            ("kimi-k2.7-code-highspeed", "月之暗面 Kimi", ModelPrice { display_name: "Kimi K2.7 Code HighSpeed".into(), input: 1.9, output: 8.0, cache_read: 0.38, cache_write: 0.0 }),
            ("kimi-k2.7-code", "月之暗面 Kimi", ModelPrice { display_name: "Kimi K2.7 Code (编程)".into(), input: 0.95, output: 4.0, cache_read: 0.19, cache_write: 0.0 }),
            ("kimi-k2.6", "月之暗面 Kimi", ModelPrice { display_name: "Kimi K2.6".into(), input: 0.95, output: 4.0, cache_read: 0.16, cache_write: 0.0 }),
            ("moonshot-v1-128k", "月之暗面 Kimi", ModelPrice { display_name: "Moonshot V1 128K".into(), input: 1.6, output: 8.0, cache_read: 0.2, cache_write: 0.0 }),
            ("moonshot-v1-32k", "月之暗面 Kimi", ModelPrice { display_name: "Moonshot V1 32K".into(), input: 1.2, output: 4.0, cache_read: 0.15, cache_write: 0.0 }),
            ("moonshot-v1-8k", "月之暗面 Kimi", ModelPrice { display_name: "Moonshot V1 8K".into(), input: 0.8, output: 2.5, cache_read: 0.1, cache_write: 0.0 }),

            // ================= ⚡ 智谱 AI (GLM) 系列 =================
            ("glm-5.3", "智谱 GLM", ModelPrice { display_name: "GLM-5.3".into(), input: 1.4, output: 4.4, cache_read: 0.26, cache_write: 0.0 }),
            ("glm-5.3-flash", "智谱 GLM", ModelPrice { display_name: "GLM-5.3 Flash".into(), input: 0.15, output: 0.5, cache_read: 0.03, cache_write: 0.0 }),
            ("glm-5.3-flashx", "智谱 GLM", ModelPrice { display_name: "GLM-5.3 FlashX".into(), input: 0.37, output: 1.25, cache_read: 0.075, cache_write: 0.0 }),
            ("glm-5.2", "智谱 GLM", ModelPrice { display_name: "GLM-5.2".into(), input: 1.4, output: 4.4, cache_read: 0.26, cache_write: 0.0 }),
            ("glm-5.1", "智谱 GLM", ModelPrice { display_name: "GLM-5.1".into(), input: 1.4, output: 4.4, cache_read: 0.26, cache_write: 0.0 }),
            ("glm-5-turbo", "智谱 GLM", ModelPrice { display_name: "GLM-5 Turbo".into(), input: 1.2, output: 4.0, cache_read: 0.24, cache_write: 0.0 }),
            ("glm-5", "智谱 GLM", ModelPrice { display_name: "GLM-5 (智谱旗舰)".into(), input: 1.0, output: 3.2, cache_read: 0.2, cache_write: 0.0 }),
            ("glm-4.7", "智谱 GLM", ModelPrice { display_name: "GLM-4.7".into(), input: 0.6, output: 2.2, cache_read: 0.11, cache_write: 0.0 }),
            ("glm-4.7-flash", "智谱 GLM", ModelPrice { display_name: "GLM-4.7 Flash (免费版)".into(), input: 0.0, output: 0.0, cache_read: 0.0, cache_write: 0.0 }),
            ("glm-4.6", "智谱 GLM", ModelPrice { display_name: "GLM-4.6".into(), input: 0.6, output: 2.2, cache_read: 0.11, cache_write: 0.0 }),
            ("glm-4.5", "智谱 GLM", ModelPrice { display_name: "GLM-4.5".into(), input: 0.6, output: 2.2, cache_read: 0.11, cache_write: 0.0 }),
            ("glm-4-plus", "智谱 GLM", ModelPrice { display_name: "GLM-4 Plus".into(), input: 1.0, output: 3.2, cache_read: 0.2, cache_write: 0.0 }),
            ("glm-4-air", "智谱 GLM", ModelPrice { display_name: "GLM-4 Air".into(), input: 0.2, output: 1.1, cache_read: 0.03, cache_write: 0.0 }),
            ("glm-4-flash", "智谱 GLM", ModelPrice { display_name: "GLM-4 Flash (免费版)".into(), input: 0.0, output: 0.0, cache_read: 0.0, cache_write: 0.0 }),

            // ================= 🚀 xAI Grok 系列 =================
            ("grok-4.7", "xAI Grok", ModelPrice { display_name: "Grok 4.7".into(), input: 2.0, output: 6.0, cache_read: 0.5, cache_write: 0.0 }),
            ("grok-4.6", "xAI Grok", ModelPrice { display_name: "Grok 4.6".into(), input: 2.0, output: 6.0, cache_read: 0.5, cache_write: 0.0 }),
            ("grok-4.5", "xAI Grok", ModelPrice { display_name: "Grok 4.5".into(), input: 2.0, output: 6.0, cache_read: 0.3, cache_write: 0.0 }),
            ("grok-4.3", "xAI Grok", ModelPrice { display_name: "Grok 4.3".into(), input: 1.25, output: 2.5, cache_read: 0.2, cache_write: 0.0 }),
            ("grok-4.20-0309-reasoning", "xAI Grok", ModelPrice { display_name: "Grok 4.20 (Reasoning)".into(), input: 1.25, output: 2.5, cache_read: 0.2, cache_write: 0.0 }),
            ("grok-3-mini", "xAI Grok", ModelPrice { display_name: "Grok 3 Mini (推理轻量)".into(), input: 0.3, output: 0.5, cache_read: 0.03, cache_write: 0.0 }),
            ("grok-3", "xAI Grok", ModelPrice { display_name: "Grok 3 (旗舰思考)".into(), input: 3.0, output: 15.0, cache_read: 0.3, cache_write: 0.0 }),
            ("grok-2-vision", "xAI Grok", ModelPrice { display_name: "Grok 2 Vision (多模态)".into(), input: 2.0, output: 10.0, cache_read: 0.2, cache_write: 0.0 }),
            ("grok-2", "xAI Grok", ModelPrice { display_name: "Grok 2".into(), input: 2.0, output: 10.0, cache_read: 0.2, cache_write: 0.0 }),

            // ================= 🐚 MiniMax 海螺 AI 系列 =================
            ("minimax-m3.1-flash", "MiniMax 海螺", ModelPrice { display_name: "MiniMax M3.1 Flash".into(), input: 0.15, output: 0.6, cache_read: 0.015, cache_write: 0.0 }),
            ("minimax-m3", "MiniMax 海螺", ModelPrice { display_name: "MiniMax M3 (全模态)".into(), input: 0.3, output: 1.2, cache_read: 0.06, cache_write: 0.0 }),
            ("minimax-m2.7-highspeed", "MiniMax 海螺", ModelPrice { display_name: "MiniMax M2.7 Highspeed".into(), input: 0.6, output: 2.4, cache_read: 0.06, cache_write: 0.375 }),
            ("minimax-m2.7", "MiniMax 海螺", ModelPrice { display_name: "MiniMax M2.7".into(), input: 0.3, output: 1.2, cache_read: 0.06, cache_write: 0.375 }),
            ("minimax-m2.5-highspeed", "MiniMax 海螺", ModelPrice { display_name: "MiniMax M2.5 Highspeed".into(), input: 0.6, output: 2.4, cache_read: 0.03, cache_write: 0.375 }),
            ("minimax-m2.5", "MiniMax 海螺", ModelPrice { display_name: "MiniMax M2.5".into(), input: 0.3, output: 1.2, cache_read: 0.03, cache_write: 0.375 }),
            ("minimax-text-01", "MiniMax 海螺", ModelPrice { display_name: "MiniMax Text-01".into(), input: 0.2, output: 1.1, cache_read: 0.04, cache_write: 0.0 }),

            // ================= 🟤 Mistral AI 系列 =================
            ("mistral-large-4", "Mistral AI", ModelPrice { display_name: "Mistral Large 4".into(), input: 0.7, output: 2.1, cache_read: 0.07, cache_write: 0.0 }),
            ("mistral-medium-2604", "Mistral AI", ModelPrice { display_name: "Mistral Medium 3.5".into(), input: 1.5, output: 7.5, cache_read: 0.15, cache_write: 0.0 }),
            ("mistral-small-2603", "Mistral AI", ModelPrice { display_name: "Mistral Small 4".into(), input: 0.15, output: 0.6, cache_read: 0.015, cache_write: 0.0 }),
            ("codestral-2508", "Mistral AI", ModelPrice { display_name: "Codestral 25.08 (代码专家)".into(), input: 0.3, output: 0.9, cache_read: 0.03, cache_write: 0.0 }),
            ("codestral", "Mistral AI", ModelPrice { display_name: "Codestral (代码专家)".into(), input: 0.3, output: 0.9, cache_read: 0.03, cache_write: 0.0 }),
            ("mistral-large", "Mistral AI", ModelPrice { display_name: "Mistral Large".into(), input: 0.7, output: 2.1, cache_read: 0.07, cache_write: 0.0 }),
            ("mistral-small", "Mistral AI", ModelPrice { display_name: "Mistral Small".into(), input: 0.15, output: 0.6, cache_read: 0.015, cache_write: 0.0 }),

            // ================= 🌸 LG EXAONE 系列 =================
            ("k-exaone-v2.5", "LG EXAONE", ModelPrice { display_name: "EXAONE 2.5".into(), input: 0.35, output: 1.05, cache_read: 0.035, cache_write: 0.0 }),
            ("exaone-3.0", "LG EXAONE", ModelPrice { display_name: "EXAONE 3.0".into(), input: 0.35, output: 1.05, cache_read: 0.035, cache_write: 0.0 }),
            ("exaone-3.5", "LG EXAONE", ModelPrice { display_name: "EXAONE 3.5".into(), input: 0.45, output: 1.35, cache_read: 0.045, cache_write: 0.0 }),

            // ================= 🌐 Meta Muse & Llama 系列 =================
            ("muse-wonder-1.0", "Meta Llama", ModelPrice { display_name: "Meta Muse Wonder 1.0".into(), input: 4.0, output: 20.0, cache_read: 0.2, cache_write: 0.0 }),
            ("muse-spark-1.3", "Meta Llama", ModelPrice { display_name: "Meta Muse Spark 1.3".into(), input: 1.25, output: 4.25, cache_read: 0.15, cache_write: 0.0 }),
            ("llama-3.3-70b", "Meta Llama", ModelPrice { display_name: "Llama 3.3 70B Instruct".into(), input: 0.6, output: 0.8, cache_read: 0.1, cache_write: 0.0 }),
            ("llama-3.1-405b", "Meta Llama", ModelPrice { display_name: "Llama 3.1 405B Instruct".into(), input: 2.5, output: 5.0, cache_read: 0.5, cache_write: 0.0 }),
            ("llama-3.1-70b", "Meta Llama", ModelPrice { display_name: "Llama 3.1 70B Instruct".into(), input: 0.6, output: 0.8, cache_read: 0.1, cache_write: 0.0 }),
            ("llama-3.1-8b", "Meta Llama", ModelPrice { display_name: "Llama 3.1 8B Instruct".into(), input: 0.05, output: 0.1, cache_read: 0.01, cache_write: 0.0 }),

            // ================= 🐻 百度文心千帆 ERNIE 系列 =================
            ("ernie-4.0-turbo", "百度文心一言", ModelPrice { display_name: "ERNIE 4.0 Turbo".into(), input: 0.42, output: 1.25, cache_read: 0.15, cache_write: 0.0 }),
            ("ernie-4.0", "百度文心一言", ModelPrice { display_name: "ERNIE 4.0 旗舰".into(), input: 0.56, output: 2.22, cache_read: 0.2, cache_write: 0.0 }),
            ("ernie-speed", "百度文心一言", ModelPrice { display_name: "ERNIE Speed (免费版)".into(), input: 0.0, output: 0.0, cache_read: 0.0, cache_write: 0.0 }),

            // ================= 🐧 腾讯混元 Hunyuan 系列 =================
            ("hunyuan-4", "腾讯混元", ModelPrice { display_name: "Hunyuan 4 Preview (长文旗舰)".into(), input: 0.83, output: 2.5, cache_read: 0.042, cache_write: 0.0 }),
            ("hunyuan-standard", "腾讯混元", ModelPrice { display_name: "Hunyuan Standard (主力版)".into(), input: 0.14, output: 0.55, cache_read: 0.033, cache_write: 0.0 }),
            ("hunyuan-lite", "腾讯混元", ModelPrice { display_name: "Hunyuan Lite (免费版)".into(), input: 0.0, output: 0.0, cache_read: 0.0, cache_write: 0.0 }),

            // ================= 🌟 零一万物 Yi 系列 =================
            ("yi-lightning", "零一万物 Yi", ModelPrice { display_name: "Yi-Lightning (极速旗舰)".into(), input: 0.14, output: 0.14, cache_read: 0.02, cache_write: 0.0 }),
            ("yi-large", "零一万物 Yi", ModelPrice { display_name: "Yi-Large".into(), input: 2.8, output: 2.8, cache_read: 0.5, cache_write: 0.0 }),
            ("yi-medium", "零一万物 Yi", ModelPrice { display_name: "Yi-Medium".into(), input: 0.35, output: 0.35, cache_read: 0.05, cache_write: 0.0 }),

            // ================= 🔮 Cohere 系列 =================
            ("command-a-plus-05-2026", "Cohere", ModelPrice { display_name: "Command A Plus".into(), input: 2.5, output: 10.0, cache_read: 0.0, cache_write: 0.0 }),
            ("command-a-03-2025", "Cohere", ModelPrice { display_name: "Command A".into(), input: 2.5, output: 10.0, cache_read: 0.0, cache_write: 0.0 }),
            ("command-r-plus", "Cohere", ModelPrice { display_name: "Command R+".into(), input: 2.5, output: 10.0, cache_read: 0.5, cache_write: 0.0 }),
            ("command-r7b", "Cohere", ModelPrice { display_name: "Command R7B".into(), input: 0.0375, output: 0.15, cache_read: 0.01, cache_write: 0.0 }),
            ("command-r", "Cohere", ModelPrice { display_name: "Command R".into(), input: 0.15, output: 0.6, cache_read: 0.03, cache_write: 0.0 }),
        ]
    }

    /// 别名与底层客户端标识映射：仅用于精准补算与反查，不污染设置界面的官方展示卡片列表
    pub fn official_aliases() -> &'static [(&'static str, &'static str)] {
        &[
            ("k-exaone-2.5", "k-exaone-v2.5"),
            ("k-exaone", "k-exaone-v2.5"),
            ("exaone-2.5", "k-exaone-v2.5"),
            ("exaone", "k-exaone-v2.5"),
            ("deepseek-flash", "deepseek-v4.1-flash"),
            ("qwen3.6-plus", "qwen-3.6-plus"),
            ("qwen3.8-27b", "qwen-3.8-27b"),
            ("hy4", "hunyuan-4"),
            ("hy4-preview", "hunyuan-4"),
            ("gemini-flash-latest", "gemini-3.8-flash"),
            ("gemini-flash-lite-latest", "gemini-3.5-flash-lite"),
            ("gemini-pro-latest", "gemini-3.1-pro-preview"),
        ]
    }

    #[allow(dead_code)]
    pub fn official_default_pricing() -> HashMap<String, ModelPrice> {
        let mut map: HashMap<String, ModelPrice> = Self::official_pricing_list()
            .into_iter()
            .map(|(id, _provider, p)| (id.to_string(), p))
            .collect();

        for (alias, canonical) in Self::official_aliases() {
            if let Some(target) = map.get(*canonical).cloned() {
                map.entry(alias.to_string()).or_insert(target);
            }
        }

        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_currency_formatting() {
        let mut cfg = HudConfig::default();
        assert_eq!(cfg.currency, "USD");
        assert!(!cfg.is_cny());
        assert_eq!(cfg.format_cost(10.0), "$10.00");
        assert_eq!(cfg.format_secondary_cost(10.0), "(¥72.5)");

        cfg.currency = "CNY".to_string();
        assert!(cfg.is_cny());
        assert_eq!(cfg.format_cost(10.0), "¥72.50");
        assert_eq!(cfg.format_secondary_cost(10.0), "($10.00)");
    }

    #[test]
    fn test_currency_serialization_backward_compat() {
        let json_old = r#"{"view_mode":"cost","opacity":0.9,"always_on_top":true,"mini_mode":false,"visible_tools":{},"custom_pricing":{}}"#;
        let cfg: HudConfig = serde_json::from_str(json_old).unwrap();
        assert_eq!(cfg.currency, "USD");
        assert_eq!(cfg.usd_to_cny_rate, 7.25);
        assert!(cfg.auto_fetch_rate);
        assert!(cfg.auto_fetch_pricing);
        assert!(cfg.last_pricing_fetch_time.is_none());
        assert_eq!(cfg.language, "zh");
        assert_eq!(cfg.daily_budget_usd, 0.0);
        assert!(cfg.hud_pos.is_none());
    }

    #[test]
    fn test_latest_2026_models_pricing_lookup() {
        let neon = HudConfig::official_price_exact("gemini-4-neon").expect("Gemini 4 Neon 应收录");
        assert_eq!((neon.input, neon.output), (3.0, 15.0));

        let astra62 = HudConfig::official_price_exact("openai/gpt-6.2-astra").expect("GPT-6.2 Astra 应收录");
        assert_eq!((astra62.input, astra62.output, astra62.cache_write), (8.0, 40.0, 10.0));
        let astra63 = HudConfig::official_price_exact("gpt-6.3-astra").expect("GPT-6.3 Astra 应收录");
        assert_eq!((astra63.input, astra63.output, astra63.cache_write), (8.0, 40.0, 10.0));

        let haiku55 = HudConfig::official_price_exact("claude-haiku-5.5").expect("点号写法应精确命中");
        assert_eq!((haiku55.input, haiku55.output), (0.1, 0.5));

        let grok47 = HudConfig::official_price_exact("grok-4.7").expect("Grok 4.7 应收录");
        assert_eq!((grok47.input, grok47.output), (2.0, 6.0));
    }

    #[test]
    fn test_fable_5_2_price_and_exact_lookup() {
        let p = HudConfig::official_price_exact("claude-fable-5-2").expect("Fable 5.2 应在内置单价表中");
        assert_eq!((p.input, p.output, p.cache_read, p.cache_write), (8.0, 40.0, 0.2, 10.0));
        // 带 provider 前缀同样命中；不在表中的变体不做模糊匹配
        assert!(HudConfig::official_price_exact("anthropic/claude-fable-5-2").is_some());
        assert!(HudConfig::official_price_exact("claude-fable-5-2-preview").is_none());
        // 按长名称优先的模糊匹配不会把 5.2 误判为 Fable 5
        assert_eq!(HudConfig::default().get_model_price("claude-fable-5-2").display_name, "Claude Fable 5.2");
    }

    #[test]
    fn test_opencode_models_pricing_and_exact_lookup() {
        // 1. EXAONE (k-exaone_v2.5 / K-EXAONE 2.5)
        let exaone = HudConfig::official_price_exact("k-exaone_v2.5").expect("k-exaone_v2.5 应被识别");
        assert_eq!((exaone.input, exaone.output), (0.35, 1.05));
        assert_eq!(exaone.display_name, "EXAONE 2.5");

        // 2. DeepSeek V4.1 Flash
        let ds = HudConfig::official_price_exact("deepseek-v4.1-flash").expect("deepseek-v4.1-flash 应被识别");
        assert_eq!((ds.input, ds.output), (0.15, 0.6));

        // 3. GLM-5.3 Flash
        let glm = HudConfig::official_price_exact("glm-5.3-flash").expect("glm-5.3-flash 应被识别");
        assert_eq!((glm.input, glm.output), (0.15, 0.5));

        // 4. Qwen 3.6 Plus & Qwen 3.8 27B
        let qwen36 = HudConfig::official_price_exact("qwen3.6-plus").expect("qwen3.6-plus 应被识别");
        assert_eq!((qwen36.input, qwen36.output), (0.5, 3.0));
        let qwen38 = HudConfig::official_price_exact("qwen3.8-27b").expect("qwen3.8-27b 应被识别");
        assert_eq!((qwen38.input, qwen38.output), (0.3, 1.5));
    }

    #[test]
    fn test_effective_cost_rules() {
        let mut cfg = HudConfig::default();
        let u = Usage { input: 1_000_000, output: 1_000_000, cache_read: 1_000_000, cache_write: 1_000_000 };
        // 数据源未计价 + 内置表收录 → 按内置单价补算 (8 + 40 + 0.2 + 10)
        assert!((cfg.effective_cost("claude-fable-5-2", 0.0, u) - 58.2).abs() < 1e-9);
        // 数据源已计价 → 原样沿用
        assert_eq!(cfg.effective_cost("claude-fable-5-2", 12.34, u), 12.34);
        // 未收录的模型不补算
        assert_eq!(cfg.effective_cost("some-unknown-model", 0.0, u), 0.0);
        // 内置单价仅为估算值的模型不补算
        assert_eq!(cfg.effective_cost("codex-auto-review", 0.0, u), 0.0);
        // 自定义单价优先于数据源金额
        cfg.custom_pricing.insert("claude-fable-5-2".into(), ModelPrice { display_name: "x".into(), input: 1.0, output: 1.0, cache_read: 0.0, cache_write: 0.0 });
        assert!((cfg.effective_cost("claude-fable-5-2", 12.34, u) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn test_budget_ratio() {
        let mut cfg = HudConfig::default();
        assert!(cfg.budget_ratio(5.0).is_none());
        cfg.daily_budget_usd = 20.0;
        assert_eq!(cfg.budget_ratio(5.0), Some(0.25));
        assert_eq!(cfg.budget_ratio(30.0), Some(1.5));

        assert!(cfg.monthly_budget_ratio(100.0).is_none());
        cfg.monthly_budget_usd = 200.0;
        assert_eq!(cfg.monthly_budget_ratio(50.0), Some(0.25));
    }

    #[test]
    fn test_cache_savings_unpriced_and_new_fields_compat() {
        let cfg = HudConfig::default();
        // claude-fable-5-2: input=8.0, cache_read=0.2 -> diff 7.8 per 1M
        let saved = cfg.cache_savings_usd("claude-fable-5-2", 1_000_000);
        assert!((saved - 7.8).abs() < 1e-9);
        assert_eq!(cfg.cache_savings_usd("claude-fable-5-2", 0), 0.0);

        assert!(cfg.is_unpriced("unknown-private-model-v9", 0.0));
        assert!(!cfg.is_unpriced("unknown-private-model-v9", 0.12));
        assert!(!cfg.is_unpriced("claude-fable-5-2", 0.0));
        assert!(!cfg.is_unpriced("gemini-4-hydrogen-tiered-high", 0.0));
        assert!((cfg.effective_cost("gemini-4-hydrogen-tiered-high", 0.0, Usage { input: 1_000_000, output: 1_000_000, cache_read: 0, cache_write: 0 }) - 9.0).abs() < 1e-9);
        assert!(!cfg.hover_expand_flyout);

        let legacy_json = r#"{"view_mode":"cost","opacity":0.9,"always_on_top":true,"mini_mode":false,"visible_tools":{},"custom_pricing":{}}"#;
        let parsed: HudConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.monthly_budget_usd, 0.0);
        assert_eq!(parsed.spike_alert_usd, 0.0);
        assert!(parsed.global_hotkeys_enabled);
        assert!(parsed.edge_snap);
        assert!(!parsed.hover_expand_flyout);
        assert!(parsed.auto_check_update);
        assert!(parsed.skipped_update_version.is_none());
        assert!(parsed.last_update_check_ts.is_none());
        assert_eq!(parsed.resolved_dock_position(), "top_center");
        assert_eq!(parsed.resolved_total_scope(), "all");
        assert!((parsed.clamped_flyout_height() - 330.0).abs() < 1e-6);

        let mut custom = parsed.clone();
        custom.flyout_height = 999.0;
        assert_eq!(custom.clamped_flyout_height(), 720.0);
        custom.flyout_height = 50.0;
        assert_eq!(custom.clamped_flyout_height(), 200.0);
    }

    #[test]
    fn test_custom_exchange_rate() {
        let mut cfg = HudConfig::default();
        cfg.usd_to_cny_rate = 6.68;
        cfg.currency = "CNY".to_string();
        assert_eq!(cfg.format_cost(10.0), "¥66.80");
        assert_eq!(cfg.format_secondary_cost(10.0), "($10.00)");
    }

    #[test]
    fn test_app_dir_and_paths() {
        let dir = HudConfig::app_dir();
        assert!(dir.is_absolute());
        assert!(dir.ends_with(".ai-token-hud"));
        assert!(dir.exists(), "app_dir 应当在调用后自动创建或已存在");

        let cfg_path = HudConfig::config_path();
        assert_eq!(cfg_path, dir.join("config.json"));
    }
}
