//! 프로젝트 유스케이스: 프로젝트·코디네이터·스레드·아티팩트.
//!
//! - 프로젝트를 만들면 코디네이터 대화를 함께 만든다. 코디네이터는 사용자의 요청을 받아 스레드를 띄우고,
//!   스레드 결과를 모아 사용자에게 정리해 준다. 라우터 백엔드면 코디네이터는 늘 Claude로 보낸다.
//! - 스레드는 프로젝트 작업 폴더에서 전용 워크트리로 일하는 보통 세션이다. 첫 메시지에 프로젝트 지침·메모리를 붙인다.
//! - 스레드 턴이 끝나면 그 결과를 코디네이터에게 메시지로 넘긴다. 코디네이터가 턴 중이면 세션 수신함에
//!   쌓였다가 다음 모델 요청에 한꺼번에 들어가므로 따로 묶지 않아도 된다.
//! - 도구가 세션 관리자를 써야 하는데 도구는 세션 관리자보다 먼저 만든다. 그래서 세션 관리자는 나중에 붙인다.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use domain::{
    event::{AgentEvent, EventSink, TurnEndReason},
    ids::{ArtifactId, ProjectId, SessionId},
    panel::{WorkspaceTab, WorkspaceTabKind},
    project::{Artifact, Project, ProjectRole, ProjectSession, ProjectStore},
    session::StoreError,
};
use tokio::sync::broadcast::error::RecvError;

use crate::{ConversationOptions, Session, SessionManager, TurnNotice, session::now_millis};

/// 코디네이터에게 넘길 스레드 결과의 최대 글자 수.
const RELAY_CHARS: usize = 6000;
/// `thread_read`가 돌려줄 최대 글자 수.
const READ_CHARS: usize = 12000;
/// 아티팩트 내용의 최대 크기(바이트).
pub const ARTIFACT_MAX_BYTES: usize = 4 * 1024 * 1024;

/// 코디네이터가 첫 메시지로 받는 역할 설명.
const COORDINATOR_ROLE: &str = "너는 이 프로젝트의 코디네이터다. 사용자는 너와만 대화한다.
- 사용자의 요청을 받으면 직접 코딩하지 말고, 일 하나마다 `thread_start`로 스레드(코딩 에이전트)를 띄운다. 브리프에는 목표, 관련 파일·영역, 완료 기준을 적는다. 서로 다른 파일을 건드리는 일은 스레드를 나눠 병렬로 돌린다.
- 스레드가 턴을 끝내면 `<thread-update>` 메시지로 결과가 온다. 여러 개가 한꺼번에 올 수 있다. 사용자에게는 결론부터 짧게 정리해 전한다. 스레드가 막혔거나 사용자 결정이 필요할 때만 묻는다.
- 스레드에 추가 지시나 답을 줄 때는 `thread_message`, 자세한 진행을 볼 때는 `thread_read`를 쓴다. 끝난 스레드는 `thread_resolve`로 정리한다.
- 사용자가 골라야 하는 갈림길은 `ask_user`로 결정 카드를 띄운다(추천안을 첫 번째에). 답은 다음 사용자 메시지로 온다.
- 다음 스레드가 다시 물어야 할 사실(사용자 선호, 결정, 저장소 사실)은 `project_memory_write`로 프로젝트 메모리에 남긴다.
- 보고서·설계·화면 시안처럼 보여 줄 결과물은 `artifact_publish`로 발행하면 사용자 화면의 아티팩트 패널에 뜬다.
- 되돌리기 어려운 일(머지, 푸시, 대량 삭제, 외부로 메시지 보내기)은 사용자 승인 없이 스레드에 시키지 않는다.";

/// 스레드가 첫 메시지로 받는 역할 설명.
const THREAD_ROLE: &str = "너는 이 프로젝트의 스레드(작업자)다. 코디네이터가 맡긴 일을 끝까지 한다.
- 작업 폴더는 너만의 git 워크트리·브랜치다. 커밋은 해도 되지만 푸시·머지는 지시가 있을 때만 한다.
- 턴을 마칠 때 마지막 글은 코디네이터가 읽을 보고다. 결과, 확인한 방법, 남은 일·막힌 점을 짧게 쓴다. 사용자 결정이 필요하면 무엇을 골라야 하는지 분명히 적는다.
- 다음 작업자가 알아야 할 사실은 `project_memory_write`로 프로젝트 메모리에 남긴다.
- 문서·HTML 화면 같은 결과물은 `artifact_publish`로 발행한다.";

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("project not found")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error("the session manager is not ready")]
    NotReady,
}

