use std::path::PathBuf;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub color: String,
    pub detected: bool,
    pub detected_path: Option<String>,
}

pub struct ToolDetector;

impl ToolDetector {
    pub fn scan_installed_tools() -> Vec<ToolInfo> {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let config_dir = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
        let data_local_dir = dirs::data_local_dir().unwrap_or_else(|| home.join(".local").join("share"));
        Self::scan_installed_tools_in(&home, &config_dir, &data_local_dir)
    }

    pub(crate) fn scan_installed_tools_in(
        home: &std::path::Path,
        config_dir: &std::path::Path,
        data_local_dir: &std::path::Path,
    ) -> Vec<ToolInfo> {

        #[allow(unused_mut)]
        let mut cursor_paths = vec![
            home.join(".cursor"),
            config_dir.join("Cursor"),
            data_local_dir.join("cursor"),
        ];
        #[cfg(target_os = "windows")]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                cursor_paths.push(PathBuf::from(appdata).join("Cursor"));
            }
            if let Ok(localappdata) = std::env::var("LOCALAPPDATA") {
                cursor_paths.push(PathBuf::from(localappdata).join("Programs").join("cursor"));
            }
        }
        #[cfg(target_os = "linux")]
        {
            cursor_paths.push(PathBuf::from("/usr/share/cursor"));
            cursor_paths.push(PathBuf::from("/opt/cursor"));
        }

        #[allow(unused_mut)]
        let mut copilot_paths = vec![
            home.join(".copilot"),
            home.join(".config").join("github-copilot"),
            config_dir.join("github-copilot"),
            data_local_dir.join("github-copilot"),
        ];
        #[cfg(target_os = "windows")]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                copilot_paths.push(PathBuf::from(appdata).join("GitHub Copilot"));
            }
            if let Ok(localappdata) = std::env::var("LOCALAPPDATA") {
                copilot_paths.push(PathBuf::from(localappdata).join("github-copilot"));
            }
        }

        let defs = vec![
            (
                "claude",
                "Claude Code",
                "#f59e0b",
                vec![
                    home.join(".claude"),
                    home.join(".claude.json"),
                    config_dir.join("claude"),
                ],
            ),
            (
                "agy",
                "Google Antigravity",
                "#38bdf8",
                vec![
                    home.join(".gemini").join("antigravity"),
                    home.join(".gemini").join("antigravity-cli"),
                ],
            ),
            (
                "gemini",
                "Gemini CLI",
                "#60a5fa",
                vec![
                    home.join(".gemini").join("tmp"),
                    home.join(".gemini").join("projects.json"),
                    home.join(".gemini").join(".env"),
                ],
            ),
            (
                "cursor",
                "Cursor",
                "#c084fc",
                cursor_paths,
            ),
            (
                "codex",
                "OpenAI Codex",
                "#10b981",
                vec![home.join(".codex")],
            ),
            (
                "copilot",
                "GitHub Copilot",
                "#6366f1",
                copilot_paths,
            ),
            (
                "aider",
                "Aider",
                "#f43f5e",
                vec![home.join(".aider"), home.join(".aider.conf.yml")],
            ),
            (
                "cline",
                "Cline",
                "#06b6d4",
                vec![home.join(".cline")],
            ),
            (
                "continue",
                "Continue.dev",
                "#8b5cf6",
                vec![home.join(".continue")],
            ),
            (
                "opencode",
                "OpenCode",
                "#ec4899",
                vec![
                    home.join(".opencode"),
                    home.join(".local").join("share").join("opencode"),
                    home.join(".config").join("opencode"),
                    data_local_dir.join("opencode"),
                    config_dir.join("opencode"),
                ],
            ),
            (
                "dsh",
                "DeepSeek Harness",
                "#3b82f6",
                vec![
                    home.join(".dsh").join("sessions"),
                    home.join(".dsh").join("storages"),
                ],
            ),
        ];

        let mut results = Vec::new();
        for (id, name, color, check_paths) in defs {
            let mut detected = false;
            let mut detected_path = None;

            for p in check_paths {
                if p.exists() {
                    detected = true;
                    detected_path = Some(p.to_string_lossy().to_string());
                    break;
                }
            }
            if id == "gemini" && !detected {
                let settings_path = home.join(".gemini").join("settings.json");
                if crate::switcher::gemini::GeminiSwitcher::has_gemini_cli_auth_settings(&settings_path) {
                    detected = true;
                    detected_path = Some(settings_path.to_string_lossy().to_string());
                }
            }

            results.push(ToolInfo {
                id: id.to_string(),
                name: name.to_string(),
                color: color.to_string(),
                detected,
                detected_path,
            });
        }

        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_detector_isolates_antigravity_and_gemini_cli() {
        let base = std::env::temp_dir().join(format!("ai_token_hud_detector_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let home = base.join("home");
        let cfg = base.join("cfg");
        let local = base.join("local");
        fs::create_dir_all(home.join(".gemini").join("antigravity")).unwrap();

        let tools = ToolDetector::scan_installed_tools_in(&home, &cfg, &local);
        let agy = tools.iter().find(|t| t.id == "agy").unwrap();
        let gemini = tools.iter().find(|t| t.id == "gemini").unwrap();
        assert!(agy.detected, "Antigravity dir should detect agy");
        assert!(!gemini.detected, "Antigravity-only .gemini dir must NOT detect gemini");

        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".gemini").join("tmp")).unwrap();
        let tools2 = ToolDetector::scan_installed_tools_in(&home, &cfg, &local);
        let agy2 = tools2.iter().find(|t| t.id == "agy").unwrap();
        let gemini2 = tools2.iter().find(|t| t.id == "gemini").unwrap();
        assert!(!agy2.detected, "Gemini-CLI-only .gemini dir must NOT detect agy");
        assert!(gemini2.detected, ".gemini/tmp should detect gemini");

        let _ = fs::remove_dir_all(&base);
    }
}
