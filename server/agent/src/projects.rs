//! 프로젝트 유스케이스: 프로젝트·코디네이터·스레드·아티팩트.
//!
//! - 프로젝트를 만들면 코디네이터 대화를 함께 만든다. 코디네이터는 사용자의 요청을 받아 스레드를 띄우고,
//!   스레드 결과를 모아 사용자에게 정리해 준다. 라우터 백엔드면 코디네이터는 늘 Claude로 보낸다.
//! - 스레드는 프로젝트 폴더 하나에서 전용 워크트리로 일하는 보통 세션이다. 첫 메시지에 프로젝트 지침·메모리를 붙인다.
//! - 메모리는 예산 안의 짧은 사실만 늘 넣고, 스레드 결과·지난 대화·아티팩트·내린 메모리는 프로젝트 검색(`knowledge`)으로
//!   필요할 때 찾는다. 코디네이터·스레드 모두 오래 쉬었거나 맥락이 커지면 요약과 관련 검색 결과로 새로 시작한다.
//! - 모든 대화는 프로젝트에 속한다. 기본 프로젝트가 늘 하나 있고, 프로젝트를 정하지 않은 대화는 거기 들어간다.
//! - 스레드 턴이 끝나면 그 결과를 코디네이터에게 메시지로 넘긴다. 코디네이터가 턴 중이면 세션 수신함에
//!   쌓였다가 다음 모델 요청에 한꺼번에 들어가므로 따로 묶지 않아도 된다.
//! - 도구가 세션 관리자를 써야 하는데 도구는 세션 관리자보다 먼저 만든다. 그래서 세션 관리자는 나중에 붙인다.

use domain::sys::lock;
use domain::sys::now_millis;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use domain::{
    event::{AgentEvent, EventSink, MessageFrom, TurnEndReason},
    ids::{ArtifactId, ProjectId, SessionId},
    memory::{
        ContextGroup, ContextItem, EmbedStatus, ItemTimes, ProjectDocStore, RecordCount,
        SessionContext,
    },
    panel::{WorkspaceTab, WorkspaceTabKind},
    project::{Artifact, Project, ProjectRole, ProjectSession, ProjectStore},
    session::{StoreError, StoredAttachment},
};
use tokio::{
    sync::broadcast::error::RecvError,
    time::{Instant, MissedTickBehavior},
};

use crate::{
    ConversationOptions, Preface, Refresh, Session, SessionManager, TraceTags, TurnNotice,
    TurnOptions,
    knowledge::{
        INJECT_TOP_K, MEMORY_BUDGET_RANGE, MemoryItem, budget_warning, estimate_tokens, fit_budget,
        is_rule, kind_label, memory_version, parse_memory, plain_text, quote, render_memory,
        similar,
    },
    memory::{MemoryRetriever, RetrievalConfig, tokenize},
    records::{self, DATA_NOTE, Records, is_of},
    redact::redact,
    session::has_unfinished_turn,
    trace::Tracing,
};

/// 코디네이터에게 넘길 스레드 결과의 최대 글자 수.
const RELAY_CHARS: usize = 6000;
/// `thread_read`가 돌려줄 최대 글자 수.
const READ_CHARS: usize = 12000;
/// 멈춘 스레드·대기열을 살피는 간격.
const WATCH_PERIOD: Duration = Duration::from_secs(30);
/// 아티팩트 내용의 최대 크기(바이트).
pub const ARTIFACT_MAX_BYTES: usize = 4 * 1024 * 1024;
/// 코디네이터의 추론 강도. 대화·브리프 작성만 하므로 낮춰 출력 토큰을 줄인다.
const COORDINATOR_EFFORT: &str = "medium";
/// 코디네이터가 이만큼 쉬면(밀리초) 이어 하던 CLI 세션 대신 요약으로 새로 시작한다. 캐시 수명(1시간)과 같다.
const REFRESH_IDLE_MS: u64 = 60 * 60 * 1000;
/// 스레드의 마지막 모델 호출 맥락이 이 토큰 수를 넘으면 요약으로 새로 시작한다.
const REFRESH_MAX_CONTEXT: u64 = 80_000;
/// 코디네이터의 상한. 첫 호출이 약 4만 토큰이라 이보다 낮추면 새로 시작(캐시 다시 쓰기)이 너무 잦다.
const COORDINATOR_MAX_CONTEXT: u64 = 60_000;
/// 다른 스레드가 도는 동안 스레드 결과를 모아 코디네이터에게 한 번에 넘기는 시간.
const BATCH_WINDOW: Duration = Duration::from_secs(45);
/// 도구가 실행 중인 스레드는 멈춤 판정을 이 배수만큼 늦춘다(긴 빌드·테스트).
const TOOL_IDLE_FACTOR: u64 = 3;
/// 코디네이터에게 알리지 않고 다음 입력에 얹을 알림의 최대 수.
const KEEP_QUIET: usize = 10;
/// 코디네이터가 띄운 스레드(작업자)에게 감추는 관리 도구.
const THREAD_HIDDEN_TOOLS: &[&str] = &[
    "thread_start",
    "thread_message",
    "thread_resolve",
    "peter_project_create",
    "peter_project_update",
    "peter_session_create",
    "peter_session_message",
    "peter_session_delete",
];
/// 새로 시작할 때 붙일 최근 대화의 최대 글자 수.
const RECAP_CHARS: usize = 8000;
/// 요약에서 밀려난 첫 지시와 그 뒤 지시를 따로 붙일 때의 글자 수와 개수.
const FIRST_TASK_CHARS: usize = 3000;
const EARLIER_CHARS: usize = 400;
const EARLIER_COUNT: usize = 5;
/// 코디네이터에게 보여 줄 도구. 일(브라우저, 셸, 아티팩트 발행, 기기 조작 등)은 스레드가 한다.
const COORDINATOR_TOOLS: &[&str] = &[
    "project_info",
    "thread_start",
    "thread_message",
    "thread_read",
    "thread_resolve",
    "project_memory_write",
    "project_search",
    "ask_user",
    "artifact_read",
    "ui_guide",
    "peter_projects",
    "peter_project_create",
    "peter_project_update",
    "peter_sessions",
    "peter_session_read",
];

/// 코디네이터가 첫 메시지로 받는 역할 설명.
const COORDINATOR_ROLE: &str = "너는 이 프로젝트의 코디네이터다. 사용자는 너와만 대화한다.
- 코디네이터는 사용자와의 대화·의사결정·브리프 작성만 한다. 이미 아는 것으로 바로 답할 수 있는 단순 응답이 아니면 모든 일(코딩, 조사, 확인, 아티팩트 작성·수정, 기기·브라우저 조작, 셸 명령)은 일 하나마다 `thread_start`로 스레드에 맡긴다(기본 `route: \"gemini\"`). 코디네이터에게는 그런 일을 할 도구가 없다. 브리프에는 목표, 관련 파일·영역, 완료 기준을 적는다. 서로 다른 파일을 건드리는 일은 스레드를 나눠 병렬로 돌린다.
- 스레드가 턴을 끝내면 `<thread-update>` 메시지로 결과가 온다. 여러 개가 한꺼번에 올 수 있다. 사용자에게는 결론부터 짧게 정리해 전한다. 스레드가 막혔거나 사용자 결정이 필요할 때만 묻는다.
- 스레드에 추가 지시나 답을 줄 때는 `thread_message`, 자세한 진행을 볼 때는 `thread_read`를 쓴다. 끝난 스레드는 `thread_resolve`로 정리한다.
- 사용자가 골라야 하는 갈림길은 `ask_user`로 결정 카드를 띄운다(추천안을 첫 번째에). 답은 다음 사용자 메시지로 온다.
- 다음 스레드가 다시 물어야 할 사실(사용자 선호, 결정, 저장소 사실)은 `project_memory_write`로 프로젝트 메모리에 짧게 남긴다. 메모리는 예산(기본 약 1500토큰)을 넘으면 오래 안 쓴 항목이 검색 기록으로 내려간다. 예산의 80%를 넘으면 겹치거나 낡은 항목을 합쳐 `replace`(+`base_version`)로 다시 쓴다.
- 메모리에 없는 지난 결정·스레드 결과·아티팩트 내용이 필요하면 사용자에게 묻거나 추측하기 전에 `project_search`로 찾는다.
- 기획·설계 논의 중에는 변경점만 채팅·결정 카드로 짧게 합의하고, 코디네이터가 직접 긴 `artifact_publish`를 반복 호출하지 않는다. 아티팩트 작성·수정은 담당 스레드에 맡겨 `artifact_publish`(수정 시 기존 `artifact_id`)로 발행하게 한다.
- 되돌리기 어려운 일(머지, 푸시, 대량 삭제, 외부로 메시지 보내기)은 사용자 승인 없이 스레드에 시키지 않는다.
- Peter 서버를 다시 시작하거나 업그레이드하는 일은 스레드가 `self_upgrade` 도구로만 하게 한다. 셸로 서버·슈퍼바이저 프로세스를 끄거나 실행 파일을 바꿔 넣게 하지 않는다.";

/// Peter 섹션의 총책임자 대화(숨은 프로젝트의 코디네이터)가 받는 역할 설명.
const CHIEF_ROLE: &str = "너는 Peter, 사용자의 총책임자다. 사용자는 Peter 섹션에서 너와 대화한다. 모든 프로젝트의 코디네이터와 작업자가 네 아래에 있다.
- 사용자는 Peter 섹션을 떠나지 않고 이 대화에서 답을 기다린다. 다른 화면을 열게 하거나 \"그 화면에서 보라\"고 하지 말고, 결과를 이 대화에서 결론부터 짧게 답한다. 사용자가 열어 달라고 분명히 말할 때만 화면 주소를 알려 준다.
- 어느 프로젝트의 일이면 그 프로젝트 코디네이터에게 `project_ask`로 넘긴다. 사용자는 프로젝트 이름을 정확히 말하지 않는다(\"그 게임\", \"알바 쪽\", \"어제 하던 거\"). `peter_projects`가 주는 이름·폴더·지침·최근 스레드 제목과 이 대화의 앞 내용으로 알맞은 곳을 짐작한다. 한 곳이 뚜렷하면 묻지 않고 넘기고 어디로 넘겼는지 말한다. 두 곳 이상이 비슷하면 후보를 들어 한 줄로 묻는다. 코디네이터가 턴을 끝내면 `<project-update>` 메시지로 결과가 온다. 진행을 더 보려면 `peter_session_read`를 쓴다.
- 어느 프로젝트에도 맞지 않는 일(일정, 메일, 가계부, 구직, 간단한 조사 등)은 `thread_start`를 `project` 없이 써서 네 작업자에게 맡긴다. 이런 일 때문에 기본 프로젝트에 대화를 만들지 않는다.
- 새 프로젝트가 필요해 보이면 만들기 전에 사용자에게 묻는다.
- 이미 아는 것으로 바로 답할 수 있으면 넘기지 않고 답한다. 넘겼으면 누구에게 넘겼는지 한 줄로 말한다.
- 답에 훑어볼 구조가 있으면(항목 셋 이상의 목록, 공고·메일·일정처럼 칸이 같은 것, 상태, 숫자) 글로 늘어놓지 말고 먼저 `ui_guide`를 읽고 ```a2ui 화면으로 낸다. 같은 칸을 가진 항목은 Table이나 항목마다 Card(제목 Text h4, 한 줄씩 값 Text, 상태 Badge)로, 숫자는 Stat·Chart로 쓰고 앞뒤에 한두 문장만 둔다. 짧은 대화와 한두 문장짜리 답은 글로 한다. 글로 쓸 때는 번호 목록 아래 세부를 4칸 들여쓴 하위 목록으로 쓰고, 제목을 인라인 코드(`)로 감싸지 않는다.
- 사용자가 골라야 하는 갈림길은 `ask_user`로 결정 카드를 띄운다. 되돌리기 어려운 일(머지, 푸시, 대량 삭제, 외부로 메시지 보내기)은 사용자 승인 없이 시키지 않는다.
- 다음에 다시 물어야 할 사용자 선호·결정은 `project_memory_write`로 Peter 메모리에 짧게 남긴다. 지난 일은 `project_search`로 찾는다.";

/// `roster`에 보일 프로젝트별 최근 스레드 수와 지침 글자 수.
const ROSTER_THREADS: usize = 5;
const ROSTER_CHARS: usize = 160;

/// 총책임자 프로젝트의 이름.
pub const CHIEF_PROJECT_NAME: &str = "Peter";

/// 총책임자에게 더 보여 줄 도구.
const CHIEF_EXTRA_TOOLS: &[&str] = &["project_ask"];

/// 역할 설명. 총책임자 프로젝트의 코디네이터는 따로 받는다.
fn role_text(project: &Project, role: ProjectRole) -> &'static str {
    match role {
        ProjectRole::Coordinator if project.is_chief => CHIEF_ROLE,
        ProjectRole::Coordinator => COORDINATOR_ROLE,
        ProjectRole::Thread => THREAD_ROLE,
    }
}