/// 스레드 하나의 요약.
#[derive(Debug, Clone)]
pub struct ThreadSummary {
    pub session: SessionId,
    pub title: Option<String>,
    pub running: bool,
    pub resolved: bool,
    pub branch: Option<String>,
    pub work_dir: Option<String>,
    pub created_at: u64,
}

/// 프로젝트 화면에 필요한 것 전부.
#[derive(Debug, Clone)]
pub struct ProjectDetail {
    pub project: Project,
    pub threads: Vec<ThreadSummary>,
    pub artifacts: Vec<Artifact>,
}

/// 새 프로젝트 입력.
#[derive(Debug, Clone, Default)]
pub struct NewProject {
    pub name: String,
    pub work_dir: Option<String>,
    pub instructions: String,
}

/// 프로젝트 고치기. `None`이면 그대로 둔다.
#[derive(Debug, Clone, Default)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub work_dir: Option<Option<String>>,
    pub instructions: Option<String>,
    pub memory: Option<String>,
}

/// 아티팩트 발행 입력.
#[derive(Debug, Clone)]
pub struct Publish {
    /// 있으면 그 아티팩트의 새 버전, 없으면 새 아티팩트.
    pub id: Option<ArtifactId>,
    pub title: String,
    pub kind: String,
    pub content: String,
    pub note: Option<String>,
}

pub struct ProjectService {
    store: Arc<dyn ProjectStore>,
    sessions: OnceLock<Arc<SessionManager>>,
}

impl ProjectService {
    pub fn new(store: Arc<dyn ProjectStore>) -> Self {
        Self {
            store,
            sessions: OnceLock::new(),
        }
    }

    /// 세션 관리자를 붙인다. 한 번만 붙는다.
    pub fn attach(&self, sessions: Arc<SessionManager>) {
        let _ = self.sessions.set(sessions);
    }

    pub fn sessions(&self) -> Result<&Arc<SessionManager>, ProjectError> {
        self.sessions.get().ok_or(ProjectError::NotReady)
    }

    pub fn store(&self) -> &Arc<dyn ProjectStore> {
        &self.store
    }

    pub fn list(&self) -> Result<Vec<Project>, ProjectError> {
        Ok(self.store.list_projects()?)
    }

    pub fn get(&self, id: &ProjectId) -> Result<Project, ProjectError> {
        self.store.get_project(id)?.ok_or(ProjectError::NotFound)
    }

    /// 세션이 속한 프로젝트와 역할.
    pub fn link(&self, session: &SessionId) -> Option<ProjectSession> {
        match self.store.session_link(session) {
            Ok(link) => link,
            Err(error) => {
                tracing::error!(%error, %session, "failed to read the project link");
                None
            }
        }
    }

    pub fn links(&self) -> Vec<ProjectSession> {
        self.store.all_session_links().unwrap_or_else(|error| {
            tracing::error!(%error, "failed to read project links");
            Vec::new()
        })
    }

    /// 프로젝트와 코디네이터 대화를 만든다.
    pub fn create(&self, input: NewProject) -> Result<Project, ProjectError> {
        let name = input.name.trim().to_owned();
        if name.is_empty() {
            return Err(ProjectError::Invalid("name must not be empty".into()));
        }
        let work_dir = clean_dir(input.work_dir)?;
        let sessions = self.sessions()?;
        let mut project = Project {
            id: ProjectId::new(uuid::Uuid::new_v4().to_string()),
            name,
            work_dir,
            instructions: input.instructions,
            memory: String::new(),
            coordinator: None,
            created_at: now_millis(),
        };
        self.store.create_project(&project)?;
        let coordinator = sessions.create(ConversationOptions::default())?;
        coordinator.set_title(&format!("{} · 코디네이터", project.name));
        self.store.link_session(&ProjectSession {
            session: coordinator.id().clone(),
            project: project.id.clone(),
            role: ProjectRole::Coordinator,
            resolved: false,
        })?;
        project.coordinator = Some(coordinator.id().clone());
        self.store.update_project(&project)?;
        Ok(project)
    }

