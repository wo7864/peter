//! 프로젝트 도구(`project` 툴셋)와 Peter 앱 조작 도구(`peter` 툴셋).
//!
//! 도구 하나하나가 짧아서 입력 해석과 실행을 함수 하나로 묶은 [`FnTool`]로 만든다.

use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use domain::{
    event::EventSink,
    ids::{ArtifactId, ProjectId, SessionId},
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::parse_input;
use crate::{DeleteOutcome, NewProject, ProjectPatch, ProjectService, Publish, folders_text};

type Handler =
    dyn Fn(&ProjectService, Value, Option<&SessionId>, &dyn EventSink) -> ToolOutput + Send + Sync;

struct FnTool {
    name: &'static str,
    description: &'static str,
    schema: Value,
    kind: ToolKind,
    projects: Arc<ProjectService>,
    handler: Box<Handler>,
}

#[async_trait]
impl Tool for FnTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name.into(),
            description: self.description.into(),
            input_schema: self.schema.clone(),
        }
    }

    fn kind(&self) -> ToolKind {
        self.kind
    }

    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput {
        // 워크트리 만들기처럼 막히는 일이 있어 런타임 스레드를 비켜 실행한다.
        tokio::task::block_in_place(|| {
            (self.handler)(&self.projects, input, ctx.session_id, ctx.sink)
        })
    }
}

fn tool(
    projects: &Arc<ProjectService>,
    name: &'static str,
    kind: ToolKind,
    description: &'static str,
    schema: Value,
    handler: impl Fn(&ProjectService, Value, Option<&SessionId>, &dyn EventSink) -> ToolOutput
    + Send
    + Sync
    + 'static,
) -> FnTool {
    FnTool {
        name,
        description,
        schema,
        kind,
        projects: Arc::clone(projects),
        handler: Box::new(handler),
    }
}

fn failed(error: impl std::fmt::Display) -> ToolOutput {
    ToolOutput::error(error.to_string())
}

fn caller(session: Option<&SessionId>) -> Result<&SessionId, ToolOutput> {
    session.ok_or_else(|| ToolOutput::error("이 도구는 대화 안에서만 쓸 수 있습니다."))
}

