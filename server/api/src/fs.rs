//! 작업 폴더 고르기: 휴대폰에서도 경로를 치지 않고 PC 폴더를 둘러보고, 새 폴더(+git 저장소)를 만든다.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use agent::git::git;
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::AppState;

/// 한 폴더에서 보여 줄 하위 폴더 수 상한.
const MAX_ENTRIES: usize = 500;
/// 최근 폴더 수 상한.
const MAX_RECENT: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    /// git 저장소 최상위 폴더인지.
    pub git: bool,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DirListing {
    /// 연 폴더. 처음 화면(경로 없이 물음)이면 `null`.
    pub path: Option<String>,
    pub parent: Option<String>,
    /// 연 폴더가 git 저장소 최상위 폴더인지.
    pub git: bool,
    /// 연 폴더의 하위 폴더. 처음 화면이면 시작 위치(홈, 드라이브 등).
    pub entries: Vec<DirEntry>,
    /// 프로젝트·대화에서 최근에 쓴 작업 폴더. 처음 화면에서만 채운다.
    pub recent: Vec<DirEntry>,
}

#[derive(Debug, Default, Deserialize)]
pub struct DirQuery {
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateDirRequest {
    pub parent: String,
    pub name: String,
    /// git 저장소로 만들고 빈 첫 커밋을 남긴다(프로젝트 스레드의 워크트리는 커밋이 있어야 만들 수 있다).
    #[serde(default)]
    pub git_init: bool,
}

fn bad(message: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, message.into()).into_response()
}

fn entry(path: &Path) -> DirEntry {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    DirEntry {
        name,
        path: path.display().to_string(),
        git: path.join(".git").exists(),
    }
}

/// 쓰기 좋은 절대 경로 폴더면 정리한 경로.
fn existing_dir(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(trimmed);
    // `C:`처럼 드라이브 이름만 오면 그 드라이브의 최상위로 본다.
    if cfg!(windows) && trimmed.len() == 2 && trimmed.ends_with(':') {
        path = PathBuf::from(format!("{trimmed}\\"));
    }
    (path.is_absolute() && path.is_dir()).then_some(path)
}

/// 숨김·시스템 폴더는 고를 일이 없어 뺀다.
fn hidden(name: &str) -> bool {
    name.starts_with('.')
        || name.starts_with('$')
        || name == "node_modules"
        || name == "System Volume Information"
}

fn list_dir(path: &Path) -> std::io::Result<Vec<DirEntry>> {
    let mut entries: Vec<DirEntry> = std::fs::read_dir(path)?
        .filter_map(Result::ok)
        .filter(|item| item.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|item| !hidden(&item.file_name().to_string_lossy()))
        .map(|item| entry(&item.path()))
        .collect();
    entries.sort_by_key(|item| item.name.to_lowercase());
    entries.truncate(MAX_ENTRIES);
    Ok(entries)
}

fn agent_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// 처음 화면의 시작 위치: 홈, 홈 아래 흔한 작업 폴더, 드라이브.
fn roots() -> Vec<DirEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |path: PathBuf| {
        if path.is_dir() && seen.insert(path.display().to_string().to_lowercase()) {
            out.push(entry(&path));
        }
    };
    if let Some(home) = agent_home() {
        add(home.clone());
        for name in ["projects", "source", "repos", "dev", "Desktop", "Documents"] {
            add(home.join(name));
        }
    }
    if cfg!(windows) {
        add(PathBuf::from(r"C:\projects"));
        for letter in 'C'..='Z' {
            add(PathBuf::from(format!("{letter}:\\")));
        }
    } else {
        add(PathBuf::from("/"));
    }
    out
}

/// 프로젝트와 대화가 쓴 작업 폴더, 최근 것부터. 세션 전용 워크트리는 원래 저장소로 바꿔 보여 준다.
fn recent(state: &AppState) -> Vec<DirEntry> {
    let mut found: Vec<(u64, String)> = Vec::new();
    if let Ok(projects) = state.projects.list() {
        found.extend(projects.into_iter().flat_map(|project| {
            let at = project.created_at;
            project.folders.into_iter().map(move |dir| (at, dir))
        }));
    }
    if let Ok(sessions) = state.sessions.list() {
        found.extend(sessions.into_iter().filter_map(|summary| {
            let meta = summary.meta;
            meta.repo
                .or(meta.work_dir)
                .map(|dir| (meta.created_at, dir))
        }));
    }
    found.sort_by_key(|item| std::cmp::Reverse(item.0));
    let internal =
        agent_home().map(|home| home.join(".agent").display().to_string().to_lowercase());
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter_map(|(_, dir)| existing_dir(&dir))
        .filter(|path| {
            let key = path.display().to_string().to_lowercase();
            internal
                .as_ref()
                .is_none_or(|internal| !key.starts_with(internal.as_str()))
                && seen.insert(key)
        })
        .take(MAX_RECENT)
        .map(|path| entry(&path))
        .collect()
}