    pub fn update(&self, id: &ProjectId, patch: ProjectPatch) -> Result<Project, ProjectError> {
        let mut project = self.get(id)?;
        if let Some(name) = patch.name {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return Err(ProjectError::Invalid("name must not be empty".into()));
            }
            project.name = name;
        }
        if let Some(work_dir) = patch.work_dir {
            project.work_dir = clean_dir(work_dir)?;
        }
        if let Some(instructions) = patch.instructions {
            project.instructions = instructions;
        }
        if let Some(memory) = patch.memory {
            project.memory = memory;
        }
        self.store.update_project(&project)?;
        Ok(project)
    }

    /// 프로젝트를 지운다. 세션(코디네이터·스레드)과 아티팩트는 일반 목록으로 남는다.
    pub fn delete(&self, id: &ProjectId) -> Result<(), ProjectError> {
        self.get(id)?;
        Ok(self.store.delete_project(id)?)
    }

    pub fn detail(&self, id: &ProjectId) -> Result<ProjectDetail, ProjectError> {
        let project = self.get(id)?;
        let sessions = self.sessions()?;
        let threads = self
            .store
            .project_sessions(id)?
            .into_iter()
            .filter(|link| link.role == ProjectRole::Thread)
            .filter_map(|link| {
                let session = sessions.get(&link.session)?;
                let meta = session.meta();
                Some(ThreadSummary {
                    session: link.session,
                    title: meta.title,
                    running: session.is_running(),
                    resolved: link.resolved,
                    branch: meta.branch,
                    work_dir: meta.work_dir,
                    created_at: meta.created_at,
                })
            })
            .collect();
        let artifacts = self.store.list_artifacts(Some(id))?;
        Ok(ProjectDetail {
            project,
            threads,
            artifacts,
        })
    }

    /// 프로젝트에 스레드를 띄우고 브리프를 첫 메시지로 보낸다.
    pub fn start_thread(
        &self,
        id: &ProjectId,
        title: &str,
        brief: &str,
    ) -> Result<Arc<Session>, ProjectError> {
        if brief.trim().is_empty() {
            return Err(ProjectError::Invalid("brief must not be empty".into()));
        }
        let project = self.get(id)?;
        let sessions = self.sessions()?;
        let session = match &project.work_dir {
            Some(dir) if sessions.supports_work_dir() => sessions
                .create_in(Path::new(dir), true)
                .map_err(ProjectError::Invalid)?,
            _ => sessions.create(ConversationOptions::default())?,
        };
        self.store.link_session(&ProjectSession {
            session: session.id().clone(),
            project: project.id.clone(),
            role: ProjectRole::Thread,
            resolved: false,
        })?;
        let title = title.trim();
        if !title.is_empty() {
            session.set_title(title);
        }
        self.deliver(&session, brief.to_owned(), brief.to_owned());
        Ok(session)
    }

    /// 사용자(또는 코디네이터)가 세션에 메시지를 보낸다. 프로젝트 세션이면 맥락을 붙인다.
    pub fn send(&self, session: &Session, text: String) {
        self.deliver(session, text.clone(), text);
    }

    /// 프로젝트 세션의 첫 메시지에는 역할·지침·메모리를 붙이고, 라우터면 코디네이터를 Claude로 보낸다.
    fn deliver(&self, session: &Session, shown: String, text: String) {
        let Some(link) = self.link(session.id()) else {
            session.send_as(shown, text);
            return;
        };
        let mut text = text;
        if is_first_message(session)
            && let Ok(project) = self.get(&link.project)
        {
            text = format!("{}\n\n{text}", context_block(&project, link.role));
        }
        if link.role == ProjectRole::Coordinator
            && self
                .sessions
                .get()
                .is_some_and(|sessions| sessions.backend().backend == "router")
        {
            text = format!("/claude {text}");
        }
        session.send_as(shown, text);
    }

    /// 코디네이터가 스레드에 메시지를 보낸다. 다른 프로젝트의 세션이면 거절한다.
    pub fn message_thread(
        &self,
        from: &SessionId,
        thread: &SessionId,
        text: &str,
    ) -> Result<(), ProjectError> {
        let session = self.thread_of(from, thread)?;
        let _ = self.store.set_resolved(thread, false);
        self.deliver(
            &session,
            format!("[코디네이터] {text}"),
            format!("<coordinator-message>\n{text}\n</coordinator-message>"),
        );
        Ok(())
    }

    /// 스레드의 최근 대화를 글로 돌려준다.
    pub fn read_thread(
        &self,
        from: &SessionId,
        thread: &SessionId,
    ) -> Result<String, ProjectError> {
        self.thread_of(from, thread)?;
        self.read_session(thread)
    }

    /// 세션의 상태와 최근 대화를 글로 돌려준다.
    pub fn read_session(&self, thread: &SessionId) -> Result<String, ProjectError> {
        let session = self
            .sessions()?
            .get(thread)
            .ok_or_else(|| ProjectError::Invalid(format!("대화를 찾지 못했습니다: {thread}")))?;
        let events = self.sessions()?.saved_events(thread)?;
        let meta = session.meta();
        let mut out = format!(
            "스레드 {} `{}` — {}\n",
            thread,
            meta.title.unwrap_or_default(),
            if session.is_running() {
                "진행 중"
            } else {
                "대기"
            }
        );
        if let Some(branch) = meta.branch {
            out.push_str(&format!("브랜치: {branch}\n"));
        }
        out.push_str(&transcript(&events));
        Ok(tail_chars(&out, READ_CHARS))
    }

    pub fn resolve_thread(
        &self,
        from: &SessionId,
        thread: &SessionId,
        resolved: bool,
    ) -> Result<(), ProjectError> {
        self.thread_of(from, thread)?;
        Ok(self.store.set_resolved(thread, resolved)?)
    }

    /// `from`과 같은 프로젝트의 스레드.
    fn thread_of(
        &self,
        from: &SessionId,
        thread: &SessionId,
    ) -> Result<Arc<Session>, ProjectError> {
        let mine = self
            .link(from)
            .ok_or_else(|| ProjectError::Invalid("이 대화는 프로젝트에 속하지 않습니다.".into()))?;
        let theirs = self
            .link(thread)
            .filter(|link| link.project == mine.project && link.role == ProjectRole::Thread)
            .ok_or_else(|| {
                ProjectError::Invalid(format!("이 프로젝트의 스레드가 아닙니다: {thread}"))
            })?;
        self.sessions()?
            .get(&theirs.session)
            .ok_or_else(|| ProjectError::Invalid(format!("스레드를 찾지 못했습니다: {thread}")))
    }

    /// 세션이 속한 프로젝트.
    pub fn project_of(&self, session: &SessionId) -> Result<Project, ProjectError> {
        let link = self
            .link(session)
            .ok_or_else(|| ProjectError::Invalid("이 대화는 프로젝트에 속하지 않습니다.".into()))?;
        self.get(&link.project)
    }

    /// 프로젝트 정보를 모델이 읽을 글로.
    pub fn describe(&self, session: &SessionId) -> Result<String, ProjectError> {
        let project = self.project_of(session)?;
        let detail = self.detail(&project.id)?;
        let mut out = format!(
            "프로젝트: {}\n작업 폴더: {}\n\n## 지침\n{}\n\n## 메모리\n{}\n\n## 스레드\n",
            project.name,
            project.work_dir.as_deref().unwrap_or("(없음)"),
            or_none(&project.instructions),
            or_none(&project.memory),
        );
        if detail.threads.is_empty() {
            out.push_str("(없음)\n");
        }
        for thread in &detail.threads {
            let state = if thread.running {
                "진행 중"
            } else if thread.resolved {
                "해결됨"
            } else {
                "대기"
            };
            out.push_str(&format!(
                "- {} `{}` — {state}{}\n",
                thread.session,
                thread.title.as_deref().unwrap_or(""),
                thread
                    .branch
                    .as_ref()
                    .map(|branch| format!(", 브랜치 {branch}"))
                    .unwrap_or_default()
            ));
        }
        out.push_str("\n## 아티팩트\n");
        if detail.artifacts.is_empty() {
            out.push_str("(없음)\n");
        }
        for artifact in &detail.artifacts {
            out.push_str(&format!(
                "- {} `{}` ({}, v{})\n",
                artifact.id, artifact.title, artifact.kind, artifact.version
            ));
        }
        Ok(out)
    }

    /// 프로젝트 메모리를 통째로 바꾸거나(`replace`) 끝에 덧붙인다.
    pub fn write_memory(
        &self,
        session: &SessionId,
        text: &str,
        replace: bool,
    ) -> Result<String, ProjectError> {
        let mut project = self.project_of(session)?;
        if replace {
            project.memory = text.trim().to_owned();
        } else {
            if !project.memory.trim().is_empty() {
                project.memory.push('\n');
            }
            project.memory.push_str(text.trim());
        }
        self.store.update_project(&project)?;
        Ok(project.memory)
    }

    /// 아티팩트를 발행하고(새 버전) 세션 화면에 아티팩트 탭을 연다.
    pub fn publish(
        &self,
        session: Option<&SessionId>,
        sink: Option<&dyn EventSink>,
        input: Publish,
    ) -> Result<Artifact, ProjectError> {
        if input.content.len() > ARTIFACT_MAX_BYTES {
            return Err(ProjectError::Invalid(format!(
                "아티팩트가 너무 큽니다({} 바이트, 최대 {ARTIFACT_MAX_BYTES}).",
                input.content.len()
            )));
        }
        let kind = input.kind.trim().to_lowercase();
        if kind.is_empty() {
            return Err(ProjectError::Invalid("kind must not be empty".into()));
        }
        let previous = match &input.id {
            Some(id) => Some(
                self.store
                    .get_artifact(id)?
                    .ok_or_else(|| ProjectError::Invalid(format!("아티팩트가 없습니다: {id}")))?,
            ),
            None => None,
        };
        let project = session
            .and_then(|session| self.link(session))
            .map(|link| link.project);
        let title = match input.title.trim() {
            "" => previous
                .as_ref()
                .map_or_else(|| "제목 없음".to_owned(), |artifact| artifact.title.clone()),
            title => title.to_owned(),
        };
        let now = now_millis();
        let artifact = Artifact {
            id: input
                .id
                .unwrap_or_else(|| ArtifactId::new(uuid::Uuid::new_v4().to_string())),
            title,
            kind,
            project,
            session: session.cloned(),
            version: 0,
            created_at: now,
            updated_at: now,
        };
        let saved =
            self.store
                .publish_artifact(&artifact, &input.content, input.note.as_deref())?;
        if let Some(sink) = sink {
            sink.emit(AgentEvent::TabOpened {
                tab: artifact_tab(&saved),
            });
        }
        Ok(saved)
    }

    /// 세션의 작업 폴더(아티팩트를 파일에서 읽을 때 상대 경로의 기준).
    pub fn work_dir(&self, session: &SessionId) -> Option<PathBuf> {
        let meta = self.sessions.get()?.get(session)?.meta();
        meta.work_dir.map(PathBuf::from)
    }

    /// 스레드 턴이 끝나면 코디네이터에게 결과를 넘긴다. 서버가 끝날 때까지 돈다.
    pub async fn run_relay(self: Arc<Self>) {
        let Ok(sessions) = self.sessions() else {
            tracing::error!("project relay started before the session manager was attached");
            return;
        };
        let mut notices = sessions.subscribe_turns();
        loop {
            let notice = match notices.recv().await {
                Ok(notice) => notice,
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "project relay fell behind turn notices");
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            self.relay(&notice);
        }
    }

    fn relay(&self, notice: &TurnNotice) {
        let Some(link) = self.link(&notice.session) else {
            return;
        };
        if link.role != ProjectRole::Thread {
            return;
        }
        let Some(coordinator) = self
            .get(&link.project)
            .ok()
            .and_then(|project| project.coordinator)
            .and_then(|id| self.sessions.get()?.get(&id))
        else {
            return;
        };
        let title = notice.title.as_deref().unwrap_or("스레드");
        let state = match notice.reason {
            TurnEndReason::Completed => "completed",
            TurnEndReason::Cancelled => "cancelled",
            TurnEndReason::Error => "error",
            _ => "stopped",
        };
        let text = tail_chars(notice.text.trim(), RELAY_CHARS);
        self.deliver(
            &coordinator,
            format!("[스레드 업데이트] {title} · {}", state_label(&notice.reason)),
            format!(
                "<thread-update thread=\"{}\" title=\"{}\" state=\"{state}\">\n{text}\n</thread-update>",
                notice.session,
                title.replace('"', "'")
            ),
        );
    }

    /// 스레드 턴 끝은 코디네이터가 정리해 알리므로 푸시하지 않는다. 코디네이터는 코딩 세션처럼 알린다.
    pub fn push_policy(&self, session: &SessionId) -> Option<bool> {
        match self.link(session)?.role {
            ProjectRole::Thread => Some(false),
            ProjectRole::Coordinator => Some(true),
        }
    }
}