macro_rules! try_out {
    ($value:expr) => {
        match $value {
            Ok(value) => value,
            Err(output) => return output,
        }
    };
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

const PROJECT_INSTRUCTIONS: &str = "- 프로젝트에 속한 대화라면 `project_info`로 프로젝트 지침·메모리·스레드·아티팩트를 볼 수 있다.
- 코디네이터는 코딩뿐 아니라 긴 아티팩트(기획서·설계서·보고서·HTML 시안) 작성·수정과 여러 단계의 웹·코드 조사도 `thread_start`로 스레드에 맡기고(라우터 환경에서는 기본 `route: \"gemini\"`), `thread_message`·`thread_read`·`thread_resolve`로 관리한다.
- 사용자에게 고를 것을 물을 때는 `ask_user`로 결정 카드를 띄운다. 답은 다음 사용자 메시지로 온다.
- 보여 줄 결과물(보고서, 설계 문서, HTML 화면, A2UI 화면)은 `artifact_publish`로 발행한다. 같은 결과물을 고칠 때는 `artifact_id`를 넘겨 새 버전으로 쌓고, 긴 문서는 파일을 수정해 `path`로 넘긴다.";

#[derive(Deserialize)]
struct ThreadStart {
    title: String,
    brief: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    route: Option<String>,
}

#[derive(Deserialize)]
struct ThreadRef {
    thread: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    resolved: Option<bool>,
    #[serde(default)]
    route: Option<String>,
}

/// 라우터 백엔드에서 스레드 메시지 앞에 모델 라우팅 명령을 붙인다.
fn apply_thread_route(
    is_router: bool,
    route: Option<&str>,
    text: &str,
) -> Result<String, ToolOutput> {
    let chosen = match route.map(|r| r.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("gemini") => Some("/gemini"),
        Some("claude") => Some("/claude"),
        Some("auto") => None,
        Some(other) => {
            return Err(ToolOutput::error(format!(
                "지원하지 않는 route입니다: {other} (`gemini`, `claude`, `auto` 중 하나)"
            )));
        }
    };
    if !is_router || text.trim_start().starts_with('/') {
        return Ok(text.to_owned());
    }
    Ok(match chosen {
        Some(cmd) => format!("{cmd} {text}"),
        None => text.to_owned(),
    })
}

#[derive(Deserialize)]
struct ProjectSearch {
    query: String,
    #[serde(default)]
    k: Option<usize>,
}

#[derive(Deserialize)]
struct MemoryWrite {
    base_version: Option<String>,
    text: String,
    #[serde(default)]
    replace: bool,
}

#[derive(Deserialize)]
struct AskUser {
    question: String,
    options: Vec<Value>,
}

#[derive(Deserialize)]
struct ArtifactPublish {
    #[serde(default)]
    title: String,
    kind: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    artifact_id: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
struct ArtifactRead {
    artifact_id: String,
    #[serde(default)]
    version: Option<u32>,
}

/// 프로젝트 협업 도구: 코디네이터·스레드·메모리·결정 카드·아티팩트.
pub fn project_toolset(projects: &Arc<ProjectService>) -> Toolset {
    Toolset::new(
        "project",
        "프로젝트",
        "프로젝트 코디네이터가 스레드를 띄우고 관리하며, 결정 카드와 아티팩트로 사용자와 소통하는 도구.",
    )
    .instructions(PROJECT_INSTRUCTIONS)
    .with(tool(
        projects,
        "ui_guide",
        ToolKind::Observe,
        "채팅에 대화형 화면(A2UI: 폼, 차트, 표, 버튼)을 넣는 방법. 사용자가 그런 화면을 요청했을 때만 읽는다.",
        object(json!({}), &[]),
        |_, _, _, _| ToolOutput::text(crate::prompt::A2UI_PROMPT.trim()),
    ))
    .with(tool(
        projects,
        "project_info",
        ToolKind::Observe,
        "이 대화가 속한 프로젝트의 지침, 메모리, 스레드 목록(상태·브랜치), 아티팩트 목록을 본다.",
        object(json!({}), &[]),
        |projects, _, session, _| {
            let session = try_out!(caller(session));
            projects.describe(session).map_or_else(failed, ToolOutput::text)
        },
    ))
    .with(tool(
        projects,
        "thread_start",
        ToolKind::Act,
        "프로젝트에 스레드(코딩 에이전트 세션)를 띄우고 브리프를 첫 메시지로 보낸다. 프로젝트 폴더(`folder`, 생략하면 첫 폴더)가 git 저장소면 스레드 전용 워크트리·브랜치에서 일한다. 스레드가 턴을 끝내면 결과가 `<thread-update>` 메시지로 돌아온다.",
        object(
            json!({
                "title": {"type": "string", "description": "스레드 이름(3~6단어, 목표를 동사로)."},
                "brief": {"type": "string", "description": "목표, 관련 파일·영역, 완료 기준, 하지 말 것."},
                "project": {"type": "string", "description": "다른 프로젝트에 띄울 때 그 id. 생략하면 이 대화의 프로젝트."},
                "folder": {"type": "string", "description": "스레드가 일할 폴더(절대 경로). 프로젝트 폴더 중 하나를 고른다. 프로젝트에 없던 폴더면 프로젝트에 더한다. 생략하면 첫 폴더."},
                "route": {"type": "string", "enum": ["gemini", "claude", "auto"], "description": "라우터 백엔드에서 스레드가 쓸 모델 경로. 기본은 `gemini`(문서·아티팩트 작성·조사·코딩 절약용). 깊은 추론이 꼭 필요할 때만 `claude`."}
            }),
            &["title", "brief"],
        ),
        |projects, input, session, _| {
            let input: ThreadStart = try_out!(parse_input(input));
            if input.brief.trim().is_empty() {
                return ToolOutput::error("brief가 비었습니다.");
            }
            let brief = try_out!(apply_thread_route(
                projects.is_router(),
                input.route.as_deref(),
                &input.brief,
            ));
            let project = match input.project {
                Some(id) => ProjectId::new(id),
                None => match projects.project_of(try_out!(caller(session))) {
                    Ok(project) => project.id,
                    Err(error) => return failed(error),
                },
            };
            match projects.start_thread(&project, &input.title, &brief, input.folder.as_deref()) {
                Ok(thread) => ToolOutput::text(format!(
                    "스레드를 {}: {} (브랜치 {}).",
                    if projects.is_queued(thread.id()) {
                        "만들었지만 동시 실행 한도가 차서 대기열에 넣었습니다. 앞 스레드가 끝나면 자동으로 시작합니다"
                    } else {
                        "띄웠습니다"
                    },
                    thread.id(),
                    thread.meta().branch.as_deref().unwrap_or("없음")
                )),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "project_ask",
        ToolKind::Act,
        "(Peter 대화 전용) 프로젝트 코디네이터에게 일이나 질문을 넘긴다. 코디네이터가 턴을 끝내면 결과가 `<project-update>` 메시지로 돌아온다.",
        object(
            json!({
                "project": {"type": "string", "description": "프로젝트 id(`peter_projects`)."},
                "text": {"type": "string", "description": "맡길 일이나 물을 것. 사용자가 한 말과 완료 기준을 담는다."}
            }),
            &["project", "text"],
        ),
        |projects, input, session, _| {
            let input: ProjectAsk = try_out!(parse_input(input));
            if input.text.trim().is_empty() {
                return ToolOutput::error("text가 비었습니다.");
            }
            match projects.ask_project(try_out!(caller(session)), &ProjectId::new(input.project), &input.text) {
                Ok(coordinator) => ToolOutput::text(format!("코디네이터({coordinator})에게 넘겼습니다. 결과는 `<project-update>`로 옵니다.")),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "thread_message",
        ToolKind::Act,
        "같은 프로젝트의 스레드에 지시·답을 보낸다. 스레드가 턴 중이면 다음 모델 요청에 함께 들어간다.",
        object(
            json!({
                "thread": {"type": "string", "description": "스레드 id."},
                "text": {"type": "string"},
                "route": {"type": "string", "enum": ["gemini", "claude", "auto"], "description": "라우터 백엔드에서 이 턴에 쓸 모델 경로. 기본 `gemini`."}
            }),
            &["thread", "text"],
        ),
        |projects, input, session, _| {
            let input: ThreadRef = try_out!(parse_input(input));
            let text = input.text.unwrap_or_default();
            if text.trim().is_empty() {
                return ToolOutput::error("text가 비었습니다.");
            }
            let text = try_out!(apply_thread_route(
                projects.is_router(),
                input.route.as_deref(),
                &text,
            ));
            match projects.message_thread(try_out!(caller(session)), &SessionId::new(input.thread), &text) {
                Ok(()) => ToolOutput::text("보냈습니다."),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "thread_read",
        ToolKind::Observe,
        "같은 프로젝트 스레드의 상태와 최근 대화(사용자 메시지·모델 글)를 읽는다.",
        object(json!({ "thread": {"type": "string"} }), &["thread"]),
        |projects, input, session, _| {
            let input: ThreadRef = try_out!(parse_input(input));
            projects
                .read_thread(try_out!(caller(session)), &SessionId::new(input.thread))
                .map_or_else(failed, ToolOutput::text)
        },
    ))
    .with(tool(
        projects,
        "thread_resolve",
        ToolKind::Act,
        "스레드를 끝났다고(해결) 표시하거나 다시 연다. 워크트리와 브랜치는 그대로 남는다.",
        object(
            json!({
                "thread": {"type": "string"},
                "resolved": {"type": "boolean", "description": "기본 true."}
            }),
            &["thread"],
        ),
        |projects, input, session, _| {
            let input: ThreadRef = try_out!(parse_input(input));
            let resolved = input.resolved.unwrap_or(true);
            match projects.resolve_thread(try_out!(caller(session)), &SessionId::new(input.thread), resolved) {
                Ok(()) => ToolOutput::text(if resolved { "해결로 표시했습니다." } else { "다시 열었습니다." }),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "project_memory_write",
        ToolKind::Act,
        "프로젝트 메모리(코디네이터와 모든 스레드가 늘 읽는 짧은 마크다운, `## 제목` 아래 `- 항목`)에 덧붙이거나 통째로 바꾼다. 다음 스레드가 다시 물어야 할 사실만 한 줄씩 남긴다. 예산을 넘으면 고정(`- [고정] …`) 안 된, 오래 안 쓴 항목이 검색 기록으로 내려간다. 비밀값은 적지 않는다.",
        object(
            json!({
                "text": {"type": "string"},
                "replace": {"type": "boolean", "description": "참이면 메모리 전체를 text로 바꾼다. 기본은 끝에 덧붙이기."},
                "base_version": {"type": "string", "description": "replace일 때 필요. 고치기 전 메모리의 버전(메모리 제목이나 `project_info`에 있다)."}
            }),
            &["text"],
        ),
        |projects, input, session, _| {
            let input: MemoryWrite = try_out!(parse_input(input));
            match projects.write_memory(
                try_out!(caller(session)),
                &input.text,
                input.replace,
                input.base_version.as_deref(),
            ) {
                Ok(memory) => {
                    let note = memory.rsplit_once("

(").map(|(_, note)| format!(" ({note}")).unwrap_or_default();
                    ToolOutput::text(format!("메모리를 저장했습니다.{note}"))
                }
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "project_search",
        ToolKind::Observe,
        "프로젝트 기록(메모리에서 내린 항목, 스레드 결과, 지난 코디네이터 대화, 아티팩트)에서 질문과 관련된 부분을 찾는다. 메모리에 없는 지난 일이 필요할 때 쓴다.",
        object(
            json!({
                "query": {"type": "string"},
                "k": {"type": "integer", "description": "찾을 개수(1~10, 기본 5)"}
            }),
            &["query"],
        ),
        |projects, input, session, _| {
            let input: ProjectSearch = try_out!(parse_input(input));
            match projects.project_search(try_out!(caller(session)), &input.query, input.k) {
                Ok(found) => ToolOutput::text(found),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "ask_user",
        ToolKind::Act,
        "사용자에게 결정 카드를 보여 준다. 사용자가 고른 답은 다음 사용자 메시지(`[결정] ...`)로 온다. 이 도구를 부른 뒤에는 턴을 마치고 답을 기다린다.",
        object(
            json!({
                "question": {"type": "string", "description": "한 문장 질문. 카드만 봐도 알 수 있게."},
                "options": {
                    "type": "array",
                    "minItems": 2,
                    "maxItems": 4,
                    "description": "고를 것. 추천안을 맨 앞에 두고 label 끝에 `(추천)`을 붙인다.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "label": {"type": "string"},
                            "description": {"type": "string"}
                        },
                        "required": ["label"]
                    }
                }
            }),
            &["question", "options"],
        ),
        |_, input, _, _| {
            let input: AskUser = try_out!(parse_input(input));
            if input.question.trim().is_empty() || input.options.len() < 2 {
                return ToolOutput::error("question과 두 개 이상의 options가 필요합니다.");
            }
            ToolOutput::text("결정 카드를 보여 줬습니다. 턴을 마치고 사용자의 답을 기다리세요.")
        },
    ))
    .with(tool(
        projects,
        "artifact_publish",
        ToolKind::Act,
        "결과물을 아티팩트로 발행해 사용자 화면의 아티팩트 패널에 띄운다(휴대폰에서도 보인다). `artifact_id`를 주면 같은 아티팩트의 새 버전이 된다. 내용은 `content`로 주거나, 작업 폴더의 파일 `path`로 준다.",
        object(
            json!({
                "title": {"type": "string"},
                "kind": {
                    "type": "string",
                    "description": "`html`(완결된 HTML 문서, 스크립트 허용·격리 실행), `markdown`, `svg`, `mermaid`, `a2ui`(A2UI JSON 메시지), `pdf`(`path`로만), `text` 중 하나."
                },
                "content": {"type": "string"},
                "path": {"type": "string", "description": "작업 폴더 기준 상대 경로 또는 절대 경로."},
                "artifact_id": {"type": "string"},
                "note": {"type": "string", "description": "이 버전에서 바뀐 점."}
            }),
            &["kind"],
        ),
        |projects, input, session, sink| {
            let input: ArtifactPublish = try_out!(parse_input(input));
            let content = match (input.content, input.path) {
                (Some(content), _) => content,
                (None, Some(path)) => {
                    let mut file = std::path::PathBuf::from(&path);
                    if file.is_relative()
                        && let Some(dir) = session.and_then(|session| projects.work_dir(session))
                    {
                        file = dir.join(file);
                    }
                    let read = if input.kind.eq_ignore_ascii_case("pdf") { read_pdf(&file) } else { read_text(&file) };
                    match read {
                        Ok(content) => content,
                        Err(error) => return ToolOutput::error(error),
                    }
                }
                (None, None) => return ToolOutput::error("content나 path 중 하나가 필요합니다."),
            };
            if input.kind.eq_ignore_ascii_case("pdf") && !content.starts_with(PDF_BASE64_HEAD) {
                return ToolOutput::error("pdf는 `content` 대신 파일 `path`로 주세요.");
            }
            let publish = Publish {
                id: input.artifact_id.map(ArtifactId::new),
                title: input.title,
                kind: input.kind,
                content,
                note: input.note,
            };
            match projects.publish(session, Some(sink), publish) {
                Ok(artifact) => ToolOutput::text(format!(
                    "아티팩트 `{}`({}) 버전 {}을 발행해 패널에 열었습니다. id: {}. 사용자에게는 `[제목](artifact:{})`로 링크한다.",
                    artifact.title, artifact.kind, artifact.version, artifact.id, artifact.id
                )),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "artifact_read",
        ToolKind::Observe,
        "아티팩트의 내용(기본은 마지막 버전)을 읽는다. 고쳐서 새 버전을 낼 때 쓴다.",
        object(
            json!({
                "artifact_id": {"type": "string"},
                "version": {"type": "integer", "minimum": 1}
            }),
            &["artifact_id"],
        ),
        |projects, input, _, _| {
            let input: ArtifactRead = try_out!(parse_input(input));
            let id = ArtifactId::new(input.artifact_id);
            let store = projects.store();
            match (store.get_artifact(&id), store.artifact_version(&id, input.version)) {
                (Ok(Some(artifact)), Ok(Some(version))) => ToolOutput::text(format!(
                    "`{}` ({}, 버전 {}/{})\n\n{}",
                    artifact.title, artifact.kind, version.version, artifact.version, version.content
                )),
                (Err(error), _) | (_, Err(error)) => failed(error),
                _ => ToolOutput::error("아티팩트나 버전이 없습니다."),
            }
        },
    ))
}

fn read_text(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if meta.len() > crate::projects::ARTIFACT_MAX_BYTES as u64 {
        return Err(format!("파일이 너무 큽니다: {}", path.display()));
    }
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// base64로 바꾼 PDF의 첫머리(`%PDF-`).
const PDF_BASE64_HEAD: &str = "JVBERi";

/// PDF 파일을 base64로 읽는다. base64가 아티팩트 한도를 넘지 않게 원본은 한도의 3/4까지다.
fn read_pdf(path: &Path) -> Result<String, String> {
    use base64::Engine;
    let meta = std::fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if meta.len() > (crate::projects::ARTIFACT_MAX_BYTES / 4 * 3) as u64 {
        return Err(format!("파일이 너무 큽니다: {}", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !bytes.starts_with(b"%PDF-") {
        return Err(format!("PDF 파일이 아닙니다: {}", path.display()));
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

const PETER_INSTRUCTIONS: &str = "- 사용자가 Peter 앱 자체를 조작해 달라고 하면(프로젝트 만들기·고치기, 대화 목록 보기, 지우기) `peter_*` 도구를 쓴다. 새 작업은 `thread_start`로 알맞은 프로젝트에 띄운다.
- 대화를 지우면 그 대화의 전용 워크트리·브랜치도 지워진다. 지우기 전에 사용자에게 확인받는다.";

#[derive(Deserialize)]
struct ProjectAsk {
    project: String,
    text: String,
}

#[derive(Deserialize)]
struct ProjectCreate {
    name: String,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    first_message: Option<String>,
}

#[derive(Deserialize)]
struct ProjectUpdate {
    project: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    folders: Option<Vec<String>>,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    memory: Option<String>,
}

#[derive(Deserialize)]
struct SessionRef {
    session: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    force: bool,
}

/// Peter 앱 조작 도구: 프로젝트·대화(세션)·워크트리를 대화로 만들고 관리한다.
pub fn peter_toolset(projects: &Arc<ProjectService>) -> Toolset {
    Toolset::new(
        "peter",
        "Peter 조작",
        "에이전트가 Peter 앱의 프로젝트를 만들고 고치며, 대화(세션)와 세션 전용 워크트리를 보고 지우는 도구.",
    )
    .instructions(PETER_INSTRUCTIONS)
    .with(tool(
        projects,
        "peter_projects",
        ToolKind::Observe,
        "모든 프로젝트(id, 이름, 폴더, 코디네이터 대화 id, 기본 프로젝트 여부)를 본다.",
        object(json!({}), &[]),
        |projects, _, _, _| match projects.list() {
            Ok(list) if list.is_empty() => ToolOutput::text("프로젝트가 없습니다."),
            Ok(list) => ToolOutput::text(
                list.iter()
                    .map(|project| {
                        format!(
                            "- {} `{}`{} 폴더 {} 코디네이터 {}",
                            project.id,
                            project.name,
                            if project.is_default {
                                " (기본)"
                            } else if project.is_chief {
                                " (Peter 자신)"
                            } else {
                                ""
                            },
                            folders_text(&project.folders),
                            project.coordinator.as_ref().map_or("(없음)", SessionId::as_str)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Err(error) => failed(error),
        },
    ))
    .with(tool(
        projects,
        "peter_project_create",
        ToolKind::Act,
        "프로젝트를 만든다. 코디네이터 대화도 함께 생긴다. `first_message`를 주면 코디네이터에게 첫 요청으로 보낸다.",
        object(
            json!({
                "name": {"type": "string"},
                "folders": {"type": "array", "items": {"type": "string"}, "description": "스레드가 일할 폴더들(절대 경로, 보통 git 저장소). 첫 폴더가 기본이다. 같은 폴더를 여러 프로젝트에 넣어도 된다."},
                "instructions": {"type": "string", "description": "코디네이터와 모든 스레드가 받을 프로젝트 지침."},
                "first_message": {"type": "string"}
            }),
            &["name"],
        ),
        |projects, input, _, _| {
            let input: ProjectCreate = try_out!(parse_input(input));
            let project = match projects.create(NewProject {
                name: input.name,
                folders: input.folders,
                instructions: input.instructions.unwrap_or_default(),
            }) {
                Ok(project) => project,
                Err(error) => return failed(error),
            };
            if let Some(text) = input.first_message.filter(|text| !text.trim().is_empty())
                && let Some(session) = project
                    .coordinator
                    .as_ref()
                    .and_then(|id| projects.sessions().ok()?.get(id))
            {
                projects.send(&session, text);
            }
            ToolOutput::text(format!(
                "프로젝트 `{}`를 만들었습니다. id {}, 코디네이터 {}",
                project.name,
                project.id,
                project.coordinator.as_ref().map_or("", SessionId::as_str)
            ))
        },
    ))
    .with(tool(
        projects,
        "peter_project_update",
        ToolKind::Act,
        "프로젝트의 이름·폴더 목록·지침·메모리를 바꾼다(준 것만). `folders`는 목록 전체를 바꾼다(빈 목록이면 폴더 없음).",
        object(
            json!({
                "project": {"type": "string"},
                "name": {"type": "string"},
                "folders": {"type": "array", "items": {"type": "string"}},
                "instructions": {"type": "string"},
                "memory": {"type": "string"}
            }),
            &["project"],
        ),
        |projects, input, _, _| {
            let input: ProjectUpdate = try_out!(parse_input(input));
            let patch = ProjectPatch {
                name: input.name,
                folders: input.folders,
                instructions: input.instructions,
                memory: input.memory,
                icon: None,
                color: None,
            };
            match projects.update(&ProjectId::new(input.project), patch) {
                Ok(project) => ToolOutput::text(format!("프로젝트 `{}`를 고쳤습니다.", project.name)),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "peter_sessions",
        ToolKind::Observe,
        "모든 대화(세션)를 본다: id, 제목, 진행 여부, 작업 폴더, 전용 워크트리 브랜치, 속한 프로젝트·역할. 세션 전용 워크트리 목록이기도 하다.",
        object(json!({}), &[]),
        |projects, _, _, _| {
            let sessions = match projects.sessions() {
                Ok(sessions) => sessions,
                Err(error) => return failed(error),
            };
            let links = projects.links();
            match sessions.list() {
                Ok(list) if list.is_empty() => ToolOutput::text("대화가 없습니다."),
                Ok(list) => ToolOutput::text(
                    list.iter()
                        .take(100)
                        .map(|summary| {
                            let meta = &summary.meta;
                            let link = links.iter().find(|link| link.session == meta.id);
                            format!(
                                "- {} `{}`{}{}{}{}",
                                meta.id,
                                meta.title.as_deref().unwrap_or("(제목 없음)"),
                                if summary.running { " · 진행 중" } else { "" },
                                meta.work_dir
                                    .as_ref()
                                    .map(|dir| format!(" · 폴더 {dir}"))
                                    .unwrap_or_default(),
                                meta.branch
                                    .as_ref()
                                    .map(|branch| format!(" · 워크트리 브랜치 {branch}"))
                                    .unwrap_or_default(),
                                link.map(|link| format!(" · 프로젝트 {} {}", link.project, link.role.as_str()))
                                    .unwrap_or_default()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "peter_session_message",
        ToolKind::Act,
        "다른 대화(세션)에 메시지를 보낸다. 프로젝트 세션이면 프로젝트 맥락이 붙는다.",
        object(
            json!({ "session": {"type": "string"}, "text": {"type": "string"} }),
            &["session", "text"],
        ),
        |projects, input, from, _| {
            let input: SessionRef = try_out!(parse_input(input));
            let text = input.text.unwrap_or_default();
            if text.trim().is_empty() {
                return ToolOutput::error("text가 비었습니다.");
            }
            let id = SessionId::new(input.session);
            if from == Some(&id) {
                return ToolOutput::error("자기 자신에게는 보낼 수 없습니다.");
            }
            match projects.sessions().map(|sessions| sessions.get(&id)) {
                Ok(Some(session)) => {
                    projects.send(&session, text);
                    ToolOutput::text("보냈습니다.")
                }
                Ok(None) => ToolOutput::error(format!("대화가 없습니다: {id}")),
                Err(error) => failed(error),
            }
        },
    ))
    .with(tool(
        projects,
        "peter_session_read",
        ToolKind::Observe,
        "대화(세션)의 상태와 최근 대화를 읽는다.",
        object(json!({ "session": {"type": "string"} }), &["session"]),
        |projects, input, _, _| {
            let input: SessionRef = try_out!(parse_input(input));
            projects
                .read_session(&SessionId::new(input.session))
                .map_or_else(failed, ToolOutput::text)
        },
    ))
    .with(tool(
        projects,
        "peter_session_delete",
        ToolKind::Act,
        "대화(세션)를 지운다. 세션 전용 워크트리·브랜치도 지운다. 커밋하지 않은 변경이 있으면 `force` 없이는 지우지 않는다. 사용자 확인을 받은 뒤에만 쓴다.",
        object(
            json!({ "session": {"type": "string"}, "force": {"type": "boolean"} }),
            &["session"],
        ),
        |projects, input, from, _| {
            let input: SessionRef = try_out!(parse_input(input));
            let id = SessionId::new(input.session);
            if from == Some(&id) {
                return ToolOutput::error("지금 대화는 지울 수 없습니다.");
            }
            match projects.sessions().map(|sessions| sessions.delete(&id, input.force)) {
                Ok(Ok(DeleteOutcome::Deleted)) => ToolOutput::text("지웠습니다."),
                Ok(Ok(DeleteOutcome::NotFound)) => ToolOutput::error("대화가 없습니다."),
                Ok(Ok(DeleteOutcome::Dirty)) => ToolOutput::error(
                    "워크트리에 커밋하지 않은 변경이 있어 지우지 않았습니다. 사용자 확인 뒤 force로 다시 부르세요.",
                ),
                Ok(Err(error)) => failed(error),
                Err(error) => failed(error),
            }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_pdf_as_base64_and_refuses_other_files() {
        let dir = std::env::temp_dir().join(format!("peter-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let pdf = dir.join("a.pdf");
        let text = dir.join("a.txt");
        std::fs::write(&pdf, b"%PDF-1.4\n%%EOF").expect("write pdf");
        std::fs::write(&text, b"hello").expect("write text");
        assert!(read_pdf(&pdf).expect("pdf").starts_with(PDF_BASE64_HEAD));
        assert!(read_pdf(&text).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_thread_route_defaults_to_gemini_on_router_and_respects_overrides() {
        assert_eq!(
            apply_thread_route(true, None, "기획서 작성").unwrap(),
            "/gemini 기획서 작성"
        );
        assert_eq!(
            apply_thread_route(true, Some("claude"), "깊은 분석").unwrap(),
            "/claude 깊은 분석"
        );
        assert_eq!(
            apply_thread_route(true, Some("auto"), "그냥 보내기").unwrap(),
            "그냥 보내기"
        );
        assert_eq!(
            apply_thread_route(true, None, "/claude 이미 지정됨").unwrap(),
            "/claude 이미 지정됨"
        );
        assert_eq!(
            apply_thread_route(false, None, "라우터 아님").unwrap(),
            "라우터 아님"
        );
        assert!(apply_thread_route(true, Some("invalid"), "x").is_err());
    }
}
