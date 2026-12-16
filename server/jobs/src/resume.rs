//! 이력서 폴더를 읽어 버전을 찾는다. 원본은 읽기만 한다.

use std::{path::Path, sync::LazyLock};

use chrono::{DateTime, Local};
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::Result;

/// 폴더에서 찾은 이력서 파일 하나.
#[derive(Debug, Clone)]
pub struct ResumeFile {
    pub name: String,
    pub label: String,
    pub path: String,
    pub sha: String,
    pub modified_at: String,
    pub text: Option<String>,
}

/// 이름에 `이력서`가 든 PDF만 버전으로 본다. `known`이 참인 파일은 글자를 다시 꺼내지 않고 건너뛴다.
pub(crate) fn scan(dir: &Path, known: impl Fn(&str, &str) -> bool) -> Result<Vec<ResumeFile>> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("이력서 폴더를 읽지 못했습니다: {error}"))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let pdf = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
        if !pdf || !name.contains("이력서") || name.contains("자기소개서") {
            continue;
        }
        let (Ok(bytes), Ok(modified)) = (
            std::fs::read(&path),
            entry.metadata().and_then(|meta| meta.modified()),
        ) else {
            continue;
        };
        let sha: String = Sha256::digest(&bytes)
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if known(&name, &sha) {
            continue;
        }
        files.push(ResumeFile {
            label: label(&name),
            text: pdf_text(&bytes),
            path: path.to_string_lossy().into_owned(),
            modified_at: DateTime::<Local>::from(modified)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
            name,
            sha,
        });
    }
    Ok(files)
}

/// 망가진 PDF는 라이브러리가 패닉을 낼 수 있어 막아 둔다.
fn pdf_text(bytes: &[u8]) -> Option<String> {
    let text = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes))
        .ok()?
        .ok()?;
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// `홍길동_이력서_AI_Engineer_20261215` → `AI Engineer`
fn label(name: &str) -> String {
    let rest = name.split_once("이력서").map_or(name, |(_, rest)| rest);
    let date = |word: &str| word.len() >= 6 && word.chars().all(|ch| ch.is_ascii_digit());
    let words: Vec<&str> = rest
        .split('_')
        .filter(|word| !word.is_empty() && !date(word))
        .collect();
    if words.is_empty() {
        name.to_owned()
    } else {
        words.join(" ")
    }
}

#[allow(clippy::expect_used)]
static PHONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"01\d[-\s.]?\d{3,4}[-\s.]?\d{4}").expect("static regex"));
#[allow(clippy::expect_used)]
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+\.[\w.]+").expect("static regex"));

pub(crate) fn phone(text: &str) -> Option<&str> {
    PHONE.find(text).map(|found| found.as_str())
}

pub(crate) fn email(text: &str) -> Option<&str> {
    EMAIL.find(text).map(|found| found.as_str())
}

/// 모델에 넘기기 전에 이름·전화번호·이메일을 지운다.
pub(crate) fn strip_contacts(text: &str, owner: Option<&str>) -> String {
    let text = PHONE.replace_all(text, "");
    let text = EMAIL.replace_all(&text, "");
    match owner {
        Some(owner) => text.replace(owner, "지원자"),
        None => text.into_owned(),
    }
}

/// 파일 이름에서 이력서 주인의 이름.
pub(crate) fn owner(name: &str) -> Option<&str> {
    let (owner, _) = name.split_once("_이력서")?;
    (!owner.is_empty()).then_some(owner)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn labels_come_from_file_names() {
        assert_eq!(label("홍길동_이력서_AI_Engineer_20261215"), "AI Engineer");
        assert_eq!(label("홍길동_이력서_Fullstack_20261215"), "Fullstack");
        assert_eq!(label("홍길동_이력서_AI_Backend_20261209_2p"), "AI Backend 2p");
        assert_eq!(owner("홍길동_이력서_Fullstack"), Some("홍길동"));
    }

    #[test]
    fn contacts_never_reach_the_model() {
        let text = "홍길동 | Engineer\n010-1234-5678\na.b@example.com\n경력 5년";
        assert_eq!(
            strip_contacts(text, Some("홍길동")),
            "지원자 | Engineer\n\n\n경력 5년"
        );
    }

    #[test]
    fn scan_skips_other_files_and_broken_pdfs() {
        let dir = std::env::temp_dir().join(format!("peter-jobs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "홍길동_이력서_A_20261215.pdf",
            "홍길동_포트폴리오.pdf",
            "홍길동_이력서_자기소개서.pdf",
            "홍길동_이력서_A.html",
        ] {
            std::fs::write(dir.join(name), b"not a pdf").unwrap();
        }
        let files = scan(&dir, |_, _| false).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].label.as_str(), files[0].text.as_deref()), ("A", None));
        assert!(scan(&dir, |_, _| true).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