/// 아티팩트를 보여 줄 우측 패널 탭.
pub fn artifact_tab(artifact: &Artifact) -> WorkspaceTab {
    WorkspaceTab {
        id: format!("artifact-{}", artifact.id),
        title: artifact.title.clone(),
        kind: WorkspaceTabKind::Artifact {
            artifact: artifact.id.as_str().to_owned(),
        },
    }
}

fn state_label(reason: &TurnEndReason) -> &'static str {
    match reason {
        TurnEndReason::Completed => "완료",
        TurnEndReason::Cancelled => "취소",
        TurnEndReason::Error => "실패",
        _ => "멈춤",
    }
}

fn or_none(text: &str) -> &str {
    if text.trim().is_empty() {
        "(없음)"
    } else {
        text
    }
}

fn context_block(project: &Project, role: ProjectRole) -> String {
    let role_text = match role {
        ProjectRole::Coordinator => COORDINATOR_ROLE,
        ProjectRole::Thread => THREAD_ROLE,
    };
    format!(
        "<peter-project name=\"{}\" role=\"{}\">\n{role_text}\n\n## 프로젝트 지침\n{}\n\n## 프로젝트 메모리\n{}\n</peter-project>",
        project.name.replace('"', "'"),
        role.as_str(),
        or_none(&project.instructions),
        or_none(&project.memory),
    )
}

