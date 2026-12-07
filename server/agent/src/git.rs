//! 코딩 세션이 쓰는 git 명령. 모두 `git` 실행 파일을 직접 부르고 짧게 끝난다.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// 세션 전용 워크트리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// 원래 저장소의 최상위 폴더.
    pub repo: PathBuf,
    /// 워크트리 폴더(에이전트의 작업 폴더).
    pub path: PathBuf,
    pub branch: String,
}

/// `git -C <dir> <args>`를 실행해 표준 출력을 돌려준다. 실패하면 표준 오류를 담은 `Err`.
pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_with(dir, args, &[])
}

/// 환경 변수를 더해 `git`을 실행한다.
pub fn git_with(dir: &Path, args: &[&str], envs: &[(&str, &Path)]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|error| format!("git을 실행하지 못했습니다: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("git {}: {}", args.join(" "), stderr.trim()))
    }
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `dir`이 git 저장소 안이면 그 최상위 폴더.
pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    let out = git(dir, &["rev-parse", "--show-toplevel"]).ok()?;
    let top = out.trim();
    (!top.is_empty()).then(|| PathBuf::from(top))
}

/// `repo`의 현재 HEAD에서 새 브랜치 `branch`를 만들고 `path`에 워크트리로 꺼낸다.
pub fn add_worktree(repo: &Path, path: &Path, branch: &str) -> Result<Worktree, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("워크트리 폴더를 만들지 못했습니다: {error}"))?;
    }
    let target = path.to_string_lossy();
    git(repo, &["worktree", "add", "-b", branch, &target, "HEAD"])?;
    Ok(Worktree {
        repo: repo.to_path_buf(),
        path: path.to_path_buf(),
        branch: branch.to_owned(),
    })
}

/// 커밋하지 않은 변경(추적하지 않는 새 파일 포함)이 있는지.
pub fn is_dirty(dir: &Path) -> Result<bool, String> {
    Ok(!git(dir, &["status", "--porcelain"])?.trim().is_empty())
}

/// 워크트리를 지운다. 브랜치는 저장소의 HEAD에 병합된 경우에만 지운다(아니면 작업이 남게 둔다).
/// 변경이 남아 있으면 `force`일 때만 지운다.
pub fn remove_worktree(worktree: &Worktree, force: bool) -> Result<(), RemoveError> {
    if worktree.path.is_dir() {
        if !force && is_dirty(&worktree.path).map_err(RemoveError::Failed)? {
            return Err(RemoveError::Dirty);
        }
        let path = worktree.path.to_string_lossy();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(&path);
        git(&worktree.repo, &args).map_err(RemoveError::Failed)?;
    } else {
        // 폴더가 이미 없으면 git의 기록만 정리한다.
        let _ = git(&worktree.repo, &["worktree", "prune"]);
    }
    if let Err(error) = git(&worktree.repo, &["branch", "-d", &worktree.branch]) {
        tracing::info!(%error, branch = %worktree.branch, "kept the session branch");
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum RemoveError {
    /// 커밋하지 않은 변경이 있다.
    Dirty,
    Failed(String),
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 커밋 하나가 있는 임시 저장소. 끝나면 지운다.
    pub(crate) struct TempRepo(pub PathBuf);

    impl TempRepo {
        pub(crate) fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("peter-git-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            git(&dir, &["init", "-q", "-b", "main"]).unwrap();
            git(&dir, &["config", "user.email", "t@example.com"]).unwrap();
            git(&dir, &["config", "user.name", "t"]).unwrap();
            git(&dir, &["config", "core.autocrlf", "false"]).unwrap();
            std::fs::write(dir.join("a.txt"), "one\n").unwrap();
            git(&dir, &["add", "-A"]).unwrap();
            git(&dir, &["commit", "-q", "-m", "init"]).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_and_removes_a_worktree() {
        let repo = TempRepo::new();
        let top = toplevel(&repo.0.join(".")).unwrap();
        assert!(top.join("a.txt").is_file());
        let path = repo.0.with_extension("wt");
        let worktree = add_worktree(&top, &path, "peter/x").unwrap();
        assert!(path.join("a.txt").is_file());
        assert!(!is_dirty(&path).unwrap());

        std::fs::write(path.join("b.txt"), "new").unwrap();
        assert_eq!(remove_worktree(&worktree, false), Err(RemoveError::Dirty));
        remove_worktree(&worktree, true).unwrap();
        assert!(!path.exists());
        // 병합 안 된 커밋이 없으므로 브랜치도 지워진다.
        assert!(git(&top, &["rev-parse", "--verify", "peter/x"]).is_err());
    }
}
