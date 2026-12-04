//! 에이전트 전용 `CODEX_HOME`. 사용자의 `~/.codex` 설정(플러그인, MCP, 메모리, 지침)이 섞이지 않게 분리한다.

use std::{io, path::Path};

/// 서버를 시작할 때마다 덮어쓰는 Codex 설정. 우리 도구만 쓰도록 Codex 내장 기능을 끈다.
const CONFIG: &str = r#"# 에이전트 서버가 관리하는 설정입니다. 서버가 시작할 때마다 덮어씁니다.
approval_policy = "on-request"
sandbox_mode = "read-only"
web_search = "disabled"

[features]
shell_tool = false
unified_exec = false
apps = false
plugins = false
computer_use = false
browser_use = false
browser_use_external = false
in_app_browser = false
multi_agent = false
memories = false
image_generation = false
view_image = false
sleep_tool = false
hooks = false
goals = false
tool_suggest = false
skill_search = false
"#;

/// 스레드 작업 디렉터리. 비어 있어 프로젝트 지침(AGENTS.md)이 읽히지 않는다.
pub const WORKSPACE_DIR: &str = "workspace";

pub fn prepare(home: &Path) -> io::Result<()> {
    std::fs::create_dir_all(home.join(WORKSPACE_DIR))?;
    std::fs::write(home.join("config.toml"), CONFIG)
}

/// `AGENT_MODEL`을 지정하지 않았을 때 쓸 Codex 기본 모델.
/// `CODEX_HOME/models_cache.json`에 `default_model`이 없으면 계정에서 지원하는 첫 공개(`visibility: "list"`) 모델로 폴백한다.
pub fn resolve_default_model(home: &Path, default_model: &str) -> String {
    let cache_path = home.join("models_cache.json");
    let Ok(raw) = std::fs::read_to_string(&cache_path) else {
        return default_model.to_owned();
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return default_model.to_owned();
    };
    let Some(models) = parsed.get("models").and_then(|v| v.as_array()) else {
        return default_model.to_owned();
    };
    if models
        .iter()
        .any(|m| m.get("slug").and_then(|s| s.as_str()) == Some(default_model))
    {
        return default_model.to_owned();
    }
    let fallback = models
        .iter()
        .find(|m| {
            m.get("visibility").and_then(|v| v.as_str()) == Some("list")
                && m.get("slug").and_then(|s| s.as_str()).is_some()
        })
        .or_else(|| {
            models
                .iter()
                .find(|m| m.get("slug").and_then(|s| s.as_str()).is_some())
        })
        .and_then(|m| m.get("slug").and_then(|s| s.as_str()));
    match fallback {
        Some(slug) => {
            tracing::warn!(
                default = default_model,
                fallback = slug,
                "default Codex model is not in models_cache.json; using account-supported model"
            );
            slug.to_owned()
        }
        None => default_model.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_default_model;

    #[test]
    fn falls_back_to_first_listed_model_when_default_missing() {
        let dir = std::env::temp_dir().join(format!("codex-home-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("models_cache.json"),
            r#"{"models":[{"slug":"hidden-1","visibility":"hide"},{"slug":"gpt-6-luna","visibility":"list"}]}"#,
        )
        .unwrap();
        assert_eq!(resolve_default_model(&dir, "gpt-6.1-terra"), "gpt-6-luna");
        assert_eq!(resolve_default_model(&dir, "gpt-6-luna"), "gpt-6-luna");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