/// 아직 사용자 메시지가 한 번도 없었는지.
fn is_first_message(session: &Session) -> bool {
    let (events, _) = session.log().subscribe(0);
    !events
        .iter()
        .any(|entry| matches!(entry.event, AgentEvent::UserMessage { .. }))
}

/// 사용자 메시지와 모델 글만 남긴 대화록.
fn transcript(events: &[domain::event::SessionEvent]) -> String {
    let mut out = String::new();
    let mut text = String::new();
    let mut tools = 0usize;
    let flush = |out: &mut String, text: &mut String, tools: &mut usize| {
        if *tools > 0 {
            out.push_str(&format!("(도구 {tools}회)\n"));
            *tools = 0;
        }
        if !text.trim().is_empty() {
            out.push_str(&format!("[assistant]\n{}\n", text.trim()));
        }
        text.clear();
    };
    for entry in events {
        match &entry.event {
            AgentEvent::UserMessage { text: message, .. } => {
                flush(&mut out, &mut text, &mut tools);
                out.push_str(&format!("[user]\n{}\n", message.trim()));
            }
            AgentEvent::TextDelta { text: delta } => text.push_str(delta),
            AgentEvent::ToolCallRunning { .. } => tools += 1,
            AgentEvent::Error { message } => {
                flush(&mut out, &mut text, &mut tools);
                out.push_str(&format!("[error] {message}\n"));
            }
            AgentEvent::TurnFinished { .. } => flush(&mut out, &mut text, &mut tools),
            _ => {}
        }
    }
    flush(&mut out, &mut text, &mut tools);
    out
}

