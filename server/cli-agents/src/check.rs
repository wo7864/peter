//! 시작할 때 CLI를 점검한다: 실행되는지, 버전, 우리가 쓰는 옵션과 `stream-json` 출력 형식이 있는지.
//! 업데이트로 연동이 깨질 만한 변화를 미리 알려 주려는 것이라, 실제 모델 호출은 하지 않는다.
//! 숨은 옵션(예: claude의 `--system-prompt-file`)은 도움말에 없으므로 점검 목록에 넣지 않는다.

use std::{path::Path, time::Duration};

/// CLI 하나를 점검할 기준.
pub struct CheckSpec<'a> {
    pub name: &'a str,
    pub program: &'a Path,
    /// 도움말에 있어야 하는 옵션.
    pub flags: &'a [&'a str],
    /// 동작을 확인한 버전(`주.부`). 주 버전이 다르거나 이보다 낮으면 알린다.
    pub tested: &'a str,
    /// 도움말에 있어야 하는 출력 형식 이름(예: `stream-json`). 최상위 도움말에 없으면 `None`.
    pub output_format: Option<&'a str>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub version: Option<String>,
    pub warning: Option<String>,
}

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn check(spec: &CheckSpec<'_>) -> CheckResult {
    let version_out = match output(spec.program, "--version").await {
        Ok(out) => out,
        Err(error) => {
            return CheckResult {
                version: None,
                warning: Some(format!(
                    "{} CLI를 실행하지 못했습니다({}): {error}",
                    spec.name,
                    spec.program.display()
                )),
            };
        }
    };
    let help = output(spec.program, "--help").await.unwrap_or_default();
    judge(spec, &version_out, &help)
}

/// `--version`·`--help` 출력으로 판단한다.
pub fn judge(spec: &CheckSpec<'_>, version_out: &str, help: &str) -> CheckResult {
    let version = parse_version(version_out);
    let mut problems = Vec::new();
    if let Some(version) = &version
        && let Some(note) = version_note(version, spec.tested)
    {
        problems.push(note);
    }
    if help.trim().is_empty() {
        problems.push("도움말을 읽지 못해 옵션을 확인하지 못했습니다".to_owned());
    } else {
        let missing: Vec<&str> = spec
            .flags
            .iter()
            .copied()
            .filter(|flag| !has_flag(help, flag))
            .collect();
        if !missing.is_empty() {
            problems.push(format!("쓰는 옵션이 없어졌습니다: {}", missing.join(", ")));
        }
        if let Some(format) = spec.output_format
            && !help.contains(format)
        {
            problems.push(format!("{format} 출력 형식이 도움말에 없습니다"));
        }
    }
    CheckResult {
        version,
        warning: (!problems.is_empty()).then(|| {
            format!(
                "{} CLI 점검: {}. 업데이트로 연동이 깨졌을 수 있습니다.",
                spec.name,
                problems.join("; ")
            )
        }),
    }
}

/// 옵션 이름 뒤에 글자가 이어지지 않는 곳이 있는지(`--model`이 `--models`에 걸리지 않게).
fn has_flag(help: &str, flag: &str) -> bool {
    help.match_indices(flag).any(|(at, _)| {
        help[at + flag.len()..]
            .chars()
            .next()
            .is_none_or(|next| !(next.is_ascii_alphanumeric() || next == '-'))
    })
}

/// `2.1.332 (Claude Code)`, `1.5.25` 같은 출력에서 첫 번째 버전 모양 글자.
fn parse_version(text: &str) -> Option<String> {
    // `0.174.0-alpha.17`처럼 `-` 뒤에 붙는 시험판 표시는 버린다.
    text.split(|c: char| c.is_whitespace() || c == 'v' || c == '(' || c == ')')
        .filter_map(|word| word.split('-').next())
        .find(|word| {
            word.contains('.')
                && word
                    .split('.')
                    .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
        })
        .map(str::to_owned)
}

fn major_minor(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    Some((parts.next()??, parts.next().flatten().unwrap_or(0)))
}

fn version_note(version: &str, tested: &str) -> Option<String> {
    let (Some(found), Some(known)) = (major_minor(version), major_minor(tested)) else {
        return None;
    };
    if found.0 != known.0 {
        return Some(format!(
            "주 버전이 확인한 {tested}.x와 다릅니다(지금 {version})"
        ));
    }
    (found < known).then(|| format!("확인한 {tested}.x보다 낮은 버전입니다(지금 {version})"))
}

async fn output(program: &Path, arg: &str) -> Result<String, String> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg(arg)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    domain::sys::hide_window(command.as_std_mut());
    let out = tokio::time::timeout(CHECK_TIMEOUT, command.output())
        .await
        .map_err(|_| "응답이 없습니다".to_owned())?
        .map_err(|error| error.to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> CheckSpec<'static> {
        CheckSpec {
            name: "claude",
            program: Path::new("claude"),
            flags: &["--model", "--resume"],
            tested: "2.1",
            output_format: Some("stream-json"),
        }
    }

    const HELP: &str =
        "  --model <m>   Model\n  --resume [id]  Resume\n  --output-format  \"stream-json\"";

    #[test]
    fn a_known_cli_passes() {
        let result = judge(&spec(), "2.1.332 (Claude Code)\n", HELP);
        assert_eq!(result.version.as_deref(), Some("2.1.332"));
        assert_eq!(result.warning, None);
        // 더 새 부 버전은 괜찮다.
        assert_eq!(judge(&spec(), "2.4.0", HELP).warning, None);
    }

    #[test]
    fn prerelease_versions_and_missing_output_format_check() {
        let spec = CheckSpec {
            output_format: None,
            ..spec()
        };
        let result = judge(
            &spec,
            "codex-cli 2.4.0-alpha.17",
            "  --model
  --resume
",
        );
        assert_eq!(result.version.as_deref(), Some("2.4.0"));
        assert_eq!(result.warning, None);
    }

    #[test]
    fn missing_flags_and_versions_are_reported() {
        let help = "  --models  list\n  --resume\n";
        let warning = judge(&spec(), "3.0.1", help).warning.unwrap_or_default();
        assert!(warning.contains("주 버전"), "{warning}");
        assert!(warning.contains("--model"), "{warning}");
        assert!(warning.contains("stream-json"), "{warning}");
        let older = judge(&spec(), "v2.0.9", HELP).warning.unwrap_or_default();
        assert!(older.contains("낮은 버전"), "{older}");
    }
}
