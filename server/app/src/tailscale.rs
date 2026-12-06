//! Tailscale 연동: `tailscale status --json`에서 이 PC의 Tailnet 주소(MagicDNS)와 로그인 계정을 찾아
//! `guard`의 허용 목록에 넣는다. 서버가 Tailscale보다 먼저 켜질 수 있어 찾을 때까지 다시 시도한다.

use std::{path::PathBuf, sync::Arc, time::Duration};

use api::{Tailnet, TailnetSlot};
use serde::Deserialize;
use web_push::WebPushClient;

use crate::config::RemoteConfig;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
/// 아직 찾지 못했을 때 다시 묻는 간격.
const RETRY_PERIOD: Duration = Duration::from_secs(60);
/// 찾은 뒤에도 가끔 다시 물어 이름·계정 변경을 따라간다.
const REFRESH_PERIOD: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    #[serde(default)]
    backend_state: String,
    #[serde(rename = "Self")]
    me: Option<Peer>,
    #[serde(default)]
    user: std::collections::HashMap<String, User>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Peer {
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "UserID", default)]
    user_id: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    #[serde(default)]
    login_name: String,
}

/// 이 PC의 Tailnet 주소와 로그인 계정. Tailscale이 꺼져 있거나 로그아웃 상태면 `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SelfInfo {
    host: String,
    login: Option<String>,
}

fn parse_status(json: &str) -> Option<SelfInfo> {
    let status: Status = serde_json::from_str(json).ok()?;
    if status.backend_state != "Running" {
        return None;
    }
    let me = status.me?;
    let host = me.dns_name.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let login = status
        .user
        .get(&me.user_id.to_string())
        .map(|user| user.login_name.clone())
        .filter(|login| !login.is_empty());
    Some(SelfInfo { host, login })
}

/// PATH에 없으면(설치 직후 이미 떠 있던 프로세스 등) 기본 설치 위치를 쓴다.
fn tailscale_program() -> PathBuf {
    #[cfg(windows)]
    {
        let installed = PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe");
        if installed.is_file() {
            return installed;
        }
    }
    PathBuf::from("tailscale")
}

async fn query() -> Option<SelfInfo> {
    let mut command = tokio::process::Command::new(tailscale_program());
    command
        .args(["status", "--json"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    // 트레이 앱(Tauri)에서 콘솔 창이 깜빡이지 않게 한다.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let output = tokio::time::timeout(COMMAND_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_status(&String::from_utf8_lossy(&output.stdout))
}

/// 설정과 감지 결과로 허용할 Tailnet을 정한다. 허용 계정을 정할 수 없으면 아무도 허용하지 않는다.
fn resolve(remote: &RemoteConfig, detected: Option<&SelfInfo>) -> Option<Tailnet> {
    let host = remote
        .public_host
        .clone()
        .or_else(|| detected.map(|info| info.host.clone()))?;
    let users = if remote.tailscale_users.is_empty() {
        detected
            .and_then(|info| info.login.clone())
            .into_iter()
            .collect()
    } else {
        remote.tailscale_users.clone()
    };
    Some(Tailnet { host, users })
}

/// Tailnet 주소를 찾아 `slot`을 채우고, VAPID 연락처를 따로 정하지 않았으면 그 주소로 맞춘다. 끝나지 않는다.
pub async fn watch(remote: RemoteConfig, slot: TailnetSlot, push: Option<Arc<WebPushClient>>) {
    loop {
        let detected = query().await;
        let resolved = resolve(&remote, detected.as_ref());
        let changed = {
            let mut current = slot
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let changed = resolved.is_some() && *current != resolved;
            if changed {
                current.clone_from(&resolved);
            }
            changed
        };
        if changed && let Some(tailnet) = &resolved {
            if tailnet.users.is_empty() {
                tracing::warn!(host = %tailnet.host, "tailnet found but no allowed user; set AGENT_TAILSCALE_USERS");
            } else {
                tracing::info!(
                    url = %tailnet.origin(),
                    users = ?tailnet.users,
                    "remote access via `tailscale serve --bg http://127.0.0.1:<port>`"
                );
            }
            if remote.vapid_subject.is_none()
                && let Some(push) = &push
            {
                push.set_subject(tailnet.origin());
            }
        }
        let found = slot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        tokio::time::sleep(if found { REFRESH_PERIOD } else { RETRY_PERIOD }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"{
        "BackendState": "Running",
        "Self": { "DNSName": "YJ.taild5486a.ts.net.", "UserID": 744 },
        "User": { "744": { "LoginName": "me@example.com" }, "1": { "LoginName": "other@example.com" } },
        "CertDomains": ["yj.taild5486a.ts.net"]
    }"#;

    fn remote() -> RemoteConfig {
        RemoteConfig {
            public_host: None,
            tailscale_users: Vec::new(),
            web_dist: None,
            vapid_file: PathBuf::from("vapid.json"),
            vapid_subject: None,
        }
    }

    #[test]
    fn reads_the_host_and_login_from_tailscale_status() {
        let info = parse_status(STATUS).unwrap();
        assert_eq!(info.host, "yj.taild5486a.ts.net");
        assert_eq!(info.login.as_deref(), Some("me@example.com"));
        assert_eq!(
            resolve(&remote(), Some(&info)),
            Some(Tailnet {
                host: "yj.taild5486a.ts.net".into(),
                users: vec!["me@example.com".into()],
            })
        );
        assert!(parse_status(&STATUS.replace("Running", "Stopped")).is_none());
        assert!(parse_status("not json").is_none());
    }

    #[test]
    fn configured_values_win_over_detection() {
        let info = parse_status(STATUS).unwrap();
        let configured = RemoteConfig {
            public_host: Some("peter.example.ts.net".into()),
            tailscale_users: vec!["a@example.com".into(), "b@example.com".into()],
            ..remote()
        };
        let tailnet = resolve(&configured, Some(&info)).unwrap();
        assert_eq!(tailnet.host, "peter.example.ts.net");
        assert_eq!(tailnet.users, ["a@example.com", "b@example.com"]);
        // 설정한 주소는 Tailscale을 못 찾아도 쓰고, 계정을 모르면 아무도 허용하지 않는다.
        let alone = resolve(
            &RemoteConfig {
                public_host: Some("peter.example.ts.net".into()),
                ..remote()
            },
            None,
        )
        .unwrap();
        assert!(alone.users.is_empty());
        assert!(resolve(&remote(), None).is_none());
    }
}
