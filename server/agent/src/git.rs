//! 코딩 세션이 쓰는 git 명령. 모두 `git` 실행 파일을 직접 부르고 짧게 끝난다.

use std::{
    ffi::OsStr,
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
pub fn git_with(dir: &Path, args: &[&str], envs: &[(&str, &OsStr)]) -> Result<String, String> {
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

/// 작업 트리 전체(추적하지 않는 새 파일 포함, 무시 파일 제외)를 트리 객체로 만든다.
/// 진짜 인덱스는 건드리지 않으려고 인덱스 사본으로 `git add -A`를 한다.
pub fn snapshot_tree(dir: &Path) -> Result<String, String> {
    let index = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )?;
    let temp = std::env::temp_dir().join(format!("peter-index-{}", uuid::Uuid::new_v4()));
    if std::fs::copy(index.trim(), &temp).is_err() {
        // 인덱스가 아직 없는 저장소면 빈 인덱스에서 시작한다.
        let _ = std::fs::remove_file(&temp);
    }
    let envs = [("GIT_INDEX_FILE", temp.as_os_str())];
    let tree =
        git_with(dir, &["add", "-A"], &envs).and_then(|_| git_with(dir, &["write-tree"], &envs));
    let _ = std::fs::remove_file(&temp);
    Ok(tree?.trim().to_owned())
}

/// 커밋하지 않은 변경(HEAD 대비, 새 파일 포함).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub files: Vec<ChangedFile>,
    /// 통합 diff. 너무 길면 잘린다.
    pub patch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// `A`(추가) | `M`(수정) | `D`(삭제) | `R`(이름 바꿈) 등 `git diff --name-status`의 첫 글자.
    pub status: String,
    /// 바이너리 파일이면 `None`.
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
}

/// diff 글의 최대 바이트 수.
const PATCH_MAX_BYTES: usize = 400_000;

pub fn changes(dir: &Path) -> Result<Changes, String> {
    let tree = snapshot_tree(dir)?;
    let base = [
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "-M",
    ];
    let run = |extra: &[&str]| {
        let mut args: Vec<&str> = base.to_vec();
        args.extend_from_slice(extra);
        args.push("HEAD");
        args.push(&tree);
        git(dir, &args)
    };
    let mut files: Vec<ChangedFile> = run(&["--name-status"])?
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let status = parts.next()?.chars().next()?.to_string();
            // 이름 바꿈은 `R100\t옛 이름\t새 이름`이다.
            let path = parts.next_back()?.to_owned();
            Some(ChangedFile {
                path,
                status,
                additions: None,
                deletions: None,
            })
        })
        .collect();
    for line in run(&["--numstat"])?.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        // 이름 바꿈은 `옛 => 새` 또는 `dir/{옛 => 새}`로 온다. 끝의 새 이름으로 맞춘다.
        let path = renamed_target(path);
        if let Some(file) = files.iter_mut().find(|file| file.path == path) {
            file.additions = added.parse().ok();
            file.deletions = deleted.parse().ok();
        }
    }
    let mut patch = run(&[])?;
    let truncated = patch.len() > PATCH_MAX_BYTES;
    if truncated {
        let mut end = PATCH_MAX_BYTES;
        while !patch.is_char_boundary(end) {
            end -= 1;
        }
        patch.truncate(end);
    }
    Ok(Changes {
        files,
        patch,
        truncated,
    })
}

fn renamed_target(path: &str) -> String {
    if let (Some(open), Some(close)) = (path.find('{'), path.rfind('}'))
        && let Some((_, new)) = path[open + 1..close].split_once(" => ")
    {
        let joined = format!("{}{new}{}", &path[..open], &path[close + 1..]);
        return joined.replace("//", "/").trim_start_matches('/').to_owned();
    }
    path.split_once(" => ")
        .map_or_else(|| path.to_owned(), |(_, new)| new.to_owned())
}

/// 모든 변경을 커밋하고 커밋 id를 돌려준다.
pub fn commit_all(dir: &Path, message: &str) -> Result<String, String> {
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "-q", "-m", message])?;
    Ok(git(dir, &["rev-parse", "HEAD"])?.trim().to_owned())
}

