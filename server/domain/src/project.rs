//! 프로젝트·스레드·아티팩트 저장 포트.
//!
//! - 프로젝트는 작업 폴더 여러 개·지침·메모리와 코디네이터 대화 하나를 묶는다. 같은 폴더를 여러 프로젝트가 같이 쓸 수 있다.
//! - 모든 대화는 어느 프로젝트에 속한다. 따로 정하지 않은 대화는 기본 프로젝트에 들어간다.
//! - 스레드는 프로젝트에 딸린 세션이다. 세션 자체는 `SessionStore`에 그대로 있고, 여기에는 연결만 둔다.
//! - 아티팩트는 에이전트가 만든 문서·HTML 등을 버전으로 쌓는다. 어느 세션에서도 만들 수 있다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    ids::{ArtifactId, ProjectId, SessionId},
    session::StoreError,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    /// 스레드가 일할 수 있는 폴더(보통 git 저장소). 첫 폴더가 기본이다. 비어 있으면 스레드는 백엔드 기본 폴더에서 일한다.
    pub folders: Vec<String>,
    /// 사용자가 정한 프로젝트 지침. 코디네이터와 모든 스레드가 받는다.
    pub instructions: String,
    /// 코디네이터·스레드가 함께 쓰는 프로젝트 메모리(마크다운).
    pub memory: String,
    /// 코디네이터 대화. 프로젝트를 만들 때 함께 만든다.
    pub coordinator: Option<SessionId>,
    /// 기본 프로젝트(하나뿐). 지울 수 없고, 따로 정하지 않은 대화가 들어간다.
    pub is_default: bool,
    /// Peter 섹션의 총책임자 대화를 담는 숨은 프로젝트(하나뿐). 프로젝트 목록에 보이지 않고 지울 수 없다.
    #[serde(default)]
    pub is_chief: bool,
    /// 사용자가 고른 아이콘 이름. 없으면 폴더 아이콘이다.
    #[serde(default)]
    pub icon: Option<String>,
    /// 사용자가 고른 색(`#rrggbb`). 없으면 id로 정한 색이다.
    #[serde(default)]
    pub color: Option<String>,
    #[ts(type = "number")]
    pub created_at: u64,
}

/// 프로젝트 안에서 세션이 맡은 역할.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ProjectRole {
    Coordinator,
    Thread,
}

impl ProjectRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Coordinator => "coordinator",
            Self::Thread => "thread",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "coordinator" => Some(Self::Coordinator),
            "thread" => Some(Self::Thread),
            _ => None,
        }
    }
}

/// 세션과 프로젝트의 연결.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProjectSession {
    pub session: SessionId,
    pub project: ProjectId,
    pub role: ProjectRole,
    /// 스레드가 끝났다고(해결) 표시했는지.
    pub resolved: bool,
    /// 동시 실행 한도에 걸려 아직 보내지 못한 첫 지시(브리프). 있으면 대기열에 있다.
    #[serde(default)]
    pub pending: Option<String>,
}

/// 아티팩트 종류. 웹은 종류마다 렌더러를 고른다(`html`, `markdown`, `a2ui` 등). 모르는 종류는 원문으로 보여 준다.
pub type ArtifactKind = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Artifact {
    pub id: ArtifactId,
    pub title: String,
    pub kind: ArtifactKind,
    /// 만든 프로젝트. 프로젝트 밖 세션에서 만들었으면 없다.
    pub project: Option<ProjectId>,
    /// 마지막 버전을 낸 세션.
    pub session: Option<SessionId>,
    /// 마지막 버전 번호(1부터).
    pub version: u32,
    #[ts(type = "number")]
    pub created_at: u64,
    #[ts(type = "number")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ArtifactVersion {
    pub artifact: ArtifactId,
    pub version: u32,
    pub content: String,
    /// 이 버전에서 바뀐 점(에이전트가 적음).
    pub note: Option<String>,
    pub session: Option<SessionId>,
    #[ts(type = "number")]
    pub created_at: u64,
}

/// 판 목록 한 줄(내용 없이).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ArtifactVersionInfo {
    pub version: u32,
    pub note: Option<String>,
    #[ts(type = "number")]
    pub created_at: u64,
}

pub trait ProjectStore: Send + Sync {
    fn create_project(&self, project: &Project) -> Result<(), StoreError>;
    fn get_project(&self, id: &ProjectId) -> Result<Option<Project>, StoreError>;
    /// 최근에 만든 프로젝트가 먼저 온다.
    fn list_projects(&self) -> Result<Vec<Project>, StoreError>;
    /// 이름·폴더·지침·메모리·코디네이터를 덮어쓴다.
    fn update_project(&self, project: &Project) -> Result<(), StoreError>;
    /// 프로젝트와 세션 연결을 지운다(세션 자체와 아티팩트는 남긴다).
    fn delete_project(&self, id: &ProjectId) -> Result<(), StoreError>;

    fn link_session(&self, link: &ProjectSession) -> Result<(), StoreError>;
    fn unlink_session(&self, session: &SessionId) -> Result<(), StoreError>;
    fn session_link(&self, session: &SessionId) -> Result<Option<ProjectSession>, StoreError>;
    /// 프로젝트의 모든 세션 연결(만든 순서).
    fn project_sessions(&self, project: &ProjectId) -> Result<Vec<ProjectSession>, StoreError>;
    /// 모든 세션 연결(세션 목록에 프로젝트를 표시할 때).
    fn all_session_links(&self) -> Result<Vec<ProjectSession>, StoreError>;
    fn set_resolved(&self, session: &SessionId, resolved: bool) -> Result<(), StoreError>;
    /// 대기열의 첫 지시를 바꾸거나(`Some`) 비운다(`None`, 보냈을 때).
    fn set_pending(&self, session: &SessionId, pending: Option<&str>) -> Result<(), StoreError>;

    /// 새 아티팩트면 버전 1로 만들고, 있으면 버전을 하나 올린다. 저장한 아티팩트를 돌려준다.
    fn publish_artifact(
        &self,
        artifact: &Artifact,
        content: &str,
        note: Option<&str>,
    ) -> Result<Artifact, StoreError>;
    fn get_artifact(&self, id: &ArtifactId) -> Result<Option<Artifact>, StoreError>;
    /// `project`가 있으면 그 프로젝트의 것만. 최근에 고친 것이 먼저 온다.
    fn list_artifacts(&self, project: Option<&ProjectId>) -> Result<Vec<Artifact>, StoreError>;
    /// `version`이 없으면 마지막 버전.
    fn artifact_version(
        &self,
        id: &ArtifactId,
        version: Option<u32>,
    ) -> Result<Option<ArtifactVersion>, StoreError>;
    /// 모든 판(내용 없이), 최근 판이 먼저 온다.
    fn artifact_versions(&self, id: &ArtifactId) -> Result<Vec<ArtifactVersionInfo>, StoreError>;
    fn delete_artifact(&self, id: &ArtifactId) -> Result<(), StoreError>;
}
