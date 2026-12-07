//! 하드코딩된 파괴적 작업 금지 및 Tier 3 Rust 패치 안전 가드.

use std::collections::BTreeSet;

/// 어떠한 셀프힐링 단계에서도 절대 허용하지 않는 파괴적 패턴.
const FORBIDDEN_PATTERNS: &[(&str, &str)] = &[
    ("adb uninstall", "앱 제거(adb uninstall)는 금지됩니다"),
    ("adb install", "앱 재설치(adb install)는 금지됩니다"),
    ("pm clear", "앱 저장 데이터 초기화(pm clear)는 금지됩니다"),
    ("apktool", "APK 재패키징은 금지됩니다"),
    ("repackage", "앱 재패키징은 금지됩니다"),
    ("drop table", "DB 테이블 삭제는 금지됩니다"),
    ("truncate table", "DB 초기화는 금지됩니다"),
    ("delete from schedules", "예약 DB 삭제는 금지됩니다"),
    ("delete from sessions", "세션 DB 삭제는 금지됩니다"),
    ("rm -rf", "파괴적 삭제(rm -rf)는 금지됩니다"),
    ("agent.db", "세션 DB 파일 조작은 금지됩니다"),
    (
        "inflation-rpg-journal.md",
        "진행 저널 삭제·덮어쓰기는 금지됩니다",
    ),
];

/// 프롬프트·명령·diff 텍스트에 파괴적 작업 패턴이 섞여 있는지 검사한다.
pub fn check_text_safety(label: &str, text: &str) -> Result<(), String> {
    let lowered = text.to_ascii_lowercase();
    for (needle, reason) in FORBIDDEN_PATTERNS {
        if lowered.contains(needle) {
            return Err(format!("{label} 안전 가드 거부: {reason}"));
        }
    }
    Ok(())
}

/// Tier 3 Rust 패치가 수정한 파일 목록을 검증하고, 포맷할 크레이트 이름을 추출한다.
/// 허용 경로: `server/`(단 `self-heal/src/guard.rs` 자체 수정 금지), `playbooks/`.
/// 테스트 중 자동 생성되는 `web/src/shared/types/`는 호출자가 사전에 복원한다.
pub fn validate_rust_patch_paths(paths: &[String]) -> Result<Vec<String>, String> {
    if paths.is_empty() {
        return Err("Rust 패치에 변경된 파일이 없습니다.".into());
    }
    let mut crates = BTreeSet::new();
    for raw in paths {
        let norm = raw.replace('\\', "/");
        if norm.ends_with(".env") || norm.contains("/.env") {
            return Err(format!("비밀 설정 파일(`{norm}`) 수정은 금지됩니다."));
        }
        if norm.starts_with("scripts/") {
            return Err(format!(
                "슈퍼바이저 스크립트(`{norm}`) 자동 수정은 금지됩니다."
            ));
        }
        if norm == "server/self-heal/src/guard.rs" {
            return Err(
                "안전 가드(`server/self-heal/src/guard.rs`) 자동 수정은 금지됩니다.".into(),
            );
        }
        if norm.starts_with("server/") {
            let mut parts = norm.split('/');
            let _ = parts.next(); // "server"
            if let Some(sub) = parts.next()
                && !matches!(sub, "Cargo.toml" | "Cargo.lock" | "target" | ".cargo")
            {
                crates.insert(sub.to_owned());
            }
        } else if norm.starts_with("playbooks/") {
            // 플레이북 보완 허용
        } else {
            return Err(format!(
                "허용되지 않은 경로(`{norm}`)가 변경되었습니다(허용: server/, playbooks/)."
            ));
        }
    }
    Ok(crates.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_destructive_actions() {
        assert!(check_text_safety("diff", "adb uninstall air.infurerpgkuesuto").is_err());
        assert!(check_text_safety("diff", "pm clear air.infurerpgkuesuto").is_err());
        assert!(check_text_safety("diff", "DROP TABLE sessions;").is_err());
        assert!(check_text_safety("diff", "let x = game.press((540, 780));").is_ok());
    }

    #[test]
    fn validates_rust_patch_paths_and_extracts_crates() {
        let crates = validate_rust_patch_paths(&[
            "server/inflation-rpg/src/shop.rs".into(),
            "server/inflation-rpg/src/parse.rs".into(),
            "playbooks/inflation-rpg-controls.md".into(),
        ])
        .unwrap();
        assert_eq!(crates, vec!["inflation-rpg".to_owned()]);

        assert!(validate_rust_patch_paths(&["scripts/peter-supervisor.ps1".into()]).is_err());
        assert!(validate_rust_patch_paths(&["server/self-heal/src/guard.rs".into()]).is_err());
        assert!(validate_rust_patch_paths(&[".env".into()]).is_err());
        assert!(validate_rust_patch_paths(&["web/src/App.tsx".into()]).is_err());
    }
}