/// 커밋하지 않은 변경을 버린다. `path`를 주면 그 파일만 HEAD 상태로 되돌린다(새 파일이면 지운다).
/// 무시된 파일(`node_modules` 등)은 건드리지 않는다.
pub fn discard(dir: &Path, path: Option<&str>) -> Result<(), String> {
    let Some(path) = path else {
        git(dir, &["reset", "-q", "--hard", "HEAD"])?;
        git(dir, &["clean", "-q", "-fd"])?;
        return Ok(());
    };
    let relative = Path::new(path);
    if path.is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(format!("잘못된 경로입니다: {path}"));
    }
    let _ = git(dir, &["reset", "-q", "--", path]);
    if git(dir, &["cat-file", "-e", &format!("HEAD:{path}")]).is_ok() {
        git(dir, &["checkout", "HEAD", "--", path])?;
    } else {
        let full = dir.join(relative);
        if full.is_dir() {
            std::fs::remove_dir_all(&full)
        } else {
            std::fs::remove_file(&full)
        }
        .map_err(|error| format!("{path}을 지우지 못했습니다: {error}"))?;
    }
    Ok(())
}

/// 세션 체크포인트 ref의 접두어. 체크포인트 커밋이 가비지 컬렉션으로 지워지지 않게 붙잡는다.
fn checkpoint_prefix(session: &str) -> String {
    format!("refs/peter/checkpoints/{session}/")
}

/// 지금 작업 트리(새 파일 포함)를 체크포인트 커밋으로 남기고 커밋 id를 돌려준다.
/// 브랜치·인덱스·작업 트리는 바꾸지 않는다.
pub fn checkpoint(dir: &Path, session: &str) -> Result<String, String> {
    let tree = snapshot_tree(dir)?;
    let parent = git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).ok();
    let mut args = vec!["commit-tree", tree.as_str(), "-m", "peter checkpoint"];
    if let Some(parent) = parent.as_deref().map(str::trim) {
        args.extend(["-p", parent]);
    }
    // 사용자 git 설정에 이름·메일이 없어도 만들 수 있게 정해 준다.
    let ident = [
        ("GIT_AUTHOR_NAME", OsStr::new("Peter")),
        ("GIT_AUTHOR_EMAIL", OsStr::new("peter@localhost")),
        ("GIT_COMMITTER_NAME", OsStr::new("Peter")),
        ("GIT_COMMITTER_EMAIL", OsStr::new("peter@localhost")),
    ];
    let commit = git_with(dir, &args, &ident)?.trim().to_owned();
    let name = format!("{}{commit}", checkpoint_prefix(session));
    git(dir, &["update-ref", &name, &commit])?;
    Ok(commit)
}

/// 작업 트리를 체크포인트 때 상태로 되돌린다(HEAD·브랜치는 그대로, 차이는 커밋하지 않은 변경으로 남는다).
/// 되돌리기 전 상태를 새 체크포인트로 남기고 그 커밋 id를 돌려준다. 무시된 파일은 건드리지 않는다.
pub fn restore_checkpoint(dir: &Path, session: &str, commit: &str) -> Result<String, String> {
    if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("잘못된 체크포인트입니다: {commit}"));
    }
    let name = format!("{}{commit}", checkpoint_prefix(session));
    git(dir, &["rev-parse", "--verify", "-q", &name])
        .map_err(|_| format!("이 대화의 체크포인트가 아닙니다: {commit}"))?;
    let backup = checkpoint(dir, session)?;
    // 체크포인트 뒤에 생긴 파일을 지운다.
    let added = git(
        dir,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=A",
            commit,
            &backup,
        ],
    )?;
    for path in added.lines().filter(|line| !line.is_empty()) {
        let _ = std::fs::remove_file(dir.join(path));
    }
    // 체크포인트의 파일을 꺼낸 뒤 인덱스는 HEAD로 돌려 둔다. 빈 트리면 꺼낼 파일이 없다.
    if !git(dir, &["ls-tree", "--name-only", commit])?
        .trim()
        .is_empty()
    {
        git(dir, &["checkout", commit, "--", "."])?;
    }
    let _ = git(dir, &["reset", "-q"]);
    Ok(backup)
}