/// 뒤쪽 `max`글자만 남긴다(결론은 보통 끝에 있다).
fn tail_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let tail: String = text.chars().skip(count - max).collect();
    format!("…(앞부분 생략)\n{tail}")
}

/// 비었으면 `None`, 아니면 이미 있는 절대 경로 폴더여야 한다.
fn clean_dir(dir: Option<String>) -> Result<Option<String>, ProjectError> {
    let Some(dir) = dir
        .map(|dir| dir.trim().to_owned())
        .filter(|dir| !dir.is_empty())
    else {
        return Ok(None);
    };
    let path = Path::new(&dir);
    if !path.is_absolute() || !path.is_dir() {
        return Err(ProjectError::Invalid(format!(
            "work_dir must be an existing absolute folder: {dir}"
        )));
    }
    Ok(Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_keeps_messages_and_text() {
        let events: Vec<domain::event::SessionEvent> = [
            AgentEvent::UserMessage {
                text: "do it".into(),
                queued: false,
            },
            AgentEvent::TurnStarted,
            AgentEvent::TextDelta {
                text: "done ".into(),
            },
            AgentEvent::TextDelta { text: "now".into() },
            AgentEvent::TurnFinished {
                reason: TurnEndReason::Completed,
            },
        ]
        .into_iter()
        .enumerate()
        .map(|(index, event)| domain::event::SessionEvent {
            seq: index as u64 + 1,
            at_ms: None,
            event,
        })
        .collect();
        assert_eq!(
            transcript(&events),
            "[user]\ndo it\n[assistant]\ndone now\n"
        );
    }

    #[test]
    fn tail_keeps_the_end() {
        assert_eq!(tail_chars("abcdef", 3), "…(앞부분 생략)\ndef");
        assert_eq!(tail_chars("abc", 3), "abc");
    }
}
