//! 저장·추적하기 전에 글에서 키·토큰처럼 보이는 값을 가린다. 알려진 모양과 `이름=값` 꼴만 잡으므로
//! 완전하지 않다.

use std::{borrow::Cow, sync::LazyLock};

use regex::Regex;

const MASK: &str = "[비밀값 가림]";

/// (패턴, 바꿀 글). 앞 묶음(`$1`)은 이름처럼 남겨 둘 부분이다.
static PATTERNS: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
    let whole = [
        // 비공개 키 블록
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
        // OpenAI·Anthropic·Langfuse
        r"\b(?:sk|pk|rk)-(?:lf-|ant-|proj-)?[A-Za-z0-9_\-]{16,}",
        // GitHub, Slack, AWS, Google, Hugging Face
        r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})",
        r"\bxox[abprs]-[A-Za-z0-9\-]{10,}",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\bAIza[0-9A-Za-z_\-]{30,}",
        r"\bhf_[A-Za-z0-9]{30,}",
        // JWT
        r"\beyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}",
    ];
    let named = [
        r"(?i)\b(bearer\s+)[A-Za-z0-9._~+/\-]{16,}=*",
        // API_KEY=값, "client_secret": "값", password: 값
        r#"(?i)((?:api[_-]?key|secret[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret|secret|token|password|passwd|비밀번호)["']?\s*[:=]\s*["']?)[A-Za-z0-9._~+/\-!@#$%^&*]{8,}"#,
    ];
    let compile = |pattern: &str, replacement: String| {
        Regex::new(pattern).ok().map(|regex| (regex, replacement))
    };
    whole
        .iter()
        .filter_map(|pattern| compile(pattern, MASK.to_owned()))
        .chain(
            named
                .iter()
                .filter_map(|pattern| compile(pattern, format!("${{1}}{MASK}"))),
        )
        .collect()
});

pub fn redact(text: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(text);
    for (regex, replacement) in PATTERNS.iter() {
        if let Cow::Owned(replaced) = regex.replace_all(&out, replacement.as_str()) {
            out = Cow::Owned(replaced);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_known_secrets() {
        // 검사 도구가 진짜 키로 보지 않도록 이어 붙여 만든다.
        let body = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6";
        for secret in [
            format!("sk-{body}"),
            format!("sk-lf-{body}"),
            format!("pk-lf-{body}"),
            format!("ghp_{body}"),
            format!("AIza{body}"),
        ] {
            let text = format!("키는 {secret} 이다");
            assert_eq!(redact(&text), format!("키는 {MASK} 이다"), "{secret}");
        }
        assert_eq!(
            redact(&format!("Authorization: Bearer {body}")),
            format!("Authorization: Bearer {MASK}")
        );
        assert_eq!(
            redact(&format!("LANGFUSE_SECRET_KEY={body}")),
            format!("LANGFUSE_SECRET_KEY={MASK}")
        );
    }

    #[test]
    fn keeps_ordinary_text() {
        let text = "토큰 예산은 1500이고 task-runner 스레드가 비밀번호 화면을 고친다. token: 8만";
        assert_eq!(redact(text), text);
        let once = redact("password=hunter2hunter2").into_owned();
        assert_eq!(redact(&once), once);
    }
}
