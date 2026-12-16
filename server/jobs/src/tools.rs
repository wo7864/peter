//! 구직 대화 전용 도구. 다른 대화와 바깥 MCP에는 보이지 않는다.
//! 지원서를 내거나 동의하는 도구는 없다.

use std::{fmt::Write as _, sync::Arc};

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset, parse_input},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Application, ApplicationChange, Group, JobService, NewApplication, Result, Site, Status,
    company_key,
};

/// 검색 결과의 기본 건수와 최댓값.
const ROWS: usize = 12;
const MAX_ROWS: usize = 20;

pub fn toolset(jobs: &Arc<JobService>) -> Toolset {
    Toolset::new(
        "jobs",
        "구직",
        "지원 기록을 읽고 고치며, 구직 사이트의 공고를 짧게 읽는 도구.",
    )
    .with(ReadTool(Arc::clone(jobs)))
    .with(SiteTool(Arc::clone(jobs)))
    .with(WriteTool(Arc::clone(jobs)))
}

fn line(item: &Application) -> String {
    let mut text = format!(
        "#{} {} · {} · {}",
        item.id,
        item.company,
        item.status.label(),
        item.site.label()
    );
    let fit = item.fit.map(|fit| fit.to_string());
    for (name, value) in [
        ("", &item.title),
        ("", &item.size),
        ("마감 ", &item.deadline),
        ("지원 ", &item.applied_at),
        ("적합도 ", &fit),
        ("메모 ", &item.memo),
    ] {
        if let Some(value) = value {
            let _ = write!(text, " · {name}{value}");
        }
    }
    if item.draft {
        text.push_str(" · 임시저장");
    }
    text
}

fn output(result: Result<String>) -> ToolOutput {
    match result {
        Ok(text) => ToolOutput::text(text),
        Err(text) => ToolOutput::error(text),
    }
}

struct ReadTool(Arc<JobService>);

#[derive(Debug, Deserialize)]
struct ReadInput {
    what: String,
    status: Option<Status>,
    id: Option<i64>,
}

impl ReadTool {
    fn read(&self, input: &ReadInput) -> Result<String> {
        match input.what.as_str() {
            "list" => {
                let items = self.0.store().applications()?;
                let lines: Vec<String> = items
                    .iter()
                    .filter(|item| input.status.is_none_or(|status| status == item.status))
                    .map(line)
                    .collect();
                Ok(format!("{}건\n{}", lines.len(), lines.join("\n")))
            }
            "item" => self.item(input.id.ok_or("id가 필요합니다")?),
            "resume" => match self.0.resume_for_model()? {
                Some((name, text)) => Ok(format!("{name}\n{text}")),
                None => Err("이력서 글을 읽지 못했습니다".into()),
            },
            "stats" => self.stats(),
            other => Err(format!("없는 what입니다: {other}")),
        }
    }

    fn item(&self, id: i64) -> Result<String> {
        let store = self.0.store();
        let item = store.application(id)?;
        let mut out = line(&item);
        for (name, value) in [
            ("주소", &item.url),
            ("요약", &item.summary),
            ("적합도 이유", &item.fit_reason),
        ] {
            if let Some(value) = value {
                let _ = write!(out, "\n{name}: {value}");
            }
        }
        for event in store.events(id)?.iter().take(8) {
            let _ = write!(out, "\n{} {}", event.at, event.text);
        }
        Ok(out)
    }

    fn stats(&self) -> Result<String> {
        let stats = self.0.store().stats()?;
        let mut out = format!(
            "결과 {}건(통과·탈락 {}건, 나머지는 2주 무응답)",
            stats.results, stats.replies
        );
        if !stats.enough {
            let _ = write!(
                out,
                "\n견주기에 적다. 결과 {}건과 답 1건 이상이 모이기 전에는 직무·규모·이력서를 비교해 말하지 않는다.",
                stats.needed
            );
        }
        for (name, groups) in [
            ("직무", &stats.by_role),
            ("규모", &stats.by_size),
            ("이력서", &stats.by_resume),
        ] {
            let lines: String = groups.iter().map(group).collect();
            let _ = write!(out, "\n[{name}]{lines}");
        }
        Ok(out)
    }
}