/// `GET /api/fs/dirs?path=` — 하위 폴더 목록. 경로가 없으면 최근 폴더와 시작 위치.
pub async fn list(State(state): State<AppState>, Query(query): Query<DirQuery>) -> Response {
    let Some(raw) = query.path.filter(|path| !path.trim().is_empty()) else {
        let recent = recent(&state);
        let entries = tokio::task::spawn_blocking(roots).await.unwrap_or_default();
        return Json(DirListing {
            path: None,
            parent: None,
            git: false,
            entries,
            recent,
        })
        .into_response();
    };
    let Some(path) = existing_dir(&raw) else {
        return bad(format!("폴더를 찾을 수 없습니다: {raw}"));
    };
    let listed = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || list_dir(&path)).await
    };
    match listed {
        Ok(Ok(entries)) => Json(DirListing {
            parent: path.parent().map(|parent| parent.display().to_string()),
            git: path.join(".git").exists(),
            path: Some(path.display().to_string()),
            entries,
            recent: Vec::new(),
        })
        .into_response(),
        Ok(Err(error)) => bad(format!("폴더를 읽을 수 없습니다: {error}")),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
}

fn create_dir(request: &CreateDirRequest) -> Result<DirEntry, String> {
    let parent = existing_dir(&request.parent)
        .ok_or_else(|| format!("상위 폴더를 찾을 수 없습니다: {}", request.parent))?;
    let name = request.name.trim();
    if !valid_name(name) {
        return Err(format!("폴더 이름으로 쓸 수 없습니다: {name}"));
    }
    let path = parent.join(name);
    if path.exists() {
        return Err(format!("이미 있습니다: {}", path.display()));
    }
    std::fs::create_dir(&path).map_err(|error| format!("폴더를 만들 수 없습니다: {error}"))?;
    if request.git_init {
        git(&path, &["init", "-b", "main"])?;
        let commit = ["commit", "--allow-empty", "-m", "시작"];
        // git 사용자 정보가 없는 PC에서도 첫 커밋은 남긴다.
        git(&path, &commit).or_else(|_| {
            let mut args = vec!["-c", "user.name=Peter", "-c", "user.email=peter@localhost"];
            args.extend(commit);
            git(&path, &args)
        })?;
    }
    Ok(entry(&path))
}

/// `POST /api/fs/dirs` — 새 폴더(원하면 git 저장소)를 만든다.
pub async fn create(Json(request): Json<CreateDirRequest>) -> Response {
    match tokio::task::spawn_blocking(move || create_dir(&request)).await {
        Ok(Ok(made)) => (StatusCode::CREATED, Json(made)).into_response(),
        Ok(Err(message)) => bad(message),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 테스트마다 따로 쓰는 빈 임시 폴더.
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("peter-fs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_only_visible_subfolders_sorted() {
        let dir = temp("list");
        for name in ["b", "A", ".git", "node_modules"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        std::fs::write(dir.join("file.txt"), "x").unwrap();
        let names: Vec<_> = list_dir(&dir)
            .unwrap()
            .into_iter()
            .map(|item| item.name)
            .collect();
        assert_eq!(names, ["A", "b"]);
        assert!(entry(&dir).git);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn creates_a_folder_and_an_initial_commit() {
        let parent = temp("create");
        let request = CreateDirRequest {
            parent: parent.display().to_string(),
            name: "new-app".into(),
            git_init: true,
        };
        let made = create_dir(&request).unwrap();
        assert!(made.git);
        assert!(git(Path::new(&made.path), &["rev-parse", "HEAD"]).is_ok());
        assert!(create_dir(&request).unwrap_err().contains("이미"));
        let bad_name = CreateDirRequest {
            name: "a/b".into(),
            ..request
        };
        assert!(create_dir(&bad_name).is_err());
        assert!(existing_dir("relative").is_none());
        std::fs::remove_dir_all(&parent).unwrap();
    }
}