/// 세션의 체크포인트 ref를 모두 지운다.
pub fn drop_checkpoints(dir: &Path, session: &str) {
    let prefix = checkpoint_prefix(session);
    let Ok(refs) = git(dir, &["for-each-ref", "--format=%(refname)", &prefix]) else {
        return;
    };
    for name in refs.lines().filter(|line| !line.is_empty()) {
        let _ = git(dir, &["update-ref", "-d", name]);
    }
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

    #[test]
    fn reports_commits_and_discards_changes() {
        let repo = TempRepo::new();
        let dir = &repo.0;
        assert_eq!(changes(dir).unwrap(), Changes::default());

        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/new file.txt"), "hi\n").unwrap();
        let found = changes(dir).unwrap();
        let summary: Vec<_> = found
            .files
            .iter()
            .map(|file| {
                (
                    file.path.as_str(),
                    file.status.as_str(),
                    file.additions,
                    file.deletions,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("a.txt", "M", Some(1), Some(0)),
                ("src/new file.txt", "A", Some(1), Some(0))
            ]
        );
        assert!(found.patch.contains("+two"));
        // 진짜 인덱스는 그대로다.
        assert_eq!(git(dir, &["diff", "--cached", "--name-only"]).unwrap(), "");

        discard(dir, Some("src/new file.txt")).unwrap();
        assert!(!dir.join("src/new file.txt").exists());
        assert!(discard(dir, Some("../x")).is_err());
        discard(dir, Some("a.txt")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");

        std::fs::write(dir.join("b.txt"), "b").unwrap();
        commit_all(dir, "add b").unwrap();
        assert!(!is_dirty(dir).unwrap());
        std::fs::write(dir.join("c.txt"), "c").unwrap();
        std::fs::write(dir.join("b.txt"), "bb").unwrap();
        discard(dir, None).unwrap();
        assert!(!dir.join("c.txt").exists());
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b");
    }

    #[test]
    fn restores_a_checkpoint() {
        let repo = TempRepo::new();
        let dir = &repo.0;
        std::fs::write(dir.join("a.txt"), "before turn\n").unwrap();
        let before = checkpoint(dir, "s1").unwrap();
        // 체크포인트는 인덱스·작업 트리를 바꾸지 않는다.
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "before turn\n"
        );
        assert_eq!(git(dir, &["diff", "--cached", "--name-only"]).unwrap(), "");

        // 턴이 파일을 고치고 새 파일을 만들고 커밋까지 했다.
        std::fs::write(dir.join("a.txt"), "after turn\n").unwrap();
        std::fs::write(dir.join("new.txt"), "new\n").unwrap();
        commit_all(dir, "turn work").unwrap();
        std::fs::write(dir.join("loose.txt"), "loose\n").unwrap();

        assert!(restore_checkpoint(dir, "other", &before).is_err());
        assert!(restore_checkpoint(dir, "s1", "../x").is_err());
        let backup = restore_checkpoint(dir, "s1", &before).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "before turn\n"
        );
        assert!(!dir.join("new.txt").exists());
        assert!(!dir.join("loose.txt").exists());
        assert_eq!(git(dir, &["diff", "--cached", "--name-only"]).unwrap(), "");

        // 되돌리기도 되돌릴 수 있다.
        restore_checkpoint(dir, "s1", &backup).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "after turn\n"
        );
        assert!(dir.join("loose.txt").is_file());

        drop_checkpoints(dir, "s1");
        assert!(restore_checkpoint(dir, "s1", &before).is_err());
    }

    #[test]
    fn reads_renamed_paths() {
        assert_eq!(renamed_target("src/{a => b}/x.rs"), "src/b/x.rs");
        assert_eq!(renamed_target("{a => }/x.rs"), "x.rs");
        assert_eq!(renamed_target("old.rs => new.rs"), "new.rs");
        assert_eq!(renamed_target("plain.rs"), "plain.rs");
    }
}