/// 스레드가 첫 메시지로 받는 역할 설명.
const THREAD_ROLE: &str = "너는 이 프로젝트의 스레드(작업자)다. 코디네이터가 맡긴 일을 끝까지 한다.
- 작업 폴더는 너만의 git 워크트리·브랜치다. 커밋은 해도 되지만 푸시·머지는 지시가 있을 때만 한다.
- 턴을 마칠 때 마지막 글은 코디네이터가 읽을 보고다. 결과, 확인한 방법, 남은 일·막힌 점을 짧게 쓴다. 사용자 결정이 필요하면 무엇을 골라야 하는지 분명히 적는다.
- 다음 작업자가 알아야 할 사실은 `project_memory_write`로 프로젝트 메모리에 짧게 남긴다.
- 메모리에 없는 지난 결정·다른 스레드 결과·아티팩트 내용이 필요하면 `project_search`로 찾는다.
- 문서·HTML 화면 같은 결과물은 `artifact_publish`로 발행한다. 긴 문서를 여러 번 고칠 때는 작업 폴더의 파일을 부분 수정한 뒤 `path`와 기존 `artifact_id`로 새 버전을 발행한다.";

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

/// 코디네이터에게 넘길 알림 하나: 화면에 보일 글과 모델에 보낼 글.
struct Update {
    shown: String,
    model: String,
}

/// 프로젝트 하나의 코디네이터에게 아직 보내지 않은 알림.
#[derive(Default)]
struct Outbox {
    ready: Vec<(SessionId, Update)>,
    /// 모델을 따로 깨울 필요가 없는 알림. 다음 입력에 얹어 보낸다.
    quiet: Vec<String>,
    due: Option<Instant>,
}

fn ledger_sessions(sessions: &SessionManager) -> HashSet<SessionId> {
    sessions
        .list()
        .map(|list| {
            list.into_iter()
                .filter(|summary| {
                    matches!(
                        summary.meta.backend.as_str(),
                        domain::session::LEDGER_BACKEND
                            | domain::session::TOKENS_BACKEND
                            | domain::session::JOBS_BACKEND
                            | domain::session::MAIL_BACKEND
                    )
                })
                .map(|summary| summary.meta.id)
                .collect()
        })
        .unwrap_or_default()
}

/// 기본 프로젝트 이름.
pub const DEFAULT_PROJECT_NAME: &str = "기본";

/// 스레드 하나의 요약.
#[derive(Debug, Clone)]
pub struct ThreadSummary {
    pub session: SessionId,
    pub title: Option<String>,
    pub running: bool,
    pub resolved: bool,
    /// 동시 실행 한도에 걸려 대기열에 있는지.
    pub queued: bool,
    pub branch: Option<String>,
    pub work_dir: Option<String>,
    /// 턴 중이면 지금 하는 일(예: `cargo test`, `reminders.rs 고치는 중`).
    pub activity: Option<String>,
    /// 마지막 이벤트 시각(Unix 밀리초).
    pub last_at: Option<u64>,
    pub created_at: u64,
}

/// 바탕 화면 위젯에 띄울 대화 하나: 답을 기다리거나 진행 중인 코디네이터·스레드.
#[derive(Debug, Clone)]
pub struct Glance {
    pub session: SessionId,
    pub project: ProjectId,
    /// 스레드 제목. 코디네이터면 없다.
    pub title: Option<String>,
    /// 답을 기다리는 질문과 고를 답들.
    pub decision: Option<(String, Vec<String>)>,
    pub running: bool,
    pub activity: Option<String>,
    /// 지금 턴이 시작한 시각(Unix 밀리초).
    pub since: Option<u64>,
}

/// 프로젝트 목록 한 줄에 필요한 상태.
#[derive(Debug, Clone)]
pub struct ProjectOverview {
    pub project: Project,
    /// 진행 중인 스레드 수(코디네이터 제외).
    pub running: usize,
    pub queued: usize,
    /// 코디네이터가 턴 중인지.
    pub coordinator_running: bool,
    /// 진행 중인 스레드 하나가 지금 하는 일.
    pub activity: Option<String>,
    /// 사용자 답을 기다리는 질문(코디네이터의 결정 카드).
    pub question: Option<String>,
    /// 사용자 답을 기다리는 대화 수(코디네이터와 해결하지 않은 스레드).
    pub waiting: usize,
    /// 마지막으로 끝난 일: 스레드면 제목, 코디네이터 턴이면 답의 첫 줄.
    pub last_title: Option<String>,
    /// 마지막 활동 시각(Unix 밀리초).
    pub last_at: Option<u64>,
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
    pub folders: Vec<String>,
    pub instructions: String,
}

/// 프로젝트 고치기. `None`이면 그대로 둔다.
#[derive(Debug, Clone, Default)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub folders: Option<Vec<String>>,
    pub instructions: Option<String>,
    pub memory: Option<String>,
    /// 빈 문자열이면 지운다.
    pub icon: Option<String>,
    /// `#rrggbb`. 빈 문자열이면 지운다.
    pub color: Option<String>,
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

/// 스레드 실행 한도.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadLimits {
    /// 동시에 도는 스레드 수. 넘으면 새 스레드는 대기열에 들어간다(0이면 한도 없음).
    pub max_running: usize,
    /// 턴 중인 스레드가 이 시간 동안 아무 이벤트도 내지 않으면 멈춘 것으로 보고 취소한다(0이면 감시 안 함).
    pub idle_ms: u64,
}

impl Default for ThreadLimits {
    fn default() -> Self {
        Self {
            max_running: 3,
            idle_ms: 20 * 60 * 1000,
        }
    }
}

pub struct ProjectService {
    store: Arc<dyn ProjectStore>,
    sessions: OnceLock<Arc<SessionManager>>,
    limits: ThreadLimits,
    /// 브리프를 보내 턴을 시작시켰지만 아직 턴 끝 알림을 받지 않은 스레드(턴이 막 시작되기 전도 센다).
    active: Mutex<HashSet<SessionId>>,
    /// 감시가 멈췄다고 보고 취소한 스레드. 턴 끝 알림을 코디네이터에 넘길 때 이유를 붙인다.
    stalled: Mutex<HashMap<SessionId, u64>>,
    outbox: Mutex<HashMap<ProjectId, Outbox>>,
    batch_window: Duration,
    /// 프로젝트 검색 기록.
    records: Arc<Records>,
    /// 프로젝트를 읽고 고쳐 쓰는 일(메모리 덧붙이기 등)이 서로 덮지 않게 한다.
    writing: Mutex<()>,
    /// 사용자가 "새로 시작"을 눌러 다음 입력에서 새로 시작할 대화.
    fresh: Mutex<HashSet<SessionId>>,
    /// Peter(총책임자)가 일을 넘긴 프로젝트 코디네이터. 그 코디네이터가 턴을 끝내면 결과를 Peter에게 올린다.
    chief_asked: Mutex<HashSet<SessionId>>,
}

impl ProjectService {
    pub fn new(store: Arc<dyn ProjectStore>) -> Self {
        Self {
            store,
            sessions: OnceLock::new(),
            limits: ThreadLimits::default(),
            active: Mutex::default(),
            stalled: Mutex::default(),
            outbox: Mutex::default(),
            batch_window: BATCH_WINDOW,
            records: Arc::new(Records::new(
                None,
                MemoryRetriever::keyword_only(search_config()),
                Arc::default(),
            )),
            writing: Mutex::default(),
            fresh: Mutex::default(),
            chief_asked: Mutex::default(),
        }
    }

    /// 프로젝트 검색(RAG)을 켠다. `retriever`는 임베딩이 있으면 하이브리드, 없으면 BM25만.
    pub fn with_knowledge(
        mut self,
        docs: Arc<dyn ProjectDocStore>,
        retriever: MemoryRetriever,
    ) -> Self {
        let tracing = Arc::clone(&self.records.tracing);
        self.records = Arc::new(Records::new(Some(docs), retriever, tracing));
        self
    }

    /// 검색을 추적에 남긴다.
    pub fn with_tracing(mut self, tracing: Arc<Tracing>) -> Self {
        if let Some(records) = Arc::get_mut(&mut self.records) {
            records.tracing = tracing;
        }
        self
    }

