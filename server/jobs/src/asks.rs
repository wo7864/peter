//! Peter가 먼저 묻는 것과 알아서 한 일. 모델을 부르지 않고 지원 기록만 보고 규칙으로 만든다.

use chrono::{Duration, Local, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::{
    Result,
    sites::Site,
    store::{self, Application, ApplicationChange, Overview, Resume, SILENT_DAYS, Status, Store, db, now},
};

/// 마감까지 이만큼 남은 후보는 지금 묻는다.
const ASK_DEADLINE_DAYS: i64 = 3;
/// 이만큼 남은 후보는 "다음에 물어볼 것"에 둔다.
const UPCOMING_DEADLINE_DAYS: i64 = 7;
/// 바뀐 점을 묻는 이력서 버전 수(최근 것부터).
const NOTE_VERSIONS: usize = 3;
/// "Peter가 한 일"에 보이는 시간.
const DONE_HOURS: i64 = 36;
/// 묻는 시각. 생활 시간이 시작하는 때다.
const ASK_HOUR: &str = "12:00";

/// 누를 수 있는 답 하나.
#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub primary: bool,
}

/// Peter가 묻는 것 하나.
#[derive(Debug, Clone, Serialize)]
pub struct Ask {
    /// `kind:대상`. 답은 이 열쇠로 보낸다.
    pub key: String,
    /// `login` · `deadline` · `silent` · `note` · `site` · `insight`
    pub kind: &'static str,
    pub title: String,
    pub body: Option<String>,
    pub choices: Vec<Choice>,
    pub application_id: Option<i64>,
    pub site: Option<Site>,
    /// "다음에 물어볼 것"이면 물을 시각(`YYYY-MM-DD HH:MM`).
    pub when: Option<String>,
    /// 바뀐 점처럼 그대로 적을 글.
    pub draft: Option<String>,
}

/// Peter가 알아서 한 일 한 줄.
#[derive(Debug, Clone, Serialize)]
pub struct Done {
    pub at: String,
    /// `sync` · `gmail` · `peter`
    pub actor: String,
    pub text: String,
    pub application_id: Option<i64>,
    pub company: Option<String>,
    /// 이 줄의 상태 변경을 되돌릴 수 있다.
    pub undo: bool,
}

fn choice(id: &str, label: &str, primary: bool) -> Choice {
    Choice {
        id: id.to_owned(),
        label: label.to_owned(),
        primary,
    }
}

fn later() -> Choice {
    choice("later", "나중에", false)
}

fn at_noon(day: NaiveDate) -> String {
    format!("{} {ASK_HOUR}", day.format("%Y-%m-%d"))
}

fn day_of(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()
}

/// `Fullstack 12-15`처럼 짧게.
pub(crate) fn resume_short(resume: &Resume) -> String {
    let day = resume.modified_at.get(5..10).unwrap_or_default();
    format!("{} {day}", resume.label).trim().to_owned()
}

fn site_name(site: Site) -> &'static str {
    match site {
        Site::Wanted => "원티드",
        Site::Remember => "리멤버",
        Site::Saramin => "사람인",
        Site::Jobkorea => "잡코리아",
        _ => "직접 지원",
    }
}

/// 앞 버전과 견줘 늘고 빠진 줄로 "바뀐 점"을 만든다. 글이 같으면 `None`.
pub(crate) fn note_draft(before: &str, after: &str) -> Option<String> {
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|line| line.chars().count() >= 4)
            .collect()
    };
    let (old, new) = (lines(before), lines(after));
    let added: Vec<&String> = new.iter().filter(|line| !old.contains(line)).collect();
    let removed = old.iter().filter(|line| !new.contains(line)).count();
    let first = added.first()?;
    let short: String = first.chars().take(30).collect();
    let cut = if first.chars().count() > 30 { "…" } else { "" };
    let mut text = format!("추가: “{short}{cut}”");
    if added.len() > 1 {
        text.push_str(&format!(" 외 {}줄", added.len() - 1));
    }
    if removed > 0 {
        text.push_str(&format!(" · 뺀 줄 {removed}"));
    }
    Some(text)
}

