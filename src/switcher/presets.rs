use super::SwitchTool;

/// 国产大模型官方直连快捷模板
#[derive(Debug, Clone, Copy)]
pub struct DomesticPreset {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
    pub kimi_type: &'static str,
    pub openclaw_api: &'static str,
}

pub fn presets_for_tool(tool: SwitchTool) -> Vec<DomesticPreset> {
    match tool {
        SwitchTool::Claude => vec![
            DomesticPreset {
                id: "deepseek",
                label_zh: "DeepSeek",
                label_en: "DeepSeek",
                base_url: "https://api.deepseek.com/anthropic",
                default_model: "deepseek-chat",
                kimi_type: "anthropic",
                openclaw_api: "anthropic-messages",
            },
            DomesticPreset {
                id: "glm",
                label_zh: "智谱 GLM",
                label_en: "Zhipu GLM",
                base_url: "https://open.bigmodel.cn/api/anthropic",
                default_model: "glm-4.7",
                kimi_type: "anthropic",
                openclaw_api: "anthropic-messages",
            },
            DomesticPreset {
                id: "kimi",
                label_zh: "Kimi Coding",
                label_en: "Kimi Coding",
                base_url: "https://api.kimi.com/coding/",
                default_model: "kimi-for-coding",
                kimi_type: "kimi",
                openclaw_api: "anthropic-messages",
            },
            DomesticPreset {
                id: "minimax",
                label_zh: "MiniMax",
                label_en: "MiniMax",
                base_url: "https://api.minimaxi.com/anthropic",
                default_model: "MiniMax-M2.5",
                kimi_type: "anthropic",
                openclaw_api: "anthropic-messages",
            },
            DomesticPreset {
                id: "bailian",
                label_zh: "阿里百炼",
                label_en: "Bailian",
                base_url: "https://dashscope.aliyuncs.com/apps/anthropic",
                default_model: "qwen3-coder-plus",
                kimi_type: "anthropic",
                openclaw_api: "anthropic-messages",
            },
        ],
        SwitchTool::Gemini => vec![
            DomesticPreset {
                id: "siliconflow",
                label_zh: "硅基流动",
                label_en: "SiliconFlow",
                base_url: "https://api.siliconflow.cn/v1",
                default_model: "deepseek-ai/DeepSeek-V3",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
            DomesticPreset {
                id: "bailian",
                label_zh: "阿里百炼",
                label_en: "Bailian",
                base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
                default_model: "qwen3-coder-plus",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
        ],
        SwitchTool::Codex
        | SwitchTool::OpenCode
        | SwitchTool::Qwen
        | SwitchTool::Kimi
        | SwitchTool::IFlow
        | SwitchTool::CodeBuddy
        | SwitchTool::OpenClaw => vec![
            DomesticPreset {
                id: "deepseek",
                label_zh: "DeepSeek",
                label_en: "DeepSeek",
                base_url: "https://api.deepseek.com/v1",
                default_model: "deepseek-chat",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
            DomesticPreset {
                id: "glm",
                label_zh: "智谱 GLM",
                label_en: "Zhipu GLM",
                base_url: "https://open.bigmodel.cn/api/paas/v4",
                default_model: "glm-4.7",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
            DomesticPreset {
                id: "kimi",
                label_zh: "Kimi / 月之暗面",
                label_en: "Kimi / Moonshot",
                base_url: if tool == SwitchTool::Kimi {
                    "https://api.kimi.com/coding/v1"
                } else {
                    "https://api.moonshot.cn/v1"
                },
                default_model: if tool == SwitchTool::Kimi {
                    "kimi-for-coding"
                } else {
                    "kimi-k2.5"
                },
                kimi_type: if tool == SwitchTool::Kimi {
                    "kimi"
                } else {
                    "openai_legacy"
                },
                openclaw_api: "openai-completions",
            },
            DomesticPreset {
                id: "minimax",
                label_zh: "MiniMax",
                label_en: "MiniMax",
                base_url: "https://api.minimaxi.com/v1",
                default_model: "MiniMax-M2.5",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
            DomesticPreset {
                id: "bailian",
                label_zh: "阿里百炼",
                label_en: "Bailian",
                base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
                default_model: "qwen3-coder-plus",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
            DomesticPreset {
                id: "siliconflow",
                label_zh: "硅基流动",
                label_en: "SiliconFlow",
                base_url: "https://api.siliconflow.cn/v1",
                default_model: "deepseek-ai/DeepSeek-V3",
                kimi_type: "openai_legacy",
                openclaw_api: "openai-completions",
            },
        ],
    }
}