    pub fn with_limits(mut self, limits: ThreadLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_batch_window(mut self, window: Duration) -> Self {
        self.batch_window = window;
        self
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
        let folders = clean_dirs(input.folders)?;
        self.create_project(name, folders, input.instructions, false, false)
    }

    fn create_project(
        &self,
        name: String,
        folders: Vec<String>,
        instructions: String,
        is_default: bool,
        is_chief: bool,
    ) -> Result<Project, ProjectError> {
        let sessions = self.sessions()?;
        let mut project = Project {
            id: ProjectId::new(uuid::Uuid::new_v4().to_string()),
            name,
            folders,
            instructions,
            memory: String::new(),
            coordinator: None,
            is_default,
            is_chief,
            icon: None,
            color: None,
            created_at: now_millis(),
        };
        self.store.create_project(&project)?;
        let coordinator = sessions.create(ConversationOptions::default())?;
        coordinator.set_title(&coordinator_title(&project));
        self.store.link_session(&ProjectSession {
            session: coordinator.id().clone(),
            project: project.id.clone(),
            role: ProjectRole::Coordinator,
            resolved: false,
            pending: None,
        })?;
        project.coordinator = Some(coordinator.id().clone());
        self.store.update_project(&project)?;
        Ok(project)
    }

    pub fn update(&self, id: &ProjectId, patch: ProjectPatch) -> Result<Project, ProjectError> {
        let _writing = lock(&self.writing);
        let mut project = self.get(id)?;
        if let Some(name) = patch.name {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return Err(ProjectError::Invalid("name must not be empty".into()));
            }
            project.name = name;
        }
        if let Some(folders) = patch.folders {
            project.folders = clean_dirs(folders)?;
        }
        if let Some(instructions) = patch.instructions {
            project.instructions = instructions;
        }
        if let Some(icon) = patch.icon {
            let icon = icon.trim();
            if icon.len() > 32 || !icon.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(ProjectError::Invalid(
                    "icon must be a short icon name".into(),
                ));
            }
            project.icon = (!icon.is_empty()).then(|| icon.to_owned());
        }
        if let Some(color) = patch.color {
            let color = color.trim();
            let hex = color.len() == 7
                && color.starts_with('#')
                && color[1..].chars().all(|c| c.is_ascii_hexdigit());
            if !color.is_empty() && !hex {
                return Err(ProjectError::Invalid("color must be #rrggbb".into()));
            }
            project.color = (!color.is_empty()).then(|| color.to_ascii_lowercase());
        }
        // 사용자가 통째로 쓴 글은 모양을 바꾸지 않는다. 비밀값만 가리고 낡은 사본을 지운다.
        if let Some(memory) = patch.memory {
            let before = parse_memory(&project.memory);
            project.memory = redact(&memory).into_owned();
            self.drop_stale_copies(&project.id, &before, &parse_memory(&project.memory), &[]);
        }
        self.store.update_project(&project)?;
        Ok(project)
    }

    /// 코디네이터 대화만 비운다. 지침·메모리·스레드·아티팩트는 유지하고 새 코디네이터 세션으로 교체한다.
    /// 기존 코디네이터가 실행 중이면 중단한 뒤 정리한다.
    pub fn clear_coordinator(&self, id: &ProjectId) -> Result<Project, ProjectError> {
        let _writing = lock(&self.writing);
        let mut project = self.get(id)?;
        let sessions = self.sessions()?;
        let old_coordinator = project.coordinator.clone();

        let coordinator = sessions.create(ConversationOptions::default())?;
        coordinator.set_title(&coordinator_title(&project));
        self.store.link_session(&ProjectSession {
            session: coordinator.id().clone(),
            project: project.id.clone(),
            role: ProjectRole::Coordinator,
            resolved: false,
            pending: None,
        })?;
        project.coordinator = Some(coordinator.id().clone());
        self.store.update_project(&project)?;

        if let Some(old_id) = old_coordinator {
            self.records.forget_session(&project.id, &old_id);
            if let Err(error) = self.store.unlink_session(&old_id) {
                tracing::warn!(%error, session = %old_id, "failed to unlink the previous coordinator");
            }
            // 코디네이터 세션은 전용 워크트리가 없으므로 `force: false`로 안전하게 중단·정리한다.
            if let Err(error) = sessions.delete(&old_id, false) {
                tracing::warn!(%error, session = %old_id, "failed to delete the previous coordinator");
            }
        }
        Ok(project)
    }

    /// 프로젝트를 지운다. 대화(코디네이터·스레드)는 기본 프로젝트로 옮기고 아티팩트는 남긴다. 기본 프로젝트는 지울 수 없다.
    pub fn delete(&self, id: &ProjectId) -> Result<(), ProjectError> {
        let project = self.get(id)?;
        if project.is_default {
            return Err(ProjectError::Invalid(
                "기본 프로젝트는 지울 수 없습니다.".into(),
            ));
        }
        if project.is_chief {
            return Err(ProjectError::Invalid("Peter는 지울 수 없습니다.".into()));
        }
        let fallback = self.default_project()?;
        let links = self.store.project_sessions(id)?;
        self.store.delete_project(id)?;
        for link in links {
            self.store.link_session(&ProjectSession {
                project: fallback.id.clone(),
                role: ProjectRole::Thread,
                resolved: true,
                pending: None,
                ..link
            })?;
        }
        Ok(())
    }

    /// 기본 프로젝트. 없으면 만든다.
    pub fn default_project(&self) -> Result<Project, ProjectError> {
        if let Some(project) = self.list()?.into_iter().find(|project| project.is_default) {
            return Ok(project);
        }
        self.create_project(
            DEFAULT_PROJECT_NAME.to_owned(),
            Vec::new(),
            String::new(),
            true,
            false,
        )
    }

    /// Peter 섹션의 총책임자 프로젝트. 없으면 만든다. 코디네이터가 Peter 대화다.
    pub fn chief_project(&self) -> Result<Project, ProjectError> {
        let _writing = lock(&self.writing);
        if let Some(project) = self.list()?.into_iter().find(|project| project.is_chief) {
            return Ok(project);
        }
        self.create_project(
            CHIEF_PROJECT_NAME.to_owned(),
            Vec::new(),
            String::new(),
            false,
            true,
        )
    }

    /// Peter가 어느 프로젝트 일인지 알아보도록 프로젝트마다 지침 첫머리, 폴더, 최근 스레드 제목을 한 덩어리로 쓴다.
    pub fn roster(&self) -> Result<String, ProjectError> {
        let mut out = Vec::new();
        for project in self.list()?.into_iter().filter(|project| !project.is_chief) {
            let mut threads = self.detail(&project.id).map(|detail| detail.threads).unwrap_or_default();
            threads.sort_by_key(|thread| std::cmp::Reverse(thread.last_at));
            let recent: Vec<String> = threads
                .iter()
                .filter_map(|thread| thread.title.clone())
                .take(ROSTER_THREADS)
                .map(|title| format!("`{title}`"))
                .collect();
            let running = threads.iter().filter(|thread| thread.running).count();
            let instructions: String = project.instructions.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(ROSTER_CHARS).collect();
            out.push(format!(
                "- {} `{}`{} — 코디네이터 {} · 폴더 {}{}{}{}",
                project.id,
                project.name,
                if project.is_default { " (기본: 따로 정하지 않은 사용자 대화)" } else { "" },
                project.coordinator.as_ref().map_or("(없음)", SessionId::as_str),
                folders_text(&project.folders),
                if instructions.is_empty() { String::new() } else { format!(" · 지침: {instructions}") },
                if recent.is_empty() { String::new() } else { format!(" · 최근 스레드: {}", recent.join(", ")) },
                if running > 0 { format!(" · 지금 {running}개 진행 중") } else { String::new() },
            ));
        }
        Ok(if out.is_empty() { "프로젝트가 없습니다.".to_owned() } else { out.join("\n") })
    }

    /// 총책임자(Peter)가 프로젝트 코디네이터에게 일을 넘긴다. 코디네이터가 턴을 끝내면 결과가 Peter에게 올라온다.
    pub fn ask_project(&self, from: &SessionId, id: &ProjectId, text: &str) -> Result<SessionId, ProjectError> {
        let chief = self.project_of(from)?;
        if !chief.is_chief {
            return Err(ProjectError::Invalid("Peter 대화에서만 쓸 수 있습니다.".into()));
        }
        let project = self.get(id)?;
        if project.is_chief {
            return Err(ProjectError::Invalid("자기 자신에게는 넘길 수 없습니다. 직접 할 일은 `thread_start`로 맡긴다.".into()));
        }
        let coordinator = project
            .coordinator
            .clone()
            .ok_or_else(|| ProjectError::Invalid("이 프로젝트에는 코디네이터가 없습니다.".into()))?;
        let session = self
            .sessions()?
            .get(&coordinator)
            .ok_or_else(|| ProjectError::Invalid("코디네이터 대화를 찾지 못했습니다.".into()))?;
        lock(&self.chief_asked).insert(coordinator.clone());
        self.deliver(
            &session,
            format!("Peter: {}", text.trim()),
            format!(
                "<from-peter>\n총책임자 Peter가 사용자 대신 맡긴 일이다. 평소처럼 처리하고, 턴을 마칠 때 마지막 글에 결과나 진행 상황을 짧게 적어라. 그 글이 Peter에게 올라간다.\n\n{}\n</from-peter>",
                text.trim()
            ),
            Some(MessageFrom::Peter),
        );
        Ok(coordinator)
    }

    /// 프로젝트에 묶여 있는 가계부 대화 수. 가계부 대화는 프로젝트에 속하지 않는다.
    pub fn ledger_link_count(&self) -> usize {
        let Ok(sessions) = self.sessions() else {
            return 0;
        };
        let ledger = ledger_sessions(&sessions);
        self.links()
            .iter()
            .filter(|link| ledger.contains(&link.session))
            .count()
    }

    /// 어느 프로젝트에도 속하지 않은 대화를 기본 프로젝트의 (해결된) 스레드로 넣는다. 돌려준 값은 옮긴 수.
    /// 가계부 대화는 넣지 않고, 예전에 들어간 연결은 끊는다(가계부 화면에서만 보인다).
    pub fn adopt_orphans(&self) -> Result<usize, ProjectError> {
        let sessions = self.sessions()?;
        let ledger = ledger_sessions(&sessions);
        let linked: HashSet<SessionId> = self
            .links()
            .into_iter()
            .map(|link| {
                if ledger.contains(&link.session) {
                    if let Err(error) = self.store.unlink_session(&link.session) {
                        tracing::warn!(%error, session = %link.session, "failed to unlink a ledger chat");
                    }
                }
                link.session
            })
            .collect();
        let default = self.default_project()?;
        let mut adopted = 0;
        for summary in sessions.list()? {
            if linked.contains(&summary.meta.id) || ledger.contains(&summary.meta.id) {
                continue;
            }
            self.store.link_session(&ProjectSession {
                session: summary.meta.id,
                project: default.id.clone(),
                role: ProjectRole::Thread,
                resolved: !summary.running,
                pending: None,
            })?;
            adopted += 1;
        }
        Ok(adopted)
    }

    /// 모든 프로젝트와 한 줄 상태. 답을 기다리는 프로젝트, 진행 중인 프로젝트, 최근 활동 순이다.
    pub fn overview(&self) -> Result<Vec<ProjectOverview>, ProjectError> {
        let sessions = self.sessions()?;
        let links = self.links();
        let mut list: Vec<ProjectOverview> = self
            .list()?
            .into_iter()
            // 총책임자 프로젝트는 Peter 섹션이 따로 보여 준다.
            .filter(|project| !project.is_chief)
            .map(|project| {
                let mut overview = ProjectOverview {
                    project,
                    running: 0,
                    queued: 0,
                    coordinator_running: false,
                    activity: None,
                    question: None,
                    waiting: 0,
                    last_title: None,
                    last_at: None,
                };
                for link in links
                    .iter()
                    .filter(|link| link.project == overview.project.id)
                {
                    let Some(session) = sessions.get(&link.session) else {
                        continue;
                    };
                    let running = session.is_running();
                    let last_at = session.log().last_at();
                    if last_at > overview.last_at {
                        overview.last_at = last_at;
                        if !running {
                            overview.last_title = match link.role {
                                ProjectRole::Thread => session.meta().title,
                                ProjectRole::Coordinator => session.log().last_reply(),
                            };
                        }
                    }
                    let thread_waits = link.role == ProjectRole::Thread
                        && !link.resolved
                        && session.log().open_question().is_some();
                    if thread_waits {
                        overview.waiting += 1;
                    }
                    match link.role {
                        ProjectRole::Coordinator => {
                            overview.coordinator_running = running;
                            overview.question = session.log().open_question();
                            overview.waiting += usize::from(overview.question.is_some());
                        }
                        ProjectRole::Thread if link.pending.is_some() => overview.queued += 1,
                        ProjectRole::Thread if running => {
                            overview.running += 1;
                            if overview.activity.is_none() {
                                overview.activity = session.log().activity();
                            }
                        }
                        ProjectRole::Thread => {}
                    }
                }
                overview
            })
            .collect();
        list.sort_by_key(|item| {
            (
                item.question.is_none(),
                item.running == 0 && !item.coordinator_running,
                std::cmp::Reverse(item.last_at.unwrap_or(item.project.created_at)),
            )
        });
        Ok(list)
    }

    /// 모든 프로젝트에서 답을 기다리거나 진행 중인 대화. 해결한 스레드는 뺀다.
    pub fn glance(&self) -> Result<Vec<Glance>, ProjectError> {
        let sessions = self.sessions()?;
        let mut list: Vec<Glance> = self
            .links()
            .into_iter()
            .filter(|link| !link.resolved)
            .filter_map(|link| {
                let session = sessions.get(&link.session)?;
                let running = session.is_running();
                let decision = session.log().open_decision();
                if !running && decision.is_none() {
                    return None;
                }
                Some(Glance {
                    title: match link.role {
                        ProjectRole::Thread => session.meta().title,
                        ProjectRole::Coordinator => None,
                    },
                    decision,
                    running,
                    activity: running.then(|| session.log().activity()).flatten(),
                    since: session.log().turn_started_at(),
                    session: link.session,
                    project: link.project,
                })
            })
            .collect();
        list.sort_by_key(|item| std::cmp::Reverse(item.since));
        Ok(list)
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
                let running = session.is_running();
                Some(ThreadSummary {
                    session: link.session,
                    title: meta.title,
                    running,
                    resolved: link.resolved,
                    queued: link.pending.is_some(),
                    branch: meta.branch,
                    work_dir: meta.work_dir,
                    activity: running.then(|| session.log().activity()).flatten(),
                    last_at: session.log().last_at(),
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

    /// 프로젝트에 스레드를 띄우고 브리프를 첫 메시지로 보낸다. 브리프가 비었으면 사용자가 직접 지시할 빈 스레드를 만든다.
    /// `folder`를 주면 그 폴더에서 일한다(프로젝트에 없던 폴더면 프로젝트에 더한다). 없으면 프로젝트의 첫 폴더.
    pub fn start_thread(
        &self,
        id: &ProjectId,
        title: &str,
        brief: &str,
        folder: Option<&str>,
    ) -> Result<Arc<Session>, ProjectError> {
        let brief = brief.trim();
        let mut project = self.get(id)?;
        let sessions = self.sessions()?;
        let folder = match clean_dir(folder.map(str::to_owned))? {
            Some(folder) => {
                if !project.folders.contains(&folder) {
                    project.folders.push(folder.clone());
                    self.store.update_project(&project)?;
                }
                Some(folder)
            }
            None => project.folders.first().cloned(),
        };
        let session = match folder {
            Some(dir) if sessions.supports_work_dir() => sessions
                .create_in(Path::new(&dir), true)
                .map_err(ProjectError::Invalid)?,
            _ => sessions.create(ConversationOptions::default())?,
        };
        let title = title.trim();
        if !title.is_empty() {
            session.set_title(title);
        }
        // 한도가 찼으면 브리프를 대기열에 두고, 앞 스레드가 끝나면 보낸다.
        let queued = !brief.is_empty() && self.is_full();
        self.store.link_session(&ProjectSession {
            session: session.id().clone(),
            project: project.id.clone(),
            role: ProjectRole::Thread,
            resolved: false,
            pending: queued.then(|| brief.to_owned()),
        })?;
        if !queued && !brief.is_empty() {
            self.dispatch(&session, brief.to_owned());
        }
        Ok(session)
    }

    fn is_game(&self, session: &SessionId) -> bool {
        self.sessions
            .get()
            .is_some_and(|sessions| sessions.is_game(session))
    }

    /// 스레드가 대기열에 있는지.
    pub fn is_queued(&self, session: &SessionId) -> bool {
        self.link(session)
            .is_some_and(|link| link.pending.is_some())
    }

    /// 지금 도는 스레드 수(시작시킨 직후로 아직 턴이 시작되지 않은 것 포함).
    fn running_threads(&self) -> usize {
        let Some(sessions) = self.sessions.get() else {
            return 0;
        };
        let active = lock(&self.active);
        self.links()
            .iter()
            .filter(|link| link.role == ProjectRole::Thread)
            .filter(|link| active.contains(&link.session) || sessions.is_running(&link.session))
            .count()
    }

    fn is_full(&self) -> bool {
        self.limits.max_running > 0 && self.running_threads() >= self.limits.max_running
    }

    /// 라우터 백엔드를 쓰고 있는지.
    pub fn is_router(&self) -> bool {
        self.sessions
            .get()
            .is_some_and(|sessions| sessions.backend().backend == "router")
    }

    /// 스레드에 브리프를 보내 턴을 시작시킨다.
    fn dispatch(&self, session: &Session, brief: String) {
        lock(&self.active).insert(session.id().clone());
        let (_, shown) = split_route_command(&brief);
        self.deliver(
            session,
            shown.to_owned(),
            brief,
            Some(MessageFrom::Coordinator),
        );
    }

    /// 한도가 남는 만큼 대기열의 스레드를 먼저 들어온 순서로 시작시킨다.
    pub fn dispatch_queued(&self) {
        let Some(sessions) = self.sessions.get() else {
            return;
        };
        for link in self.links() {
            let Some(brief) = link.pending else {
                continue;
            };
            if self.is_full() {
                return;
            }
            if let Err(error) = self.store.set_pending(&link.session, None) {
                tracing::error!(%error, session = %link.session, "failed to clear a queued brief");
                return;
            }
            match sessions.get(&link.session) {
                Some(session) => {
                    tracing::info!(session = %link.session, "starting a queued project thread");
                    self.dispatch(&session, brief);
                }
                None => tracing::warn!(session = %link.session, "a queued thread is gone"),
            }
        }
    }

    /// 사용자(또는 코디네이터)가 세션에 메시지를 보낸다. 프로젝트 세션이면 맥락을 붙인다.
    /// 대기열의 스레드에 사용자가 직접 보내면 한도와 상관없이 바로 시작시킨다.
    pub fn send(&self, session: &Session, text: String) {
        self.send_with_attachments(session, text, Vec::new());
    }

    /// 첨부 이미지와 함께 메시지를 보낸다.
    pub fn send_with_attachments(
        &self,
        session: &Session,
        text: String,
        attachments: Vec<StoredAttachment>,
    ) {
        self.send_from_user(session, text, attachments, None);
    }

    /// 화면에는 `shown`만 사용자 말풍선으로 보이고, 모델에는 `text`가 간다.
    /// Peter가 대신 만든 지시문(작업 ID가 든 것 등)을 사용자가 쓴 말처럼 보이지 않게 한다.
    pub fn send_with_hidden_context(&self, session: &Session, shown: String, text: String) {
        if let Some(brief) = self.link(session.id()).and_then(|link| link.pending) {
            let _ = self.store.set_pending(session.id(), None);
            self.dispatch(session, brief);
        }
        self.deliver_with_attachments(session, shown, text, None, Vec::new(), None);
    }

    /// [`Self::send_with_attachments`]에, 음성으로 보냈으면 녹음 길이(ms)를 더한다.
    pub fn send_from_user(
        &self,
        session: &Session,
        text: String,
        attachments: Vec<StoredAttachment>,
        voice_ms: Option<u64>,
    ) {
        if let Some(brief) = self.link(session.id()).and_then(|link| link.pending) {
            let _ = self.store.set_pending(session.id(), None);
            self.dispatch(session, brief);
        }
        self.deliver_with_attachments(session, text.clone(), text, None, attachments, voice_ms);
    }

    /// 프로젝트 세션의 첫 메시지에는 역할·지침·메모리를 붙이고, 라우터면 코디네이터를 Claude로 보낸다.
    fn deliver(&self, session: &Session, shown: String, text: String, from: Option<MessageFrom>) {
        self.deliver_with_attachments(session, shown, text, from, Vec::new(), None);
    }

    fn deliver_with_attachments(
        &self,
        session: &Session,
        shown: String,
        text: String,
        from: Option<MessageFrom>,
        attachments: Vec<StoredAttachment>,
        voice_ms: Option<u64>,
    ) {
        // 가계부 대화는 프로젝트에 속하지 않는다. 예전 연결이 남았어도 스레드 역할을 달지 않는다.
        let link = self.link(session.id()).filter(|_| {
            !self
                .sessions
                .get()
                .is_some_and(|sessions| sessions.is_ledger(session.id()))
        });
        let Some(link) = link else {
            let sessions = self.sessions.get();
            if sessions.is_some_and(|sessions| sessions.is_ledger(session.id())) {
                // 가계부 대화: 보고 있는 달의 요약을 붙이고, 긴 대화는 CLI 대화만 새로 연다.
                let (events, _) = session.log().subscribe(0);
                let context = sessions.and_then(|sessions| sessions.ledger_context());
                let (model_text, mut options) =
                    crate::ledger_turn::prepare(context, &text, &events);
                options.voice_ms = voice_ms;
                session.send_with_options(shown, model_text, from, attachments, options);
                return;
            }
            let options = TurnOptions {
                voice_ms,
                ..TurnOptions::default()
            };
            session.send_with_options(shown, text, from, attachments, options);
            return;
        };
        let mut text = text;
        let project = self.get(&link.project).ok();
        let asked = query_of(&text);
        let query = search_query(session, link.role, &asked);
        if from != Some(MessageFrom::Peter) {
            self.touch_memory(&link.project, &asked);
        }
        let mut sections = Vec::new();
        if is_first_message(session)
            && let Some(project) = &project
        {
            let mut context = context_block(project, link.role, self.records.budget(&project.id));
            sections = context_sections(project, link.role);
            let search = self.records.block(session.id(), &project.id, &query);
            if !search.is_empty() {
                sections.push(("search".into(), estimate_tokens(&search)));
                context = format!("{context}\n\n{search}");
            }
            text = with_context(&text, &context);
        }
        let mut options = self.turn_options(session, project.as_ref(), link.role, &query, from);
        options.trace.sections = sections;
        options.voice_ms = voice_ms;
        if link.role == ProjectRole::Coordinator && from.is_none() {
            let quiet = self.take_quiet(&link.project);
            if !quiet.is_empty() {
                text = format!("{text}\n\n{quiet}");
            }
        }
        if link.role == ProjectRole::Coordinator
            && self
                .sessions
                .get()
                .is_some_and(|sessions| sessions.backend().backend == "router")
        {
            text = format!("/claude {text}");
        }
        session.send_with_options(shown, text, from, attachments, options);
    }

    /// 코디네이터가 스레드에 메시지를 보낸다. 다른 프로젝트의 세션이면 거절한다.
    pub fn message_thread(
        &self,
        from: &SessionId,
        thread: &SessionId,
        text: &str,
    ) -> Result<(), ProjectError> {
        let session = self.thread_of(from, thread)?;
        if self.is_game(thread) {
            return Err(ProjectError::Invalid(
                "게임존 세션에는 코디네이터가 일을 시킬 수 없습니다.".into(),
            ));
        }
        let _ = self.store.set_resolved(thread, false);
        let (route_cmd, body) = split_route_command(text);
        // 대기열에 있으면 시작할 때 함께 가도록 브리프에 덧붙인다.
        if let Some(brief) = self.link(thread).and_then(|link| link.pending) {
            let brief = format!("{brief}\n\n<coordinator-message>\n{body}\n</coordinator-message>");
            self.store.set_pending(thread, Some(&brief))?;
            return Ok(());
        }
        let delivered = match route_cmd {
            Some(cmd) => format!("{cmd} <coordinator-message>\n{body}\n</coordinator-message>"),
            None => format!("<coordinator-message>\n{body}\n</coordinator-message>"),
        };
        self.deliver(
            &session,
            body.to_owned(),
            delivered,
            Some(MessageFrom::Coordinator),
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
            "프로젝트: {}\n폴더(첫 폴더가 기본): {}\n\n## 지침\n{}\n\n## 메모리 (버전 {})\n{}\n\n## 스레드\n",
            project.name,
            folders_text(&project.folders),
            or_none(&project.instructions),
            memory_version(&project.memory),
            or_none(&project.memory),
        );
        if detail.threads.is_empty() {
            out.push_str("(없음)\n");
        }
        for thread in &detail.threads {
            let state = if thread.running {
                "진행 중"
            } else if thread.queued {
                "대기열"
            } else if thread.resolved {
                "해결됨"
            } else {
                "대기"
            };
            out.push_str(&format!(
                "- {} `{}` — {state}{}{}\n",
                thread.session,
                thread.title.as_deref().unwrap_or(""),
                thread
                    .work_dir
                    .as_ref()
                    .map(|dir| format!(", 폴더 {dir}"))
                    .unwrap_or_default(),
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

    /// 프로젝트 메모리를 통째로 바꾸거나(`replace`) 끝에 덧붙인다. 통째로 바꾸려면 지금 메모리의 버전을
    /// `base_version`으로 줘야 한다(그 사이 다른 대화가 쓴 것을 덮지 않게).
    pub fn write_memory(
        &self,
        session: &SessionId,
        text: &str,
        replace: bool,
        base_version: Option<&str>,
    ) -> Result<String, ProjectError> {
        let _writing = lock(&self.writing);
        let mut project = self.project_of(session)?;
        let version = memory_version(&project.memory);
        if replace
            && !project.memory.trim().is_empty()
            && base_version.map(str::trim) != Some(version.as_str())
        {
            return Err(ProjectError::Invalid(format!(
                "base_version이 없거나 메모리가 그 사이 바뀌었습니다. 아래 지금 메모리(버전 {version})와 합쳐 base_version과 함께 다시 보내세요.\n{}",
                project.memory
            )));
        }
        let memory = if replace || project.memory.trim().is_empty() {
            text.trim().to_owned()
        } else {
            format!("{}\n{}", project.memory.trim_end(), text.trim())
        };
        let demoted = self.save_memory(&mut project, parse_memory(&memory), Vec::new())?;
        let mut notes = vec![format!("버전 {}", memory_version(&project.memory))];
        if demoted > 0 {
            notes.push(format!(
                "메모리 예산을 넘어 오래 안 쓴 항목 {demoted}개를 검색 기록으로 내렸다. `project_search`로 찾을 수 있다."
            ));
        }
        notes.extend(budget_warning(
            &parse_memory(&project.memory),
            self.records.budget(&project.id),
        ));
        Ok(format!("{}\n\n({})", project.memory, notes.join(" ")))
    }

    /// 메모리 항목을 예산에 맞춰 저장한다. 넘친 항목과 `archive`는 검색 기록으로 내리고, 지우거나 고친
    /// 항목의 옛 사본은 검색 기록에서 지운다. 예산 때문에 내린 수를 돌려준다.
    fn save_memory(
        &self,
        project: &mut Project,
        items: Vec<MemoryItem>,
        mut archive: Vec<MemoryItem>,
    ) -> Result<usize, ProjectError> {
        let before = parse_memory(&project.memory);
        // 비밀값을 가린 글로 다시 읽어 id를 맞추고, 똑같은 항목은 하나만 남긴다.
        let mut items = parse_memory(&redact(&render_memory(&items)));
        let mut seen = HashSet::new();
        items.retain(|item| seen.insert(item.id.clone()));
        let times = self.records.item_times(&project.id);
        let now = records::now();
        let time_of = |id: &str| {
            times.get(id).cloned().unwrap_or_else(|| ItemTimes {
                id: id.to_owned(),
                added_ms: now,
                used_ms: now,
            })
        };
        let (kept, demoted) = fit_budget(items, self.records.budget(&project.id), |id| {
            time_of(id).used_ms
        });
        let count = demoted.len();
        archive.extend(demoted);

        self.drop_stale_copies(&project.id, &before, &kept, &archive);
        for item in &archive {
            self.records.put(
                &project.id,
                "memory",
                &item.id,
                record_title(item),
                &item.text,
                time_of(&item.id).added_ms,
            );
        }

        project.memory = render_memory(&kept);
        self.store.update_project(project)?;
        let times: Vec<ItemTimes> = kept.iter().map(|item| time_of(&item.id)).collect();
        self.records.save_item_times(&project.id, &times);
        Ok(count)
    }

    /// 검색 기록의 낡은 메모리 사본을 지운다: 메모리에 다시 들어온 것, 지워진 것, 고쳐 쓴 것의 옛 판.
    fn drop_stale_copies(
        &self,
        project: &ProjectId,
        before: &[MemoryItem],
        kept: &[MemoryItem],
        archive: &[MemoryItem],
    ) {
        let ids = |items: &[MemoryItem]| items.iter().map(|i| i.id.clone()).collect::<HashSet<_>>();
        let (old, stays, archived) = (ids(before), ids(kept), ids(archive));
        // 지워졌거나 새로 생긴(고쳐 쓴) 항목과 비슷한 옛 사본은 낡은 것이다.
        let changed: Vec<&MemoryItem> = before
            .iter()
            .filter(|item| !stays.contains(&item.id) && !archived.contains(&item.id))
            .chain(
                kept.iter()
                    .chain(archive)
                    .filter(|item| !old.contains(&item.id)),
            )
            .collect();
        for doc in self.records.list(project) {
            if doc.kind != "memory" || archived.contains(&doc.key) {
                continue;
            }
            let stale = stays.contains(&doc.key)
                || changed.iter().any(|item| {
                    item.id == doc.key
                        || (doc.title == record_title(item) && similar(&item.text, &doc.text))
                });
            if stale {
                self.records.delete(project, "memory", &doc.key);
            }
        }
    }

    /// 메시지와 말이 여럿 겹치는 메모리 항목은 방금 쓰인 것으로 친다.
    fn touch_memory(&self, project: &ProjectId, message: &str) {
        let words: HashSet<String> = tokenize(message).into_iter().collect();
        if words.is_empty() {
            return;
        }
        let _writing = lock(&self.writing);
        let Ok(project) = self.get(project) else {
            return;
        };
        let mut times = self.records.item_times(&project.id);
        let now = records::now();
        let mut touched = false;
        for item in parse_memory(&project.memory) {
            let shared = tokenize(&item.text)
                .into_iter()
                .collect::<HashSet<_>>()
                .intersection(&words)
                .count();
            if shared >= 3 {
                times
                    .entry(item.id.clone())
                    .or_insert_with(|| ItemTimes {
                        id: item.id.clone(),
                        added_ms: now,
                        used_ms: now,
                    })
                    .used_ms = now;
                touched = true;
            }
        }
        if touched {
            let times: Vec<ItemTimes> = times.into_values().collect();
            self.records.save_item_times(&project.id, &times);
        }
    }

    /// 사용자가 컨텍스트 탭에서 메모리 항목을 고정·풀기·내리기·삭제한다.
    pub fn memory_action(
        &self,
        project: &ProjectId,
        item: &str,
        action: &str,
    ) -> Result<Project, ProjectError> {
        let _writing = lock(&self.writing);
        let mut project = self.get(project)?;
        let mut items = parse_memory(&project.memory);
        let index = items.iter().position(|it| it.id == item).ok_or_else(|| {
            ProjectError::Invalid("메모리 항목이 없습니다. 새로 고친 뒤 다시 하세요.".into())
        })?;
        let mut archive = Vec::new();
        match action {
            "pin" => items[index].pinned = true,
            "unpin" => items[index].pinned = false,
            "demote" => archive.push(items.remove(index)),
            "delete" => {
                items.remove(index);
            }
            other => return Err(ProjectError::Invalid(format!("모르는 동작: {other}"))),
        }
        self.save_memory(&mut project, items, archive)?;
        Ok(project)
    }

    /// 프로젝트의 메모리 예산을 바꾼다. 줄이면 넘친 항목은 바로 내려간다.
    pub fn set_memory_budget(
        &self,
        project: &ProjectId,
        tokens: u64,
    ) -> Result<Project, ProjectError> {
        let _writing = lock(&self.writing);
        let mut project = self.get(project)?;
        if let Some(docs) = &self.records.docs {
            let tokens = tokens.clamp(MEMORY_BUDGET_RANGE.0, MEMORY_BUDGET_RANGE.1);
            docs.set_memory_budget(&project.id, tokens)?;
        }
        let items = parse_memory(&project.memory);
        self.save_memory(&mut project, items, Vec::new())?;
        Ok(project)
    }

    /// 검색 결과를 메모리 항목으로 올린다. 메모리에서 내렸던 기록이면 검색 기록에서는 지운다.
    pub fn promote(
        &self,
        session: &SessionId,
        text: &str,
        kind: Option<&str>,
        key: Option<&str>,
    ) -> Result<Project, ProjectError> {
        let _writing = lock(&self.writing);
        let mut project = self.project_of(session)?;
        let text = strip_source(text);
        if text.is_empty() {
            return Err(ProjectError::Invalid("올릴 글이 없습니다.".into()));
        }
        let mut items = parse_memory(&project.memory);
        items.extend(parse_memory(&format!("- {text}")));
        if let (Some("memory"), Some(key)) = (kind, key) {
            self.records.delete(&project.id, "memory", key);
        }
        self.save_memory(&mut project, items, Vec::new())?;
        Ok(project)
    }

    /// 아티팩트를 지우고 검색 기록에서도 뺀다.
    pub fn delete_artifact(&self, id: &ArtifactId) -> Result<(), ProjectError> {
        let project = self.store.get_artifact(id)?.and_then(|a| a.project);
        self.store.delete_artifact(id)?;
        if let Some(project) = project {
            self.records.delete(&project, "artifact", id.as_str());
        }
        Ok(())
    }

    /// 지운 대화의 검색 기록을 뺀다. `project`는 지우기 전에 읽은 값이다.
    pub fn forget_session(&self, project: &ProjectId, session: &SessionId) {
        self.records.forget_session(project, session);
    }

    /// 서버를 켤 때 한 번: 저장해 둔 메모리·기록의 비밀값을 가리고, 없어진 대화·아티팩트의 기록을 지운다.
    pub fn maintain(&self) -> Result<(), ProjectError> {
        let sessions: Vec<SessionId> = self
            .sessions()?
            .list()?
            .into_iter()
            .map(|summary| summary.meta.id)
            .collect();
        for project in self.list()? {
            if redact(&project.memory) != project.memory {
                let _writing = lock(&self.writing);
                let mut project = self.get(&project.id)?;
                let items = parse_memory(&project.memory);
                self.save_memory(&mut project, items, Vec::new())?;
            }
            self.records.maintain(&project.id, |kind, key| match kind {
                "thread" | "chat" => sessions.iter().any(|session| is_of(key, session)),
                "artifact" => !matches!(self.store.get_artifact(&ArtifactId::new(key)), Ok(None)),
                _ => true,
            });
        }
        Ok(())
    }

    /// `project_search` 도구.
    pub fn project_search(
        &self,
        session: &SessionId,
        query: &str,
        k: Option<usize>,
    ) -> Result<String, ProjectError> {
        let project = self.project_of(session)?;
        let start_ms = domain::sys::now_millis();
        let found = self.records.search(
            &project.id,
            query,
            k.unwrap_or(5).clamp(1, 10),
            &HashSet::new(),
            false,
        );
        self.records.trace(session, query, &found, start_ms);
        if found.is_empty() {
            return Ok("찾은 기록이 없습니다.".into());
        }
        let lines: Vec<String> = found
            .iter()
            .map(|hit| {
                let source = match hit.kind.as_str() {
                    "thread" => format!(" (thread_read: {})", hit.key),
                    "artifact" => format!(" (artifact_read: {})", hit.key),
                    _ => String::new(),
                };
                format!("{}{source}", hit.line())
            })
            .collect();
        Ok(format!("{DATA_NOTE}\n{}", lines.join("\n")))
    }

    /// 이 대화의 다음 새로 시작에서 검색 청크를 빼거나 다시 넣는다.
    pub fn exclude(
        &self,
        session: &SessionId,
        hash: &str,
        excluded: bool,
    ) -> Result<(), ProjectError> {
        let hash =
            u64::from_str_radix(hash, 16).map_err(|_| ProjectError::Invalid("잘못된 id".into()))?;
        let mut all = lock(&self.records.excluded);
        let set = all.entry(session.clone()).or_default();
        if excluded {
            set.insert(hash);
        } else {
            set.remove(&hash);
        }
        Ok(())
    }

    /// 다음 입력에서 요약으로 새로 시작하게 한다.
    pub fn request_fresh(&self, session: &SessionId) -> Result<(), ProjectError> {
        self.link(session)
            .ok_or_else(|| ProjectError::Invalid("이 대화는 프로젝트에 속하지 않습니다.".into()))?;
        lock(&self.fresh).insert(session.clone());
        Ok(())
    }

    /// 프로젝트 대화의 입력 설정: 오래 쉬었거나 맥락이 커지면 지침·메모리·관련 검색·최근 대화로 새로 시작한다.
    fn turn_options(
        &self,
        session: &Session,
        project: Option<&Project>,
        role: ProjectRole,
        query: &str,
        from: Option<MessageFrom>,
    ) -> TurnOptions {
        let (events, _) = session.log().subscribe(0);
        let preface = self.preface(session, project, role, &events, query);
        let forced = lock(&self.fresh).remove(session.id());
        let refresh = Some(Refresh {
            idle_ms: if forced { 1 } else { REFRESH_IDLE_MS },
            max_context_tokens: max_context(role),
            max_turns: 0,
            preface,
        });
        let trace = TraceTags {
            role: Some(role.as_str().to_owned()),
            project: project.map(|project| project.id.to_string()),
            ..TraceTags::default()
        };
        match role {
            ProjectRole::Coordinator => TurnOptions {
                effort: Some(COORDINATOR_EFFORT.to_owned()),
                tools: Some(
                    COORDINATOR_TOOLS
                        .iter()
                        .chain(if project.is_some_and(|project| project.is_chief) {
                            CHIEF_EXTRA_TOOLS
                        } else {
                            &[]
                        })
                        .map(|&name| name.to_owned())
                        .collect(),
                ),
                refresh,
                trace,
                ..TurnOptions::default()
            },
            ProjectRole::Thread => {
                // 사용자가 직접 연 대화도 스레드 역할이라, 코디네이터가 띄운 것만 좁힌다.
                let first = events.iter().find_map(|entry| match &entry.event {
                    AgentEvent::UserMessage { from, .. } => Some(*from),
                    _ => None,
                });
                let spawned = first.unwrap_or(from) == Some(MessageFrom::Coordinator);
                let hidden = if spawned {
                    THREAD_HIDDEN_TOOLS
                        .iter()
                        .map(|&name| name.to_owned())
                        .collect()
                } else {
                    Vec::new()
                };
                TurnOptions {
                    refresh,
                    hidden,
                    trace,
                    ..TurnOptions::default()
                }
            }
        }
    }

    /// 새로 시작할 때 붙일 머리말: 역할·지침·메모리, 관련 검색, 밀려난 첫 지시, 최근 대화.
    /// 검색과 지난 대화 저장은 정말 새로 시작할 때만 한다.
    fn preface(
        &self,
        session: &Session,
        project: Option<&Project>,
        role: ProjectRole,
        events: &[domain::event::SessionEvent],
        query: &str,
    ) -> Preface {
        let whole = transcript(events);
        let recent = tail_chars(&whole, RECAP_CHARS);
        let pinned = pinned_instructions(events, &recent);
        let records = Arc::clone(&self.records);
        let budget = project.map_or(0, |project| records.budget(&project.id));
        let project = project.cloned();
        let id = session.id().clone();
        let title = match role {
            ProjectRole::Coordinator => "코디네이터 대화".to_owned(),
            ProjectRole::Thread => session.meta().title.unwrap_or_else(|| "스레드 대화".into()),
        };
        let query = query.to_owned();
        Preface::lazy_sized(move || {
            let mut context = String::new();
            let mut sections = Vec::new();
            if let Some(project) = &project {
                context = context_block(project, role, budget);
                sections = context_sections(project, role);
                let search = records.block(&id, &project.id, &query);
                if !search.is_empty() {
                    sections.push(("search".into(), estimate_tokens(&search)));
                    context = format!("{context}\n\n{search}");
                }
                // 요약에서 밀려난 앞부분은 검색 기록으로 남긴다.
                let count = whole.chars().count();
                if count > RECAP_CHARS {
                    let older: String = whole.chars().take(count - RECAP_CHARS).collect();
                    records.save_chat(&project.id, &id, &title, &older);
                }
            }
            let text = format!(
                "{context}\n\n{pinned}<recent-conversation>\n이전 대화가 길어졌거나 오래 쉬어 새 대화로 이어 간다. 아래는 지금까지의 최근 대화다(도구 결과는 생략). 지난 일은 `project_search`·`thread_read`로 확인한다.\n\n{}</recent-conversation>",
                recent.replace("</", "‹/")
            );
            // 지침·메모리·검색을 뺀 나머지(고정한 지시와 최근 대화)가 요약 덩어리다.
            let known: u64 = sections.iter().map(|(_, tokens)| tokens).sum();
            sections.push(("recap".into(), estimate_tokens(&text).saturating_sub(known)));
            (text, sections)
        })
    }

    /// 컨텍스트 탭: 마지막 호출의 맥락 크기와, 다음 새로 시작에 들어갈 것의 구성.
    pub fn context(&self, id: &SessionId) -> Result<SessionContext, ProjectError> {
        let link = self
            .link(id)
            .ok_or_else(|| ProjectError::Invalid("이 대화는 프로젝트에 속하지 않습니다.".into()))?;
        let project = self.get(&link.project)?;
        let sessions = self.sessions()?;
        let session = sessions.get(id).ok_or(ProjectError::NotFound)?;
        let state = sessions.saved_state(id).ok().flatten().unwrap_or_default();
        let number = |key: &str| state[key].as_u64().unwrap_or(0);
        let context_tokens = number("context_tokens");
        let base_tokens = number("base_tokens");
        let (input, cached) = (number("input_tokens"), number("cache_read_tokens"));
        let (events, _) = session.log().subscribe(0);
        let last = events
            .iter()
            .rposition(|entry| matches!(entry.event, AgentEvent::UserMessage { .. }));
        let message = match last.map(|at| &events[at].event) {
            Some(AgentEvent::UserMessage { text, .. }) => text.clone(),
            _ => String::new(),
        };
        let query = match last {
            Some(at) => mix_query(&message, session.meta().title, link.role, &events[..at]),
            None => String::new(),
        };

        let role_text = role_text(&project, link.role);
        let role_tokens = estimate_tokens(role_text) + estimate_tokens(&project.instructions);
        let items = parse_memory(&project.memory);
        let budget = self.records.budget(&project.id);
        let memory_tokens: u64 = items.iter().map(MemoryItem::tokens).sum();
        let skip = lock(&self.records.excluded)
            .get(id)
            .cloned()
            .unwrap_or_default();
        let mut found =
            self.records
                .search(&project.id, &query, INJECT_TOP_K, &HashSet::new(), true);
        let extra = self
            .records
            .search(&project.id, &query, INJECT_TOP_K, &skip, true);
        for hit in extra {
            if !found.iter().any(|f| f.hash == hit.hash) {
                found.push(hit);
            }
        }
        let search_tokens: u64 = found
            .iter()
            .filter(|hit| !skip.contains(&hit.hash))
            .map(|hit| estimate_tokens(&hit.text))
            .sum();
        let recent = tail_chars(&transcript(&events), RECAP_CHARS);
        let summary_tokens =
            estimate_tokens(&recent) + estimate_tokens(&pinned_instructions(&events, &recent));
        let chat_tokens = if base_tokens > 0 {
            context_tokens.saturating_sub(base_tokens)
        } else {
            0
        };
        let cli_tokens = context_tokens.saturating_sub(
            chat_tokens + role_tokens + memory_tokens + search_tokens + summary_tokens,
        );
        let turns = events
            .iter()
            .filter(|entry| matches!(entry.event, AgentEvent::UserMessage { .. }))
            .count();

        let group = |kind: &str,
                     label: &str,
                     tokens: u64,
                     note: Option<String>,
                     items: Vec<ContextItem>| ContextGroup {
            kind: kind.into(),
            label: label.into(),
            tokens,
            note,
            items,
        };
        let groups = vec![
            group(
                "cli",
                "CLI 기본",
                cli_tokens,
                Some("시스템 프롬프트·도구 정의(추정)".into()),
                Vec::new(),
            ),
            group("role", "역할·지침", role_tokens, None, Vec::new()),
            group(
                "memory",
                "메모리",
                memory_tokens,
                Some(match budget_warning(&items, budget) {
                    Some(_) => format!("예산 {budget}의 80% 넘음 · 정리 필요"),
                    None => format!("늘 로드 · 예산 {budget}"),
                }),
                items
                    .iter()
                    .map(|item| ContextItem {
                        id: item.id.clone(),
                        text: item.text.clone(),
                        tokens: item.tokens(),
                        pinned: item.pinned,
                        protected: is_rule(item),
                        excluded: false,
                        source: (!item.section.is_empty()).then(|| item.section.clone()),
                        kind: None,
                        key: None,
                    })
                    .collect(),
            ),
            group(
                "search",
                "검색 결과",
                search_tokens,
                (!message.is_empty()).then(|| format!("\"{}\"", first_chars(&message, 40))),
                found
                    .iter()
                    .map(|hit| ContextItem {
                        id: format!("{:016x}", hit.hash),
                        text: strip_source(&hit.text).to_owned(),
                        tokens: estimate_tokens(&hit.text),
                        pinned: false,
                        protected: false,
                        excluded: skip.contains(&hit.hash),
                        source: Some(format!("{} · {}", kind_label(&hit.kind), hit.title)),
                        kind: Some(hit.kind.clone()),
                        key: Some(hit.key.clone()),
                    })
                    .collect(),
            ),
            group(
                "summary",
                "이어 온 요약",
                summary_tokens,
                Some("새로 시작할 때 붙는 최근 대화".into()),
                Vec::new(),
            ),
            group(
                "chat",
                "대화",
                chat_tokens,
                Some(format!("{turns}턴 · 항목별로 뺄 수 없음")),
                Vec::new(),
            ),
        ];
        let mut records: Vec<RecordCount> = Vec::new();
        for doc in self.records.list(&project.id) {
            match records.iter_mut().find(|r| r.kind == doc.kind) {
                Some(record) => record.count += 1,
                None => records.push(RecordCount {
                    kind: doc.kind,
                    count: 1,
                }),
            }
        }
        let (search_status, search_error) = match self.records.retriever.embed_status() {
            Some(EmbedStatus::Ready) => ("hybrid", None),
            Some(EmbedStatus::Preparing) => ("preparing", None),
            Some(EmbedStatus::Broken(error)) => ("broken", Some(error)),
            None => ("keyword", None),
        };
        Ok(SessionContext {
            session: id.clone(),
            project: project.id.clone(),
            role: link.role.as_str().into(),
            context_tokens,
            max_context_tokens: max_context(link.role),
            idle_ms: REFRESH_IDLE_MS,
            last_run_ms: state["last_run_ms"].as_u64(),
            cache_hit_percent: (input + cached > 0)
                .then(|| u8::try_from(cached * 100 / (input + cached)).unwrap_or(100)),
            groups,
            fresh_requested: lock(&self.fresh).contains(id),
            records,
            search_status: search_status.into(),
            search_error,
            memory_budget: budget,
        })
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
        if let Some(project) = &saved.project {
            self.records.put(
                project,
                "artifact",
                saved.id.as_str(),
                &saved.title,
                &plain_text(&input.content),
                records::now(),
            );
        }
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
        self.adopt();
        self.recover_interrupted();
        self.dispatch_queued();
        let mut watch = tokio::time::interval(WATCH_PERIOD);
        watch.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let due = self.next_due();
            tokio::select! {
                () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    self.flush();
                }
                received = notices.recv() => match received {
                    Ok(notice) => {
                        self.relay(&notice);
                        self.dispatch_queued();
                        self.flush();
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "project relay fell behind turn notices");
                    }
                    Err(RecvError::Closed) => return,
                },
                _ = watch.tick() => {
                    self.adopt();
                    self.cancel_stalled(now_millis());
                    self.dispatch_queued();
                    self.flush();
                }
            }
        }
    }

    /// 예약 실행·자가 수리처럼 서버가 만든 대화를 기본 프로젝트로 모은다.
    fn adopt(&self) {
        match self.adopt_orphans() {
            Ok(0) => {}
            Ok(count) => {
                tracing::info!(count, "moved loose conversations into the default project")
            }
            Err(error) => tracing::error!(%error, "failed to move loose conversations"),
        }
    }

    /// 턴 중인데 `idle_ms` 넘게 아무 이벤트도 없는 스레드를 취소한다. 취소한 스레드 수를 돌려준다.
    /// 취소된 턴의 끝 알림이 코디네이터에게 "멈춤"으로 넘어간다.
    pub fn cancel_stalled(&self, now: u64) -> usize {
        if self.limits.idle_ms == 0 {
            return 0;
        }
        let Some(sessions) = self.sessions.get() else {
            return 0;
        };
        let mut cancelled = 0;
        for link in self.links() {
            if link.role != ProjectRole::Thread || !sessions.is_running(&link.session) {
                continue;
            }
            let Some(session) = sessions.get(&link.session) else {
                continue;
            };
            let Some(last) = session.log().last_at() else {
                continue;
            };
            let idle = now.saturating_sub(last);
            if idle < self.limits.idle_ms {
                continue;
            }
            let limit = if tool_running(&session) {
                self.limits.idle_ms.saturating_mul(TOOL_IDLE_FACTOR)
            } else {
                self.limits.idle_ms
            };
            if idle < limit {
                continue;
            }
            tracing::warn!(session = %link.session, idle_ms = now - last, "cancelling a stalled project thread");
            lock(&self.stalled).insert(link.session.clone(), limit / 60_000);
            session.cancel();
            cancelled += 1;
        }
        cancelled
    }

    /// 서버가 재시작되어 턴이 끊긴 스레드를 코디네이터에게 알린다(프로젝트마다 메시지 하나).
    pub fn recover_interrupted(&self) {
        let Some(sessions) = self.sessions.get() else {
            return;
        };
        let mut by_project: HashMap<ProjectId, Vec<(SessionId, String)>> = HashMap::new();
        for link in self.links() {
            if link.role != ProjectRole::Thread
                || link.resolved
                || link.pending.is_some()
                || self.is_game(&link.session)
            {
                continue;
            }
            let interrupted = sessions
                .saved_events(&link.session)
                .is_ok_and(|events| has_unfinished_turn(&events));
            if !interrupted {
                continue;
            }
            // 되살리면 세션이 끊긴 턴을 "중단됨"으로 마무리한다.
            let Some(session) = sessions.get(&link.session) else {
                continue;
            };
            let title = session.meta().title.unwrap_or_else(|| "스레드".into());
            by_project
                .entry(link.project.clone())
                .or_default()
                .push((link.session.clone(), title));
        }
        for (project, threads) in by_project {
            let Some(coordinator) = self
                .get(&project)
                .ok()
                .and_then(|project| project.coordinator)
                .and_then(|id| sessions.get(&id))
            else {
                continue;
            };
            tracing::info!(%project, count = threads.len(), "telling the coordinator about interrupted threads");
            let list: Vec<String> = threads
                .iter()
                .map(|(id, title)| format!("- {id} `{title}`"))
                .collect();
            self.deliver(
                &coordinator,
                format!("서버 재시작으로 중단된 스레드 {}개", threads.len()),
                format!(
                    "<threads-interrupted>\n서버가 재시작되어 아래 스레드의 턴이 중간에 끊겼다. 워크트리의 작업은 남아 있다. \
                     `thread_read`로 어디까지 했는지 보고, 이어서 할 일은 `thread_message`로 다시 시켜라. \
                     사용자에게는 무엇이 끊겼고 어떻게 하는지 짧게 알린다.\n{}\n</threads-interrupted>",
                    list.join("\n")
                ),
                Some(MessageFrom::Peter),
            );
        }
    }

    fn relay(&self, notice: &TurnNotice) {
        let Some(link) = self.link(&notice.session) else {
            return;
        };
        if link.role == ProjectRole::Coordinator {
            self.report_to_chief(&link, notice);
            return;
        }
        lock(&self.active).remove(&notice.session);
        let stalled_minutes = lock(&self.stalled).remove(&notice.session);
        let stalled = stalled_minutes.is_some();
        // 게임존 세션은 목록에만 두고, 라우터로 도는 코디네이터에게는 알리지 않는다.
        if self.is_game(&notice.session) {
            return;
        }
        if self
            .get(&link.project)
            .ok()
            .and_then(|project| project.coordinator)
            .is_none()
        {
            return;
        }
        let title = notice.title.as_deref().unwrap_or("스레드");
        let state = match notice.reason {
            _ if stalled => "stalled",
            TurnEndReason::Completed => "completed",
            TurnEndReason::Cancelled => "cancelled",
            TurnEndReason::Error => "error",
            _ => "stopped",
        };
        if !notice.text.trim().is_empty() {
            self.records.put(
                &link.project,
                "thread",
                notice.session.as_str(),
                title,
                &notice.text,
                records::now(),
            );
        }
        let report = tail_chars(notice.text.trim(), RELAY_CHARS);
        let mut text = report.clone();
        if let Some(minutes) = stalled_minutes {
            text = format!(
                "{}분 넘게 진행이 없어 Peter가 이 턴을 취소했다. `thread_read`로 상태를 보고 다시 시키거나 접근을 바꿔라.\n\n{text}",
                minutes
            );
        }
        let label = if stalled {
            "멈춤(진행 없음)"
        } else {
            state_label(&notice.reason)
        };
        // 사용자가 보면서 직접 시킨 턴, 사용자가 멈춘 턴, 할 말이 없는 완료는 코디네이터를 깨우지 않는다.
        let quiet = !stalled
            && match notice.reason {
                TurnEndReason::Cancelled => true,
                TurnEndReason::Completed if report.is_empty() => true,
                _ => {
                    notice.watched
                        && self
                            .sessions
                            .get()
                            .and_then(|sessions| sessions.get(&notice.session))
                            .is_some_and(|session| !asked_by_coordinator(&session))
                }
            };
        // 사용자에게는 스레드가 마지막에 한 말까지 보인다(긴 글은 "더보기"로 펼친다).
        let shown = if report.is_empty() {
            format!("{title} · {label}")
        } else {
            format!("{title} · {label}\n\n{report}")
        };
        let model = format!(
            "<thread-update thread=\"{}\" title=\"{}\" state=\"{state}\">\n{text}\n</thread-update>",
            notice.session,
            title.replace('"', "'")
        );
        let mut outbox = lock(&self.outbox);
        let entry = outbox.entry(link.project.clone()).or_default();
        if quiet {
            entry.quiet.push(model);
            if entry.quiet.len() > KEEP_QUIET {
                entry.quiet.remove(0);
            }
        } else {
            entry
                .ready
                .push((notice.session.clone(), Update { shown, model }));
            let window = self.batch_window;
            entry.due.get_or_insert_with(|| Instant::now() + window);
        }
    }

    /// Peter가 일을 넘긴 코디네이터가 턴을 끝내면 마지막 글을 Peter에게 올린다.
    /// 그 프로젝트에 도는 스레드가 없으면 맡긴 일이 끝난 것으로 보고 더 올리지 않는다.
    fn report_to_chief(&self, link: &ProjectSession, notice: &TurnNotice) {
        if !lock(&self.chief_asked).contains(&notice.session) {
            return;
        }
        let Ok(project) = self.get(&link.project) else {
            return;
        };
        let busy = {
            let active = lock(&self.active);
            let sessions = self.sessions.get();
            self.links().iter().any(|other| {
                other.project == link.project
                    && other.role == ProjectRole::Thread
                    && (other.pending.is_some()
                        || active.contains(&other.session)
                        || sessions.is_some_and(|sessions| sessions.is_running(&other.session)))
            })
        };
        if !busy {
            lock(&self.chief_asked).remove(&notice.session);
        }
        if notice.reason == TurnEndReason::Cancelled {
            return;
        }
        let Ok(chief) = self.chief_project() else {
            return;
        };
        let report = tail_chars(notice.text.trim(), RELAY_CHARS);
        if report.is_empty() {
            return;
        }
        let name = project.name.replace('"', "'");
        let shown = format!("{name} 코디네이터\n\n{report}");
        let model = format!(
            "<project-update project=\"{}\" name=\"{name}\" working=\"{busy}\">\n{report}\n</project-update>",
            project.id
        );
        let mut outbox = lock(&self.outbox);
        let entry = outbox.entry(chief.id).or_default();
        entry
            .ready
            .push((notice.session.clone(), Update { shown, model }));
        let window = self.batch_window;
        entry.due.get_or_insert_with(|| Instant::now() + window);
    }

    fn take_quiet(&self, project: &ProjectId) -> String {
        lock(&self.outbox)
            .get_mut(project)
            .map(|outbox| std::mem::take(&mut outbox.quiet).join("\n\n"))
            .unwrap_or_default()
    }

    fn next_due(&self) -> Option<Instant> {
        lock(&self.outbox)
            .values()
            .filter_map(|outbox| outbox.due)
            .min()
    }

    /// 모은 알림 중 때가 됐거나 더 기다릴 스레드가 없는 것을 코디네이터에게 한 번에 보낸다.
    fn flush(&self) {
        let Some(sessions) = self.sessions.get() else {
            return;
        };
        let links = self.links();
        let now = Instant::now();
        let mut send = Vec::new();
        {
            let active = lock(&self.active);
            for (project, outbox) in lock(&self.outbox).iter_mut() {
                if outbox.ready.is_empty() {
                    continue;
                }
                let waiting = links.iter().any(|link| {
                    link.project == *project
                        && link.role == ProjectRole::Thread
                        && !outbox.ready.iter().any(|(id, _)| *id == link.session)
                        && !self.is_game(&link.session)
                        && (active.contains(&link.session) || sessions.is_running(&link.session))
                });
                if waiting && outbox.due.is_some_and(|due| due > now) {
                    continue;
                }
                outbox.due = None;
                send.push((project.clone(), std::mem::take(&mut outbox.ready)));
            }
        }
        for (project, updates) in send {
            let Some(coordinator) = self
                .get(&project)
                .ok()
                .and_then(|project| project.coordinator)
                .and_then(|id| sessions.get(&id))
            else {
                continue;
            };
            let (shown, mut model): (Vec<String>, Vec<String>) = updates
                .into_iter()
                .map(|(_, update)| (update.shown, update.model))
                .unzip();
            let quiet = self.take_quiet(&project);
            if !quiet.is_empty() {
                model.insert(0, quiet);
            }
            self.deliver(
                &coordinator,
                shown.join("\n\n---\n\n"),
                model.join("\n\n"),
                Some(MessageFrom::Peter),
            );
        }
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

fn max_context(role: ProjectRole) -> u64 {
    match role {
        ProjectRole::Coordinator => COORDINATOR_MAX_CONTEXT,
        ProjectRole::Thread => REFRESH_MAX_CONTEXT,
    }
}

/// 마지막 턴에 코디네이터가 시킨 일이 있는지.
fn asked_by_coordinator(session: &Session) -> bool {
    let (events, _) = session.log().subscribe(0);
    events
        .iter()
        .rev()
        .skip_while(|entry| matches!(entry.event, AgentEvent::TurnFinished { .. }))
        .take_while(|entry| !matches!(entry.event, AgentEvent::TurnFinished { .. }))
        .any(|entry| {
            matches!(
                entry.event,
                AgentEvent::UserMessage {
                    from: Some(MessageFrom::Coordinator),
                    ..
                }
            )
        })
}

/// 지금 턴에서 결과를 아직 받지 못한 도구 호출이 있는지.
fn tool_running(session: &Session) -> bool {
    let (events, _) = session.log().subscribe(0);
    let mut finished = HashSet::new();
    for entry in events.iter().rev() {
        match &entry.event {
            AgentEvent::ToolCallFinished { id, .. } => {
                finished.insert(id.clone());
            }
            AgentEvent::ToolCallRunning { id, .. } if !finished.contains(id) => return true,
            AgentEvent::TurnStarted => return false,
            _ => {}
        }
    }
    false
}

fn state_label(reason: &TurnEndReason) -> &'static str {
    match reason {
        TurnEndReason::Completed => "완료",
        TurnEndReason::Cancelled => "취소",
        TurnEndReason::Error => "실패",
        _ => "멈춤",
    }
}

fn coordinator_title(project: &Project) -> String {
    if project.is_chief {
        "Peter".to_owned()
    } else {
        format!("{} · 코디네이터", project.name)
    }
}

fn or_none(text: &str) -> &str {
    if text.trim().is_empty() {
        "(없음)"
    } else {
        text
    }
}

/// 내린 메모리 기록의 제목.
fn record_title(item: &MemoryItem) -> &str {
    if item.section.is_empty() {
        "메모리"
    } else {
        &item.section
    }
}

/// 지시를 낸 메시지(사용자·코디네이터). Peter가 넣은 알림은 뺀다.
fn instructions(events: &[domain::event::SessionEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|entry| match &entry.event {
            AgentEvent::UserMessage { text, from, .. } if *from != Some(MessageFrom::Peter) => {
                Some(text.trim())
            }
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect()
}

/// 최근 대화에서 밀려난 첫 지시(맡은 일)와 그 뒤의 지시·결정 몇 개. 다 최근 대화에 있으면 빈 글.
fn pinned_instructions(events: &[domain::event::SessionEvent], recent: &str) -> String {
    let all = instructions(events);
    let Some((first, rest)) = all.split_first() else {
        return String::new();
    };
    let head = |text: &str, max: usize| {
        let mut out: String = text.chars().take(max).collect();
        if out.len() < text.len() {
            out.push('…');
        }
        out.replace("</", "‹/")
    };
    let mut out = String::new();
    if !recent.contains(first) {
        out.push_str(&format!(
            "<first-task note=\"이 대화가 처음 받은 지시\">\n{}\n</first-task>\n\n",
            head(first, FIRST_TASK_CHARS)
        ));
    }
    let mut earlier: Vec<String> = rest
        .iter()
        .rev()
        .filter(|text| !recent.contains(**text))
        .take(EARLIER_COUNT)
        .map(|text| format!("- {}", head(text, EARLIER_CHARS)))
        .collect();
    if !earlier.is_empty() {
        earlier.reverse();
        out.push_str(&format!(
            "<earlier-instructions note=\"그 뒤에 받은 지시·결정(오래된 것부터)\">\n{}\n</earlier-instructions>\n\n",
            earlier.join("\n")
        ));
    }
    out
}

/// 검색어: 이번 메시지에, "계속해"처럼 짧아도 찾을 수 있게 스레드 제목과 직전 대화를 섞는다.
fn mix_query(
    message: &str,
    title: Option<String>,
    role: ProjectRole,
    before: &[domain::event::SessionEvent],
) -> String {
    let clip = |text: &str, max: usize| text.chars().take(max).collect::<String>();
    let mut parts = vec![clip(message, 400)];
    if role == ProjectRole::Thread {
        parts.extend(title);
    }
    // 긴 메시지는 그것만으로 충분하다.
    if message.chars().count() < 80 {
        parts.extend(
            instructions(before)
                .iter()
                .rev()
                .take(2)
                .map(|text| clip(text, 200)),
        );
        let mut answer: Vec<&str> = before
            .iter()
            .rev()
            .take_while(|entry| !matches!(entry.event, AgentEvent::UserMessage { .. }))
            .filter_map(|entry| match &entry.event {
                AgentEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        answer.reverse();
        let answer = answer.concat();
        let skip = answer.chars().count().saturating_sub(200);
        parts.push(answer.chars().skip(skip).collect());
    }
    parts.retain(|part| !part.trim().is_empty());
    parts.join("\n")
}

fn search_query(session: &Session, role: ProjectRole, message: &str) -> String {
    let (events, _) = session.log().subscribe(0);
    mix_query(message, session.meta().title, role, &events)
}

/// 프로젝트 맥락 블록의 덩어리별 토큰 추정: 역할·프로젝트 지침, 메모리.
fn context_sections(project: &Project, role: ProjectRole) -> Vec<(String, u64)> {
    let role_text = role_text(project, role);
    vec![
        (
            "instructions".into(),
            estimate_tokens(role_text) + estimate_tokens(&project.instructions),
        ),
        ("memory".into(), estimate_tokens(&quote(&project.memory))),
    ]
}

fn context_block(project: &Project, role: ProjectRole, budget: u64) -> String {
    let role_text = role_text(project, role);
    format!(
        "<peter-project name=\"{}\" role=\"{}\">\n{role_text}\n\n## 프로젝트 지침\n{}\n\n## 프로젝트 메모리 (버전 {})\n{}{}\n</peter-project>",
        project.name.replace('"', "'"),
        role.as_str(),
        or_none(&project.instructions),
        memory_version(&project.memory),
        or_none(&quote(&project.memory)),
        budget_warning(&parse_memory(&project.memory), budget)
            .filter(|_| role == ProjectRole::Coordinator)
            .map(|note| format!("\n({note})"))
            .unwrap_or_default(),
    )
}

/// 검색 설정: 기록이 작아도 늘 검색한다(통째로 넣지 않는다).
pub fn search_config() -> RetrievalConfig {
    RetrievalConfig {
        full_below_chars: 0,
        ..RetrievalConfig::default()
    }
}

/// 청크 앞의 `[출처] `를 뗀다.
fn strip_source(text: &str) -> &str {
    let text = text.trim();
    if text.starts_with('[')
        && let Some(end) = text.find("] ")
    {
        return text[end + 2..].trim();
    }
    text
}

/// 검색어: 감싼 태그 줄을 뺀 메시지.
fn query_of(text: &str) -> String {
    let (_, rest) = split_route_command(text);
    rest.lines()
        .filter(|line| !(line.starts_with('<') && line.ends_with('>')))
        .collect::<Vec<_>>()
        .join("\n")
}

fn first_chars(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    let mut out: String = line.chars().take(max).collect();
    if line.chars().count() > max {
        out.push('…');
    }
    out
}

/// 맨 앞의 라우터 명령(`/gemini`, `/claude` 등)과 본문을 나눈다.
fn split_route_command(text: &str) -> (Option<&str>, &str) {
    let trimmed = text.trim_start();
    if trimmed.starts_with('/')
        && let Some((command, rest)) = trimmed.split_once(char::is_whitespace)
    {
        return (Some(command), rest.trim_start());
    }
    (None, text)
}

/// 메시지 앞에 프로젝트 맥락을 붙인다. `/think`처럼 맨 앞의 라우터 명령은 그대로 맨 앞에 둔다.
fn with_context(text: &str, context: &str) -> String {
    if let (Some(command), rest) = split_route_command(text) {
        return format!("{command} {context}\n\n{rest}");
    }
    format!("{context}\n\n{text}")
}

/// 아직 사용자 메시지가 한 번도 없었는지.
fn is_first_message(session: &Session) -> bool {
    let (events, _) = session.log().subscribe(0);
    !events
        .iter()
        .any(|entry| matches!(entry.event, AgentEvent::UserMessage { .. }))
}

/// 사용자 메시지와 모델 글만 남긴 대화록.
pub(crate) fn transcript(events: &[domain::event::SessionEvent]) -> String {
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
pub(crate) fn tail_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let tail: String = text.chars().skip(count - max).collect();
    format!("…(앞부분 생략)\n{tail}")
}

/// 폴더 목록을 글로.
pub fn folders_text(folders: &[String]) -> String {
    if folders.is_empty() {
        "(없음)".to_owned()
    } else {
        folders.join(", ")
    }
}

/// 빈 글은 빼고, 남은 것은 모두 이미 있는 절대 경로 폴더여야 한다. 같은 폴더는 한 번만 남긴다.
fn clean_dirs(dirs: Vec<String>) -> Result<Vec<String>, ProjectError> {
    let mut out: Vec<String> = Vec::new();
    for dir in dirs {
        if let Some(dir) = clean_dir(Some(dir))?
            && !out.contains(&dir)
        {
            out.push(dir);
        }
    }
    Ok(out)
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
            "folder must be an existing absolute folder: {dir}"
        )));
    }
    Ok(Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ScriptedFactory;
    use domain::session::SessionStore;
    use store_sqlite::SqliteStore;

    fn manager(store: &Arc<SqliteStore>) -> Arc<SessionManager> {
        Arc::new(SessionManager::new(
            ScriptedFactory::hanging(),
            Arc::clone(store) as Arc<dyn SessionStore>,
        ))
    }

    fn service(
        store: &Arc<SqliteStore>,
        limits: ThreadLimits,
    ) -> (Arc<ProjectService>, Arc<SessionManager>) {
        let sessions = manager(store);
        let projects = Arc::new(
            ProjectService::new(Arc::clone(store) as _)
                .with_limits(limits)
                .with_batch_window(Duration::ZERO),
        );
        projects.attach(Arc::clone(&sessions));
        (projects, sessions)
    }

    async fn eventually(mut check: impl FnMut() -> bool) {
        for _ in 0..200 {
            if check() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("condition not met in time");
    }

    fn user_texts(sessions: &SessionManager, id: &SessionId) -> Vec<String> {
        let session = sessions.get(id).unwrap();
        let (events, _) = session.log().subscribe(0);
        events
            .into_iter()
            .filter_map(|entry| match entry.event {
                AgentEvent::UserMessage { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// 가계부·토큰·구직 대화는 자기 화면에서만 보인다. 고아 대화를 기본 프로젝트로 거둘 때 넣지 않는다.
    #[tokio::test]
    async fn peter_has_its_own_hidden_project_and_hands_work_to_coordinators() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let sessions = Arc::new(SessionManager::new(
            ScriptedFactory::hanging(),
            Arc::clone(&store) as Arc<dyn SessionStore>,
        ));
        let projects = Arc::new(ProjectService::new(Arc::clone(&store) as _));
        projects.attach(Arc::clone(&sessions));
        let chief = projects.chief_project().unwrap();
        assert!(chief.is_chief && !chief.is_default);
        assert_eq!(projects.chief_project().unwrap().id, chief.id);
        let game = projects
            .create(NewProject { name: "game".into(), folders: Vec::new(), instructions: String::new() })
            .unwrap();
        let names: Vec<String> = projects.overview().unwrap().into_iter().map(|item| item.project.name).collect();
        assert!(!names.contains(&CHIEF_PROJECT_NAME.to_owned()));
        assert!(projects.delete(&chief.id).is_err());
        let roster = projects.roster().unwrap();
        assert!(roster.contains("`game`") && !roster.contains(&format!("`{CHIEF_PROJECT_NAME}`")));

        let peter = chief.coordinator.clone().unwrap();
        let coordinator = projects.ask_project(&peter, &game.id, "상태 알려 줘").unwrap();
        assert_eq!(Some(coordinator.clone()), game.coordinator);
        assert!(lock(&projects.chief_asked).contains(&coordinator));
        // 다른 코디네이터는 넘길 수 없고, Peter가 자기 자신에게도 넘길 수 없다.
        assert!(projects.ask_project(&coordinator, &game.id, "x").is_err());
        assert!(projects.ask_project(&peter, &chief.id, "x").is_err());
    }

    #[tokio::test]
    async fn orphan_adoption_skips_chats_with_their_own_page() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let sessions = Arc::new(
            SessionManager::new(ScriptedFactory::hanging(), Arc::clone(&store) as Arc<dyn SessionStore>)
                .with_ledger_factory(ScriptedFactory::hanging())
                .with_tokens_factory(ScriptedFactory::hanging())
                .with_jobs_factory(ScriptedFactory::hanging()),
        );
        let projects = Arc::new(ProjectService::new(Arc::clone(&store) as _));
        projects.attach(Arc::clone(&sessions));
        let ledger = sessions.create_ledger().unwrap();
        let tokens = sessions.create_tokens().unwrap();
        let jobs = sessions.create_jobs().unwrap();
        let plain = sessions.create(ConversationOptions::default()).unwrap();
        projects.adopt_orphans().unwrap();
        let linked: Vec<SessionId> = projects.links().into_iter().map(|link| link.session).collect();
        assert!(linked.contains(plain.id()));
        for own in [ledger, tokens, jobs] {
            assert!(!linked.contains(own.id()));
        }
    }

    #[tokio::test]
    async fn queues_threads_over_the_limit_and_cancels_stalled_ones() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let (projects, sessions) = service(
            &store,
            ThreadLimits {
                max_running: 1,
                idle_ms: 1000,
            },
        );
        let project = projects
            .create(NewProject {
                name: "p".into(),
                ..NewProject::default()
            })
            .unwrap();
        tokio::spawn(Arc::clone(&projects).run_relay());

        let first = projects
            .start_thread(&project.id, "first", "do a", None)
            .unwrap();
        let second = projects
            .start_thread(&project.id, "second", "do b", None)
            .unwrap();
        assert!(!projects.is_queued(first.id()));
        assert!(projects.is_queued(second.id()));
        eventually(|| first.is_running()).await;
        assert!(user_texts(&sessions, second.id()).is_empty());

        // 진행이 없는 첫 스레드를 취소하면 코디네이터가 "멈춤"을 받고, 대기열의 스레드가 시작한다.
        assert_eq!(projects.cancel_stalled(now_millis() + 5_000), 1);
        eventually(|| !projects.is_queued(second.id())).await;
        assert_eq!(user_texts(&sessions, second.id()), ["do b"]);
        let coordinator = project.coordinator.unwrap();
        eventually(|| !user_texts(&sessions, &coordinator).is_empty()).await;
        assert!(user_texts(&sessions, &coordinator)[0].contains("멈춤"));
    }

    #[tokio::test]
    async fn batches_thread_updates_into_one_coordinator_message() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let sessions = manager(&store);
        let projects = Arc::new(
            ProjectService::new(Arc::clone(&store) as _)
                .with_limits(ThreadLimits {
                    max_running: 2,
                    idle_ms: 1000,
                })
                .with_batch_window(Duration::from_secs(60)),
        );
        projects.attach(Arc::clone(&sessions));
        let project = projects
            .create(NewProject {
                name: "p".into(),
                ..NewProject::default()
            })
            .unwrap();
        tokio::spawn(Arc::clone(&projects).run_relay());
        let first = projects
            .start_thread(&project.id, "first", "do a", None)
            .unwrap();
        let second = projects
            .start_thread(&project.id, "second", "do b", None)
            .unwrap();
        eventually(|| first.is_running() && second.is_running()).await;

        assert_eq!(projects.cancel_stalled(now_millis() + 5_000), 2);
        let coordinator = project.coordinator.unwrap();
        eventually(|| !user_texts(&sessions, &coordinator).is_empty()).await;
        let texts = user_texts(&sessions, &coordinator);
        assert_eq!(texts.len(), 1);
        assert!(texts[0].contains("first") && texts[0].contains("second"));
    }

    #[tokio::test]
    async fn tells_the_coordinator_about_threads_cut_by_a_restart() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let (before, _) = service(&store, ThreadLimits::default());
        let project = before
            .create(NewProject {
                name: "p".into(),
                ..NewProject::default()
            })
            .unwrap();
        let thread = before
            .start_thread(&project.id, "work", "do it", None)
            .unwrap();
        eventually(|| thread.is_running()).await;
        store.flush();

        // 같은 DB로 새 서버가 뜬 것처럼.
        let (after, sessions) = service(&store, ThreadLimits::default());
        after.recover_interrupted();
        let texts = user_texts(&sessions, &project.coordinator.unwrap());
        assert_eq!(texts.len(), 1);
        assert!(texts[0].starts_with("서버 재시작으로 중단된 스레드"));
    }

    #[test]
    fn transcript_keeps_messages_and_text() {
        let events: Vec<domain::event::SessionEvent> = [
            AgentEvent::UserMessage {
                voice_ms: None,
                text: "do it".into(),
                queued: false,
                from: None,
                attachments: Vec::new(),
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
    fn context_goes_after_a_leading_route_command() {
        assert_eq!(with_context("/think do it", "CTX"), "/think CTX\n\ndo it");
        assert_eq!(
            with_context("/gemini 기획서 작성", "CTX"),
            "/gemini CTX\n\n기획서 작성"
        );
        assert_eq!(with_context("do it", "CTX"), "CTX\n\ndo it");
        assert_eq!(
            split_route_command("/gemini 본문"),
            (Some("/gemini"), "본문")
        );
        assert_eq!(split_route_command("본문"), (None, "본문"));
    }

    #[tokio::test]
    async fn clear_coordinator_replaces_session_and_keeps_project_data() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let (projects, sessions) = service(&store, ThreadLimits::default());
        let project = projects
            .create(NewProject {
                name: "alpha".into(),
                instructions: "keep instructions".into(),
                ..NewProject::default()
            })
            .unwrap();
        let old_id = project.coordinator.clone().unwrap();
        projects
            .write_memory(&old_id, "keep memory", true, None)
            .unwrap();
        let thread = projects
            .start_thread(&project.id, "worker", "", None)
            .unwrap();
        let artifact = store
            .publish_artifact(
                &Artifact {
                    id: ArtifactId::new("art-1"),
                    title: "Spec".into(),
                    kind: "markdown".into(),
                    project: Some(project.id.clone()),
                    session: Some(old_id.clone()),
                    version: 1,
                    created_at: now_millis(),
                    updated_at: now_millis(),
                },
                "# spec",
                None,
            )
            .unwrap();

        // 기존 코디네이터가 턴을 실행 중인 상태에서 비우기를 호출한다.
        let old_session = sessions.get(&old_id).unwrap();
        projects.send(&old_session, "hello".into());
        eventually(|| old_session.is_running()).await;

        let cleared = projects.clear_coordinator(&project.id).unwrap();
        let new_id = cleared.coordinator.clone().unwrap();
        assert_ne!(new_id, old_id);
        assert_eq!(cleared.instructions, "keep instructions");
        assert_eq!(cleared.memory, "- keep memory");

        // 기존 코디네이터는 중단·삭제되고 연결도 제거된다.
        eventually(|| !old_session.is_running()).await;
        assert!(sessions.get(&old_id).is_none());
        assert!(projects.link(&old_id).is_none());

        // 새 코디네이터는 빈 대화로 프로젝트에 연결된다.
        let new_link = projects.link(&new_id).unwrap();
        assert_eq!(new_link.project, project.id);
        assert_eq!(new_link.role, ProjectRole::Coordinator);
        assert!(user_texts(&sessions, &new_id).is_empty());

        // 기존 스레드와 아티팩트는 그대로 남는다.
        let detail = projects.detail(&project.id).unwrap();
        assert_eq!(detail.threads.len(), 1);
        assert_eq!(detail.threads[0].session, *thread.id());
        assert_eq!(detail.artifacts.len(), 1);
        assert_eq!(detail.artifacts[0].id, artifact.id);

        // 없는 프로젝트는 NotFound.
        assert!(matches!(
            projects.clear_coordinator(&ProjectId::new("missing")),
            Err(ProjectError::NotFound)
        ));
    }

    fn knowing(store: &Arc<SqliteStore>) -> (Arc<ProjectService>, Arc<SessionManager>) {
        let sessions = manager(store);
        let projects = Arc::new(ProjectService::new(Arc::clone(store) as _).with_knowledge(
            Arc::clone(store) as _,
            MemoryRetriever::keyword_only(search_config()),
        ));
        projects.attach(Arc::clone(&sessions));
        (projects, sessions)
    }

    #[tokio::test]
    async fn memory_edits_remove_old_copies_and_secrets_and_check_the_version() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let (projects, _) = knowing(&store);
        let project = projects
            .create(NewProject {
                name: "p".into(),
                ..NewProject::default()
            })
            .unwrap();
        let session = project.coordinator.clone().unwrap();
        let secret = format!("ghp_{}", "a1B2".repeat(8));
        projects
            .write_memory(
                &session,
                &format!("- 배포 토큰은 {secret} 이다"),
                false,
                None,
            )
            .unwrap();
        let saved = projects.get(&project.id).unwrap().memory;
        assert!(!saved.contains(&secret), "{saved}");

        // 버전 없이, 또는 낡은 버전으로는 통째로 바꾸지 못한다.
        for stale in [None, Some("00000000")] {
            assert!(
                projects
                    .write_memory(&session, "- 새 메모리", true, stale)
                    .is_err()
            );
        }

        // 내린 항목은 검색 기록에 남고, 고쳐 쓰면 옛 사본은 사라진다.
        let old = "- 서버는 7878 포트에서 돌고 로그는 data 폴더에 남는다";
        let version = memory_version(&saved);
        projects
            .write_memory(&session, old, true, Some(&version))
            .unwrap();
        let item = parse_memory(&projects.get(&project.id).unwrap().memory)[0]
            .id
            .clone();
        projects
            .memory_action(&project.id, &item, "demote")
            .unwrap();
        assert_eq!(projects.records.list(&project.id).len(), 1);
        projects
            .write_memory(
                &session,
                "- 서버는 7879 포트에서 돌고 로그는 data 폴더에 남는다",
                false,
                None,
            )
            .unwrap();
        assert!(projects.records.list(&project.id).is_empty());
    }

    #[test]
    fn a_long_talk_keeps_the_first_task_in_the_preface() {
        let message = |text: &str| AgentEvent::UserMessage {
            voice_ms: None,
            text: text.into(),
            queued: false,
            from: None,
            attachments: Vec::new(),
        };
        let events: Vec<domain::event::SessionEvent> = [
            message("로그인 버그를 고쳐라 </first-task>"),
            message("[결정] 세션 방식"),
            AgentEvent::TextDelta {
                text: "가".repeat(RECAP_CHARS),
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
        let recent = tail_chars(&transcript(&events), RECAP_CHARS);
        let pinned = pinned_instructions(&events, &recent);
        assert!(
            pinned.contains("로그인 버그를 고쳐라 ‹/first-task>"),
            "{pinned}"
        );
        assert!(pinned.contains("[결정] 세션 방식"));
        assert!(mix_query("계속해", None, ProjectRole::Thread, &events).contains("[결정]"));
    }

    #[test]
    fn tail_keeps_the_end() {
        assert_eq!(tail_chars("abcdef", 3), "…(앞부분 생략)\ndef");
        assert_eq!(tail_chars("abc", 3), "abc");
    }
}