fn group(group: &Group) -> String {
    format!(
        "\n- {}: 지원 {}, 통과 {}, 탈락 {}, 무응답 {}",
        group.name, group.applied, group.passed, group.rejected, group.silent
    )
}

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "jobs_read".into(),
            description: "지원 기록을 읽는다. list=기록 목록(status로 거름), item=한 건의 요약과 이력, \
                resume=지금 기준 이력서 글, stats=직무·규모·이력서 버전별 반응."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "what": {"type": "string", "enum": ["list", "item", "resume", "stats"]},
                    "status": {"type": "string", "enum": Status::ALL.map(Status::id)},
                    "id": {"type": "integer", "description": "item에 쓰는 기록 번호(#뒤 숫자)"}
                },
                "required": ["what"]
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<ReadInput>(input) {
            Ok(input) => output(self.read(&input)),
            Err(error) => error,
        }
    }
}

struct SiteTool(Arc<JobService>);

#[derive(Debug, Deserialize)]
struct SiteInput {
    action: String,
    site: Option<Site>,
    query: Option<String>,
    #[serde(default)]
    large: bool,
    posting: Option<String>,
    #[serde(default)]
    refresh: bool,
    limit: Option<usize>,
}

impl SiteTool {
    async fn run(&self, input: SiteInput) -> Result<String> {
        match input.action.as_str() {
            "search" => self.search(input).await,
            "detail" => self.detail(input).await,
            "sync" => {
                let mut out = String::from("지원 현황 동기화");
                for result in self.0.sync(input.site).await? {
                    let _ = write!(
                        out,
                        "\n- {}: {} {}건, 추가 [{}], 바뀜 [{}] {}",
                        result.site.label(),
                        result.state,
                        result.found,
                        result.added.join(", "),
                        result.changed.join(", "),
                        result.message.unwrap_or_default()
                    );
                }
                Ok(out)
            }
            other => Err(format!("없는 action입니다: {other}")),
        }
    }

    async fn search(&self, input: SiteInput) -> Result<String> {
        let site = input.site.ok_or("site가 필요합니다")?;
        let limit = input.limit.unwrap_or(ROWS).clamp(1, MAX_ROWS);
        let query = input.query.unwrap_or_default();
        let rows = self.0.search(site, &query, input.large, limit).await?;
        if rows.is_empty() {
            return Ok("검색 결과가 없습니다".into());
        }
        let known = self.0.store().applications()?;
        let mut out = format!("{} {}건 (공고 번호 | 글)", site.label(), rows.len());
        for row in rows {
            let keys: Vec<String> = row.lines.iter().map(|line| company_key(line)).collect();
            let same = known.iter().find(|item| {
                let posting = item.site == site && item.external_id.as_ref() == Some(&row.id);
                posting || keys.contains(&company_key(&item.company))
            });
            let _ = write!(out, "\n{} | {}", row.id, row.lines.join(" · "));
            if let Some(item) = same {
                let _ = write!(out, " | 이미 있음: #{} {}", item.id, item.status.label());
            }
        }
        Ok(out)
    }

    async fn detail(&self, input: SiteInput) -> Result<String> {
        let posting = input.posting.ok_or("posting이 필요합니다")?;
        let (site, id) = match Site::from_url(&posting) {
            Some(found) => found,
            None => (input.site.ok_or("site가 필요합니다")?, posting),
        };
        let detail = self.0.detail(site, &id, input.refresh).await?;
        let mut out = format!("{} 공고 {id}: {}", site.label(), detail.company);
        for (name, value) in [
            ("직무", &detail.title),
            ("규모", &detail.size),
            ("경력", &detail.career),
            ("마감", &detail.deadline),
        ] {
            if let Some(value) = value {
                let _ = write!(out, " · {name} {value}");
            }
        }
        if detail.closed {
            out.push_str(" · 마감된 공고");
        }
        let _ = write!(out, "\n{}", detail.body);
        Ok(out)
    }
}