impl Store {
    fn ask_state(&self, key: &str) -> Option<(String, Option<String>)> {
        self.conn()
            .query_row(
                "SELECT state, until FROM ask_state WHERE key = ?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    fn set_ask(&self, key: &str, state: &str, until: Option<&str>) -> Result<()> {
        self.conn()
            .execute(
                "INSERT INTO ask_state VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET state = ?2, until = ?3, at = ?4",
                params![key, state, until, now()],
            )
            .map(drop)
            .map_err(db)
    }

    fn snooze(&self, key: &str, days: i64) -> Result<()> {
        let until = (Local::now() + Duration::days(days)).format("%Y-%m-%d %H:%M").to_string();
        self.set_ask(key, "later", Some(&until))
    }

    /// Peter가 지원 기록 밖에서 한 일을 남긴다.
    pub fn log_activity(&self, text: &str) -> Result<()> {
        self.conn()
            .execute("INSERT INTO activity (at, text) VALUES (?1, ?2)", [now().as_str(), text])
            .map(drop)
            .map_err(db)
    }

    /// 최근에 동기화·메일·Peter가 한 일. 최근 것이 앞.
    pub fn done_recent(&self) -> Result<Vec<Done>> {
        let since = (Local::now() - Duration::hours(DONE_HOURS)).format("%Y-%m-%d %H:%M").to_string();
        let conn = self.conn();
        let mut query = conn
            .prepare(
                "SELECT e.at, e.actor, e.text, e.application_id, c.name,
                 e.before IS NOT NULL AND e.id = (SELECT MAX(id) FROM event x WHERE x.application_id = e.application_id AND x.before IS NOT NULL)
                 FROM event e JOIN application a ON a.id = e.application_id
                 JOIN posting p ON p.id = a.posting_id JOIN company c ON c.id = p.company_id
                 WHERE e.actor IN ('sync', 'gmail', 'peter') AND e.at >= ?1
                 ORDER BY e.id DESC LIMIT 30",
            )
            .map_err(db)?;
        let rows = query
            .query_map([&since], |row| {
                Ok(Done {
                    at: row.get(0)?,
                    actor: row.get(1)?,
                    text: row.get(2)?,
                    application_id: row.get(3)?,
                    company: row.get(4)?,
                    undo: row.get(5)?,
                })
            })
            .map_err(db)?;
        let mut done: Vec<Done> = rows.collect::<rusqlite::Result<_>>().map_err(db)?;
        let mut query = conn
            .prepare("SELECT at, text FROM activity WHERE at >= ?1 ORDER BY id DESC LIMIT 10")
            .map_err(db)?;
        let rows = query
            .query_map([&since], |row| {
                Ok(Done {
                    at: row.get(0)?,
                    actor: "peter".to_owned(),
                    text: row.get(1)?,
                    application_id: None,
                    company: None,
                    undo: false,
                })
            })
            .map_err(db)?;
        done.extend(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?);
        done.sort_by(|a, b| b.at.cmp(&a.at));
        Ok(done)
    }

    /// 사람이 고르지 않아도 되는 빈칸을 규칙으로 채운다. 남긴 일을 돌려준다.
    /// - 사이트에 올린 이력서: 사이트 이력서 수정일에 있던 가장 최근 버전.
    /// - 지원에 쓴 이력서: 지원한 날에 있던 가장 최근 버전.
    pub fn tidy(&self) -> Result<Vec<String>> {
        let resumes = self.resumes()?;
        let mut done = Vec::new();
        if resumes.is_empty() {
            return Ok(done);
        }
        // 그날 있던 가장 최근 버전(목록은 최근 것이 앞).
        let on = |day: &str| resumes.iter().find(|resume| resume.modified_at.get(..10).unwrap_or_default() <= day);
        for row in self.site_resumes(&resumes)? {
            if row.resume.is_some() {
                continue;
            }
            let Some(found) = row.modified_at.as_deref().and_then(&on) else { continue };
            self.set_site_resume(row.site, Some(found.id), None)?;
            let text = format!("{}에 올린 이력서를 {}(으)로 맞춤", site_name(row.site), resume_short(found));
            self.log_activity(&text)?;
            done.push(text);
        }
        for item in self.applications()? {
            if item.resume.is_some() || !item.status.submitted() {
                continue;
            }
            let Some(found) = item.applied_at.as_deref().and_then(&on) else { continue };
            let change = ApplicationChange {
                resume: Some(found.id),
                ..ApplicationChange::default()
            };
            self.change(item.id, change, "peter")?;
        }
        Ok(done)
    }

    /// 지금 물을 것과 다음에 물을 것.
    pub(crate) fn asks(&self, overview: &Overview) -> (Vec<Ask>, Vec<Ask>) {
        let today = store::today();
        let now_text = now();
        let (mut asks, mut upcoming) = (Vec::new(), Vec::new());
        // 답했으면 빼고, 미뤘으면 다음에 물을 것으로.
        let mut place = |mut ask: Ask, when: Option<String>| match self.ask_state(&ask.key) {
            Some((state, _)) if state == "done" => {}
            Some((_, Some(until))) if until > now_text => {
                ask.when = Some(until);
                upcoming.push(ask);
            }
            _ => match when {
                Some(when) if when > now_text => {
                    ask.when = Some(when);
                    upcoming.push(ask);
                }
                _ => asks.push(ask),
            },
        };
        let base = |key: String, kind: &'static str, title: String| Ask {
            key,
            kind,
            title,
            body: None,
            choices: Vec::new(),
            application_id: None,
            site: None,
            when: None,
            draft: None,
        };

        // 로그인이 풀린 사이트.
        let sync: Vec<(Site, String)> = overview
            .last_sync
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|item| Some((Site::parse(item["site"].as_str()?)?, item["state"].as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        for (site, state) in sync.iter().filter(|(_, state)| state == "login" || state == "blocked") {
            let name = site_name(*site);
            let mut ask = base(
                format!("login:{}", site.id()),
                "login",
                if state == "login" {
                    format!("{name} 로그인이 풀렸어요. 로그인하면 바로 다시 맞출게요.")
                } else {
                    format!("{name}가 자동 읽기를 막았어요. 사이트에서 직접 확인해 주세요.")
                },
            );
            ask.site = Some(*site);
            if state == "login" {
                ask.choices.push(choice("login", "로그인 열기", true));
            }
            ask.choices.push(later());
            place(ask, None);
        }

        let mut by_deadline: Vec<(&Application, i64)> = overview
            .applications
            .iter()
            .filter(|item| item.status == Status::Candidate)
            .filter_map(|item| {
                let left = (day_of(item.deadline.as_deref()?)? - today).num_days();
                (0..=UPCOMING_DEADLINE_DAYS).contains(&left).then_some((item, left))
            })
            .collect();
        by_deadline.sort_by_key(|(_, left)| *left);
        for (item, left) in by_deadline {
            let when = match left {
                0 => "오늘".to_owned(),
                1 => "내일".to_owned(),
                2 => "모레".to_owned(),
                _ => format!("{left}일 뒤"),
            };
            let fit = item.fit.map(|fit| format!(" 적합도 {fit}.")).unwrap_or_default();
            let mut ask = base(
                format!("deadline:{}", item.id),
                "deadline",
                format!("{} 공고가 {when} 마감돼요.{fit} 지원할까요?", item.company),
            );
            ask.body = item.title.clone();
            ask.application_id = Some(item.id);
            ask.choices = vec![
                choice("apply", "지원 화면 열기", true),
                choice("skip", "이번엔 넘길게요", false),
                later(),
            ];
            let ask_on = day_of(item.deadline.as_deref().unwrap_or_default())
                .map(|deadline| at_noon(deadline - Duration::days(ASK_DEADLINE_DAYS)));
            place(ask, ask_on);
        }

        for item in &overview.applications {
            if item.status != Status::Applied {
                continue;
            }
            let Some(applied) = item.applied_at.as_deref().and_then(day_of) else { continue };
            let days = (today - applied).num_days();
            if days < SILENT_DAYS - 3 {
                continue;
            }
            let mut ask = base(
                format!("silent:{}", item.id),
                "silent",
                format!("{}가 {days}일째 답이 없어요. 더 기다릴까요, 정리할까요?", item.company),
            );
            ask.body = Some(format!("{} · {} 지원", site_name(item.site), applied.format("%m-%d")));
            ask.application_id = Some(item.id);
            ask.choices = vec![
                choice("wait", "더 기다릴게요", false),
                choice("reject", "탈락으로 정리", false),
                later(),
            ];
            place(ask, Some(at_noon(applied + Duration::days(SILENT_DAYS))));
        }

        // 새 이력서 버전: 앞 버전과 견준 바뀐 점을 적어 둘지.
        for pair in overview.resumes.windows(2).take(NOTE_VERSIONS) {
            let (new, old) = (&pair[0], &pair[1]);
            if new.note.is_some() {
                continue;
            }
            let (Ok(Some(after)), Ok(Some(before))) = (self.resume_text(new.id), self.resume_text(old.id)) else {
                continue;
            };
            let Some(draft) = note_draft(&before, &after) else { continue };
            let mut ask = base(
                format!("note:{}", new.id),
                "note",
                format!("이력서 {}가 새로 생겼어요. {}과 견줘 바뀐 점을 이렇게 적어 둘까요?", resume_short(new), resume_short(old)),
            );
            ask.body = Some(draft.clone());
            ask.draft = Some(draft);
            ask.choices = vec![
                choice("save", "이렇게 적기", true),
                choice("edit", "고쳐 쓰기", false),
                choice("skip", "안 적을게요", false),
            ];
            place(ask, None);
        }

        let current = overview.resumes.iter().find(|resume| resume.current);
        for row in &overview.sites {
            let name = site_name(row.site);
            match (row.state.as_str(), current) {
                ("stale", Some(current)) => {
                    let mut ask = base(
                        format!("site:{}:{}", row.site.id(), current.id),
                        "site",
                        format!("{name} 이력서가 기준({})보다 예전 버전이에요. 사이트에도 올렸나요?", resume_short(current)),
                    );
                    ask.site = Some(row.site);
                    ask.choices = vec![choice("updated", "올렸어요", true), later()];
                    place(ask, None);
                }
                ("unknown", Some(_)) => {
                    let mut ask = base(
                        format!("site:{}:unknown", row.site.id()),
                        "site",
                        format!("{name}에 올린 이력서는 어느 버전인가요?"),
                    );
                    ask.site = Some(row.site);
                    ask.choices = overview
                        .resumes
                        .iter()
                        .take(3)
                        .map(|resume| choice(&format!("pick:{}", resume.id), &resume_short(resume), false))
                        .collect();
                    ask.choices.push(choice("unknown", "모르겠어요", false));
                    place(ask, None);
                }
                _ => {}
            }
        }

        for item in overview.insights.iter().filter(|item| item.state == "open") {
            let mut ask = base(format!("insight:{}", item.id), "insight", item.suggestion.clone());
            ask.body = Some(item.body.clone());
            ask.choices = vec![choice("done", "해 볼게요", true), choice("skip", "넘기기", false)];
            place(ask, None);
        }
        upcoming.sort_by(|a, b| a.when.cmp(&b.when));
        (asks, upcoming)
    }

    /// 질문에 답한다. 화면에 띄울 한 줄을 돌려준다.
    pub fn answer(&self, key: &str, choice: &str, text: Option<&str>) -> Result<String> {
        let (kind, rest) = key.split_once(':').ok_or("없는 질문입니다")?;
        if choice == "later" {
            self.snooze(key, 1)?;
            return Ok("내일 다시 물어볼게요".into());
        }
        let id = || rest.split(':').next().and_then(|id| id.parse::<i64>().ok()).ok_or("없는 질문입니다");
        let message = match (kind, choice) {
            ("deadline", "apply") => {
                self.snooze(key, 1)?;
                "지원 화면을 열었어요. 제출은 직접 해 주세요".to_owned()
            }
            ("deadline", "skip") => {
                self.set_ask(key, "done", None)?;
                "이번 공고는 넘길게요".to_owned()
            }
            ("silent", "wait") => {
                self.snooze(key, 7)?;
                "일주일 뒤에 다시 물어볼게요".to_owned()
            }
            ("silent", "reject") => {
                let change = ApplicationChange {
                    status: Some(Status::Rejected),
                    ..ApplicationChange::default()
                };
                self.change(id()?, change, "user")?;
                self.set_ask(key, "done", None)?;
                "탈락으로 정리했어요".to_owned()
            }
            ("note", "save") => {
                let note = text.map(str::trim).filter(|text| !text.is_empty()).ok_or("적을 글이 비었습니다")?;
                self.change_resume(id()?, false, Some(note.to_owned()))?;
                self.set_ask(key, "done", None)?;
                "바뀐 점을 적었어요".to_owned()
            }
            ("note", "skip") | ("site", "unknown") => {
                self.set_ask(key, "done", None)?;
                "알겠어요".to_owned()
            }
            ("site", "updated") => {
                let mut parts = rest.split(':');
                let site = parts.next().and_then(Site::parse).ok_or("없는 사이트입니다")?;
                let resume = parts.next().and_then(|id| id.parse().ok()).ok_or("없는 버전입니다")?;
                self.set_site_resume(site, Some(resume), None)?;
                self.set_ask(key, "done", None)?;
                format!("{} 이력서를 기준 버전으로 적었어요", site_name(site))
            }
            ("site", pick) if pick.starts_with("pick:") => {
                let site = rest.split(':').next().and_then(Site::parse).ok_or("없는 사이트입니다")?;
                let resume = pick["pick:".len()..].parse().map_err(|_| "없는 버전입니다")?;
                self.set_site_resume(site, Some(resume), None)?;
                self.set_ask(key, "done", None)?;
                format!("{} 이력서를 적었어요", site_name(site))
            }
            ("insight", state @ ("done" | "skip")) => {
                self.set_insight(id()?, if state == "done" { "done" } else { "skipped" })?;
                "알겠어요".to_owned()
            }
            _ => return Err(format!("답할 수 없는 선택입니다: {choice}")),
        };
        Ok(message)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn note_draft_lists_added_and_removed_lines() {
        let before = "홍길동\n경력 A사 3년\nRust, Go";
        let after = "홍길동\n경력 A사 3년\n프로젝트 Peter 비서 앱\nRust, Go, TypeScript";
        assert_eq!(
            note_draft(before, after).as_deref(),
            Some("추가: “프로젝트 Peter 비서 앱” 외 1줄 · 뺀 줄 1")
        );
        assert_eq!(note_draft(before, before), None);
    }

    #[test]
    fn a_silent_application_is_asked_and_answered_once() {
        let store = Store::in_memory().unwrap();
        let applied = (store::today() - Duration::days(SILENT_DAYS + 1)).format("%Y-%m-%d").to_string();
        let item = store
            .add(
                crate::NewApplication {
                    company: "해늘랩".into(),
                    status: Some(Status::Applied),
                    applied_at: Some(applied),
                    ..crate::NewApplication::default()
                },
                "user",
                false,
            )
            .unwrap();
        let overview = store.overview().unwrap();
        let ask = overview.asks.iter().find(|ask| ask.kind == "silent").unwrap();
        assert_eq!(ask.key, format!("silent:{}", item.id));
        // 기다리기로 하면 다음에 물을 것으로 간다.
        store.answer(&ask.key, "wait", None).unwrap();
        let overview = store.overview().unwrap();
        assert!(overview.asks.iter().all(|ask| ask.kind != "silent"));
        assert!(overview.upcoming.iter().any(|ask| ask.kind == "silent" && ask.when.is_some()));
        store.answer(&format!("silent:{}", item.id), "reject", None).unwrap();
        assert_eq!(store.application(item.id).unwrap().status, Status::Rejected);
        assert!(store.answer("silent:x", "dance", None).is_err());
    }
}