#[async_trait]
impl Tool for SiteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "jobs_site".into(),
            description: "구직 사이트를 짧게 읽는다. search=공고 검색, detail=공고 하나(한 번 읽으면 저장됨), \
                sync=지원 현황을 읽어 기록 갱신."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["search", "detail", "sync"]},
                    "site": {"type": "string", "enum": Site::JOB_SITES.map(Site::id)},
                    "query": {"type": "string", "description": "검색어. 짧은 직무 이름이 잘 맞는다"},
                    "large": {"type": "boolean", "description": "잡코리아에서 대기업만"},
                    "posting": {"type": "string", "description": "공고 번호 또는 공고 주소"},
                    "refresh": {"type": "boolean", "description": "저장된 공고 대신 다시 읽기"},
                    "limit": {"type": "integer"}
                },
                "required": ["action"]
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<SiteInput>(input) {
            Ok(input) => output(self.run(input).await),
            Err(error) => error,
        }
    }
}

struct WriteTool(Arc<JobService>);

#[derive(Debug, Deserialize)]
struct WriteInput {
    action: String,
    id: Option<i64>,
    add: Option<NewApplication>,
    change: Option<ApplicationChange>,
    body: Option<String>,
    suggestion: Option<String>,
}

impl WriteTool {
    fn write(&self, input: WriteInput) -> Result<String> {
        let store = self.0.store();
        let id = input.id.ok_or("id가 필요합니다");
        match input.action.as_str() {
            // 같은 회사를 겹쳐 더하는 것은 화면에서 사람만 할 수 있다.
            "add" => {
                let item = store.add(input.add.ok_or("add가 필요합니다")?, "talk", false)?;
                Ok(format!("더함: {}", line(&item)))
            }
            "change" => {
                let change = input.change.ok_or("change가 필요합니다")?;
                Ok(format!("고침: {}", line(&store.change(id?, change, "talk")?)))
            }
            "undo" => Ok(format!("되돌림: {}", line(&store.undo(id?)?))),
            "remove" => {
                store.remove(id?)?;
                Ok("후보에서 뺐습니다".into())
            }
            "insight" => {
                let (body, suggestion) = (input.body, input.suggestion);
                store.add_insight(&body.unwrap_or_default(), &suggestion.unwrap_or_default())?;
                Ok("제안을 남겼습니다".into())
            }
            other => Err(format!("없는 action입니다: {other}")),
        }
    }
}

#[async_trait]
impl Tool for WriteTool {
    fn spec(&self) -> ToolSpec {
        let fields = json!({
            "status": {"type": "string", "enum": Status::ALL.map(Status::id)},
            "applied_at": {"type": "string", "description": "YYYY-MM-DD"},
            "deadline": {"type": "string", "description": "YYYY-MM-DD"},
            "title": {"type": "string"},
            "size": {"type": "string", "description": "직원 수. 공고에 있는 것만"},
            "memo": {"type": "string"},
            "summary": {"type": "string", "description": "공고 요약 3줄 안팎"},
            "fit": {"type": "integer", "description": "이력서와의 적합도 0~100"},
            "fit_reason": {"type": "string", "description": "적합도 이유 1~2줄"}
        });
        let mut add = fields.clone();
        add["company"] = json!({"type": "string"});
        add["site"] = json!({"type": "string", "enum": ["wanted", "remember", "saramin", "jobkorea", "direct"]});
        add["external_id"] = json!({"type": "string", "description": "공고 번호"});
        add["url"] = json!({"type": "string"});
        ToolSpec {
            name: "jobs_write".into(),
            description: "지원 기록을 고친다. add=후보나 지원 기록 더하기(같은 회사가 있으면 거절됨), \
                change=상태·메모·요약·적합도 고치기, undo=마지막 상태 변경 되돌리기, remove=후보 빼기, \
                insight=반응 분석과 제안 남기기."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["add", "change", "undo", "remove", "insight"]},
                    "id": {"type": "integer"},
                    "add": {"type": "object", "properties": add, "required": ["company", "site"]},
                    "change": {"type": "object", "properties": fields},
                    "body": {"type": "string", "description": "insight: 숫자로 본 반응"},
                    "suggestion": {"type": "string", "description": "insight: 이력서·지원 방향 제안 하나"}
                },
                "required": ["action"]
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<WriteInput>(input) {
            Ok(input) => output(self.write(input)),
            Err(error) => error,
        }
    }
}
