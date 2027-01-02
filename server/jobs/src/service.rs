//! 사이트 읽기·동기화·이력서 훑기. 여기까지는 모델을 쓰지 않는다.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::Serialize;

use crate::{
    Result,
    fill::{self, Filled, Profile},
    reader::{Page, PageReader},
    resume,
    sites::{self, Detail, Row, Site},
    store::{
        self, Application, ApplicationChange, ImportItem, NewApplication, RESUME_DIR, Status, Store,
    },
};

/// 공개 화면을 받을 때 쓰는 이름. 사람 브라우저인 척하지 않는다.
const USER_AGENT: &str = "PeterPersonalAssistant/1.0";
/// 화면이 늦게 그려지는 사이트를 기다리는 횟수와 간격.
const TRIES: u32 = 8;
const WAIT: Duration = Duration::from_millis(800);
/// 지원 현황에서 한 번에 읽는 공고 수.
const APPLIED_ROWS: usize = 60;
/// 지원 현황에서 넘겨 볼 쪽 수.
const APPLIED_PAGES: usize = 10;

/// 사이트 하나를 맞춘 결과.
#[derive(Debug, Clone, Serialize)]
pub struct SiteSync {
    pub site: Site,
    /// `ok` · `login` · `blocked` · `empty` · `error`
    pub state: &'static str,
    pub found: usize,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub message: Option<String>,
}

impl SiteSync {
    fn new(site: Site, state: &'static str, message: Option<&str>) -> Self {
        Self {
            site,
            state,
            found: 0,
            added: Vec::new(),
            changed: Vec::new(),
            message: message.map(str::to_owned),
        }
    }
}

pub struct JobService {
    store: Arc<Store>,
    reader: Option<Arc<dyn PageReader>>,
    http: reqwest::Client,
    /// 내장 브라우저는 화면이 하나라 한 번에 한 일만 한다.
    busy: tokio::sync::Mutex<()>,
}

/// 글의 대략적인 토큰 수(한글 한 글자는 한 토큰, 영어·기호는 네 글자에 한 토큰).
fn tokens(text: &str) -> u64 {
    let ascii = text.chars().filter(char::is_ascii).count();
    (text.chars().count() - ascii + ascii / 4) as u64
}

/// 같은 사이트인지 견줄 때 쓰는 주소의 끝 세 마디(`wanted.co.kr`).
fn domain(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    let parts: Vec<&str> = url.host_str()?.rsplit('.').take(3).collect();
    Some(parts.join("."))
}

impl JobService {
    pub fn new(store: Arc<Store>, reader: Option<Arc<dyn PageReader>>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            store,
            reader,
            http,
            busy: tokio::sync::Mutex::default(),
        })
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// 이력서 원본 폴더를 정한다(읽기만 한다).
    pub fn set_resume_dir(&self, dir: &str) -> Result<()> {
        let dir = dir.trim();
        if !Path::new(dir).is_dir() {
            return Err(format!("그런 폴더가 없습니다: {dir}"));
        }
        self.store.set_meta(RESUME_DIR, dir)
    }

    /// 이력서 폴더를 훑어 새 버전을 남기고 새로 찾은 수를 돌려준다.
    pub async fn scan_resumes(&self) -> Result<usize> {
        let Some(dir) = self.store.meta(RESUME_DIR).map(PathBuf::from) else {
            return Ok(0);
        };
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || {
            let files = resume::scan(&dir, |name, sha| store.has_resume(name, sha))?;
            let mut added = 0;
            for file in &files {
                added += usize::from(store.add_resume(file)?);
            }
            Ok(added)
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// 손으로 적은 지난 지원 기록을 가져온다. 이미 있는 회사는 건너뛰고 까닭을 돌려준다.
    pub fn import(&self, items: Vec<ImportItem>) -> Result<(usize, Vec<String>)> {
        let resumes = self.store.resumes()?;
        let (mut added, mut skipped) = (0, Vec::new());
        for item in items {
            let mut new = item.application;
            if let Some(name) = item.resume_name {
                new.resume = resumes
                    .iter()
                    .find(|resume| resume.name == name)
                    .map(|resume| resume.id);
            }
            match self.store.add(new, "import", false) {
                Ok(_) => added += 1,
                Err(reason) => skipped.push(reason),
            }
        }
        Ok((added, skipped))
    }

    // ---- 검색·공고 ----

    pub async fn search(
        &self,
        site: Site,
        query: &str,
        large: bool,
        limit: usize,
    ) -> Result<Vec<Row>> {
        let result = self.search_rows(site, query, large, limit).await;
        match &result {
            Ok((rows, raw)) => {
                let out = rows
                    .iter()
                    .flat_map(|row| &row.lines)
                    .map(|line| tokens(line))
                    .sum();
                self.store
                    .count_use(site, "search", false, false, out, *raw);
            }
            Err(_) => self.store.count_use(site, "search", false, true, 0, 0),
        }
        result.map(|(rows, _)| rows)
    }

    async fn search_rows(
        &self,
        site: Site,
        query: &str,
        large: bool,
        limit: usize,
    ) -> Result<(Vec<Row>, u64)> {
        let query = query.trim();
        if query.is_empty() {
            return Err("검색어가 비어 있습니다".into());
        }
        let url = site.search_url(query, large)?;
        let (mut rows, raw) = if site.plain_search() {
            let html = self.fetch(&url).await?;
            (sites::parse_search(site, &html), tokens(&html))
        } else {
            let _busy = self.busy.lock().await;
            let reader = self.reader()?;
            let back = reader.url().await.ok();
            let page = self
                .page(reader, &url, &sites::rows_script(site, limit))
                .await;
            self.go_back(reader, back).await;
            let page = page?;
            if page.blocked() {
                return Err("사이트가 자동 접근을 막았습니다. 사이트에서 직접 찾아 주세요".into());
            }
            let rows = page
                .rows
                .into_iter()
                .map(|row| Row {
                    id: row.id,
                    lines: sites::tidy(row.lines),
                    ..row
                })
                .collect();
            (rows, page.size)
        };
        rows.truncate(limit);
        Ok((rows, raw))
    }

    /// 공고 하나. 한 번 읽은 공고는 저장된 것을 준다.
    pub async fn detail(&self, site: Site, id: &str, refresh: bool) -> Result<Detail> {
        if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(format!("공고 번호는 숫자여야 합니다: {id}"));
        }
        if !refresh && let Some(detail) = self.store.cached(site, id)? {
            let out = tokens(&detail.body);
            self.store.count_use(site, "detail", true, false, out, 0);
            return Ok(detail);
        }
        match self.fetch_detail(site, id).await {
            Ok((detail, raw)) => {
                let out = tokens(&detail.body);
                self.store.count_use(site, "detail", false, false, out, raw);
                self.store.save_detail(site, id, &detail)?;
                Ok(detail)
            }
            Err(error) => {
                self.store.count_use(site, "detail", false, true, 0, 0);
                Err(error)
            }
        }
    }

    /// 공고 주소에서 새 후보를 만든다(저장은 하지 않는다).
    pub async fn from_posting(&self, url: &str) -> Result<NewApplication> {
        let (site, id) = Site::from_url(url)
            .ok_or("네 사이트(원티드·리멤버·사람인·잡코리아)의 공고 주소가 아닙니다")?;
        let detail = self.detail(site, &id, false).await?;
        Ok(NewApplication {
            company: detail.company,
            site,
            external_id: Some(id),
            title: detail.title,
            size: detail.size,
            deadline: detail.deadline,
            ..NewApplication::default()
        })
    }

    async fn fetch_detail(&self, site: Site, id: &str) -> Result<(Detail, u64)> {
        let url = site
            .posting_url(id)
            .ok_or("자사 사이트 공고는 읽을 수 없습니다")?;
        let html = self.fetch(&url).await?;
        let extra = match site {
            Site::Saramin => {
                let url = format!(
                    "https://www.saramin.co.kr/zf_user/jobs/relay/view-detail?rec_idx={id}"
                );
                self.fetch(&url).await.unwrap_or_default()
            }
            Site::Jobkorea => {
                let url = format!("https://www.jobkorea.co.kr/Recruit/GI_Read_Comt_Ifrm?Gno={id}");
                self.fetch(&url).await.unwrap_or_default()
            }
            _ => String::new(),
        };
        let detail = sites::parse_detail(site, id, &html, &extra)?;
        Ok((detail, tokens(&html) + tokens(&extra)))
    }

    async fn fetch(&self, url: &str) -> Result<String> {
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|error| format!("사이트에 닿지 못했습니다: {}", error.without_url()))?;
        match response.status().as_u16() {
            200 => response
                .text()
                .await
                .map_err(|error| error.without_url().to_string()),
            404 | 410 => Err("내려간 공고이거나 없는 주소입니다".into()),
            403 | 429 => Err("사이트가 자동 접근을 막았습니다. 사이트에서 직접 봐 주세요".into()),
            code => Err(format!("사이트가 오류로 답했습니다({code})")),
        }
    }

    // ---- 브라우저 ----

    fn reader(&self) -> Result<&dyn PageReader> {
        self.reader
            .as_deref()
            .ok_or_else(|| "내장 브라우저가 꺼져 있습니다".into())
    }

    /// 주소를 열고 목록이 그려질 때까지 기다려 읽는다.
    async fn page(&self, reader: &dyn PageReader, url: &str, script: &str) -> Result<Page> {
        reader.open(url).await?;
        let mut last = Page::default();
        let mut failure = None;
        for _ in 0..TRIES {
            tokio::time::sleep(WAIT).await;
            // 다른 주소로 넘어가는 중이면 실행이 끊길 수 있어 다시 해 본다.
            let value = match reader.eval(script).await {
                Ok(value) => value,
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            };
            failure = None;
            let mut page: Page = serde_json::from_value(value)
                .map_err(|error| format!("화면을 읽지 못했습니다: {error}"))?;
            page.url = reader.url().await.unwrap_or_default();
            let done = !page.rows.is_empty() || page.none || page.needs_login() || page.blocked();
            last = page;
            if done {
                break;
            }
        }
        failure.map_or(Ok(last), Err)
    }

    /// 내장 브라우저에 지금 열린 주소. 브라우저가 없으면 `None`.
    pub async fn page_url(&self) -> Option<String> {
        self.reader.as_deref()?.url().await.ok()
    }

    async fn go_back(&self, reader: &dyn PageReader, back: Option<String>) {
        let url = back
            .filter(|url| url.starts_with("http"))
            .unwrap_or_else(|| "about:blank".into());
        if let Err(error) = reader.open(&url).await {
            tracing::debug!(%error, "failed to restore the browser page");
        }
    }

    /// 네 사이트(또는 하나)의 지원 현황을 읽어 기록을 맞춘다.
    pub async fn sync(&self, only: Option<Site>) -> Result<Vec<SiteSync>> {
        let _busy = self
            .busy
            .try_lock()
            .map_err(|_| "이미 사이트를 읽고 있습니다")?;
        let reader = self.reader()?;
        let back = reader.url().await.ok();
        let mut results = Vec::new();
        for site in Site::JOB_SITES {
            if only.is_some_and(|only| only != site) {
                continue;
            }
            let result = match self.sync_site(reader, site).await {
                Ok(result) => result,
                Err(message) => SiteSync::new(site, "error", Some(&message)),
            };
            let failed = result.state != "ok";
            self.store.count_use(site, "sync", false, failed, 0, 0);
            results.push(result);
        }
        self.go_back(reader, back).await;
        if results.iter().any(|result| result.state == "ok") {
            self.store.set_meta("synced_at", &store::now())?;
        }
        let text = serde_json::to_string(&results).map_err(|error| error.to_string())?;
        self.store.set_meta("last_sync", &text)?;
        if let Err(error) = self.store.tidy() {
            tracing::warn!(%error, "failed to fill resume versions after sync");
        }
        Ok(results)
    }

    async fn sync_site(&self, reader: &dyn PageReader, site: Site) -> Result<SiteSync> {
        let mut result = SiteSync::new(site, "ok", None);
        let mut unread = false;
        for list in site.listings() {
            // 원티드는 한 쪽에 열 건씩 보여 준다.
            for number in 1..=APPLIED_PAGES {
                let url = if site == Site::Wanted && number > 1 {
                    format!(
                        "{}?page={number}&offset={}&limit=10",
                        list.url,
                        (number - 1) * 10
                    )
                } else {
                    list.url.to_owned()
                };
                let page = self
                    .page(reader, &url, &sites::applied_script(site, APPLIED_ROWS))
                    .await?;
                if page.blocked() {
                    return Ok(SiteSync::new(
                        site,
                        "blocked",
                        Some("사이트가 자동 접근을 막았습니다. 상태를 직접 적어 주세요"),
                    ));
                }
                // 로그인하지 않으면 로그인 화면이나 첫 화면으로 넘기는 사이트가 있다(잡코리아는 첫 화면).
                if page.needs_login() || !page.stayed_at(list.url) {
                    self.store
                        .set_meta(&format!("unread_{}", site.id()), &page.url)?;
                    return Ok(SiteSync::new(site, "login", Some("로그인이 필요합니다")));
                }
                // 공고 링크만 있고 지원 상태·날짜가 없는 카드는 추천 공고다.
                let rows: Vec<(&Row, Status)> = page
                    .rows
                    .iter()
                    .filter_map(|row| {
                        Some((row, list.status.or_else(|| sites::status(&row.lines))?))
                    })
                    .collect();
                if rows.is_empty() && !page.none && number == 1 {
                    unread = true;
                    // 왜 못 읽었는지 볼 수 있게 화면 글을 이 컴퓨터의 DB에만 남긴다.
                    self.store.set_meta(
                        &format!("unread_{}", site.id()),
                        &format!("{}\n{}\n{:?}", page.url, page.text, page.rows),
                    )?;
                }
                result.found += rows.len();
                for (row, status) in rows {
                    match self.merge(site, row, status, list.draft).await {
                        Ok(Some(Merged::Added(text))) => result.added.push(text),
                        Ok(Some(Merged::Changed(text))) => result.changed.push(text),
                        Ok(None) => {}
                        Err(error) => result.message = Some(error),
                    }
                }
                if site != Site::Wanted || page.rows.len() < 10 {
                    break;
                }
            }
        }
        if unread {
            let part = result.found > 0;
            result.state = if part { "error" } else { "empty" };
            result.message = Some(
                if part {
                    "지원 내역 일부를 읽지 못했습니다"
                } else {
                    "지원 내역을 찾지 못했습니다. 지원한 곳이 있는데 이렇게 나오면 상태를 직접 적어 주세요"
                }
                .into(),
            );
        }
        if let Some(url) = site.resume_url() {
            let page = self.page(reader, url, sites::RESUME_SCRIPT).await?;
            let latest = page
                .rows
                .iter()
                .flat_map(|row| sites::dates(&row.lines.join(" ")))
                .max();
            if let Some(day) = latest.filter(|_| !page.needs_login()) {
                self.store.set_site_resume(site, None, Some(&day))?;
            }
        }
        Ok(result)
    }

    /// 지원 현황 한 건을 기록에 맞춘다.
    async fn merge(
        &self,
        site: Site,
        row: &Row,
        status: Status,
        draft: bool,
    ) -> Result<Option<Merged>> {
        // 작성 중인 지원서의 날짜는 지원일이 아니다.
        let applied_at = sites::dates(&row.lines.join(" "))
            .into_iter()
            .min()
            .filter(|_| !draft);
        let all: Vec<Application> = self.store.applications()?;
        let Some(item) = known(&all, site, row) else {
            let mut new = NewApplication {
                site,
                status: Some(status),
                draft,
                applied_at,
                ..NewApplication::default()
            };
            if let Some(company) = &row.company {
                new.company.clone_from(company);
                new.title.clone_from(&row.title);
                if !row.id.is_empty() {
                    new.external_id = Some(row.id.clone());
                    // 마감된 공고는 원문을 볼 수 없다. 그래도 목록에 적힌 것만으로 남긴다.
                    if let Ok(detail) = self.detail(site, &row.id, false).await {
                        new.size = detail.size;
                        new.deadline = detail.deadline;
                    }
                }
            } else {
                // 처음 보는 공고는 공개 화면에서 회사와 직무를 확인한다.
                let detail = self.detail(site, &row.id, false).await.map_err(|error| {
                    format!("공고 {}의 회사를 확인하지 못했습니다: {error}", row.id)
                })?;
                new.company = detail.company;
                new.external_id = Some(row.id.clone());
                new.title = detail.title;
                new.size = detail.size;
                new.deadline = detail.deadline;
            }
            let company = new.company.clone();
            // 이미 낸 지원이므로 같은 회사가 있어도 사실대로 남긴다.
            self.store.add(new, "sync", true)?;
            return Ok(Some(Merged::Added(company)));
        };
        if item.external_id.is_none() && !row.id.is_empty() {
            self.store.link_posting(item.id, site, &row.id)?;
        }
        // 지원일 없이 "지원함"으로만 적힌 곳이 사이트에는 작성 중이면 아직 내지 않은 것이다.
        let unsent = draft && item.status == Status::Applied && item.applied_at.is_none();
        let change = ApplicationChange {
            status: (unsent || rank(status) > rank(item.status)).then_some(status),
            draft: draft.then_some(true),
            title: row.title.clone().filter(|_| item.title.is_none()),
            applied_at: applied_at.filter(|_| item.applied_at.is_none()),
            ..ApplicationChange::default()
        };
        let text = match (change.status, &change.applied_at) {
            (Some(_), _) if unsent => format!("{} 아직 작성 중(제출 전)", item.company),
            (Some(status), _) => {
                format!(
                    "{} {} → {}",
                    item.company,
                    item.status.label(),
                    status.label()
                )
            }
            (None, Some(day)) => format!("{} 지원일 {day}", item.company),
            (None, None) if change.title.is_some() => format!("{} 직무", item.company),
            (None, None) => return Ok(None),
        };
        self.store.change(item.id, change, "sync")?;
        Ok(Some(Merged::Changed(text)))
    }

    // ---- 지원 화면 ----

    /// 주소를 내장 브라우저에 열어 둔다.
    pub async fn open(&self, url: &str) -> Result<()> {
        let _busy = self.busy.lock().await;
        self.reader()?.open(url).await
    }

    /// 지금 열린 지원 화면의 빈 글 입력란을 이력서 연락처로 채운다. 그 공고 사이트의 화면일 때만 한다.
    pub async fn fill(&self, item: &Application) -> Result<Filled> {
        let _busy = self.busy.lock().await;
        let reader = self.reader()?;
        let target = item.url.as_deref().and_then(domain);
        if target.is_none() || domain(&reader.url().await?) != target {
            return Err(format!(
                "{} 지원 화면이 열려 있지 않습니다. 먼저 공고를 열어 주세요",
                item.company
            ));
        }
        let value = reader.eval(&fill::script(&self.profile(item)?)).await?;
        serde_json::from_value(value).map_err(|error| format!("입력란을 읽지 못했습니다: {error}"))
    }

    fn profile(&self, item: &Application) -> Result<Profile> {
        let resumes = self.store.resumes()?;
        let resume = resumes
            .iter()
            .find(|resume| Some(resume.id) == item.resume)
            .or_else(|| resumes.iter().find(|resume| resume.current))
            .ok_or("이력서를 찾지 못했습니다")?;
        let text = self.store.resume_text(resume.id)?.unwrap_or_default();
        Ok(Profile {
            name: resume::owner(&resume.name).map(str::to_owned),
            phone: resume::phone(&text).map(str::to_owned),
            email: resume::email(&text).map(str::to_owned),
            link: text
                .split_whitespace()
                .find(|word| word.contains(".github.io"))
                .map(|word| format!("https://{}", word.trim_start_matches("https://"))),
        })
    }

    /// 모델에 줄 지금 기준 이력서의 이름과 글. 이름·전화·이메일은 뺀다.
    pub(crate) fn resume_for_model(&self) -> Result<Option<(String, String)>> {
        let resumes = self.store.resumes()?;
        let Some(resume) = resumes.into_iter().find(|resume| resume.current) else {
            return Ok(None);
        };
        let owner = resume::owner(&resume.name);
        let name = owner.map_or(resume.name.as_str(), |owner| {
            resume
                .name
                .trim_start_matches(owner)
                .trim_start_matches('_')
        });
        let text = self.store.resume_text(resume.id)?;
        Ok(text.map(|text| (name.to_owned(), resume::strip_contacts(&text, owner))))
    }
}

enum Merged {
    Added(String),
    Changed(String),
}

/// 사이트에서 읽은 상태는 앞으로만 나아간다. 손으로 적은 면접·탈락을 지원함으로 되돌리지 않는다.
/// 화면의 한 건에 해당하는 기록. 공고 번호가 없으면 회사와 직무로 찾는다.
fn known<'a>(all: &'a [Application], site: Site, row: &Row) -> Option<&'a Application> {
    let mut here = all.iter().filter(|item| item.site == site);
    if let Some(company) = &row.company {
        // 번호를 둘 다 아는데 다르면 같은 회사의 다른 공고다.
        let other = |item: &Application| {
            !row.id.is_empty() && item.external_id.as_ref().is_some_and(|id| *id != row.id)
        };
        let same: Vec<&Application> = here
            .filter(|item| store::same_company(&item.company, company) && !other(item))
            .collect();
        return same
            .iter()
            .find(|item| !row.id.is_empty() && item.external_id.as_deref() == Some(&row.id))
            .or_else(|| {
                same.iter()
                    .find(|item| item.title.is_some() && item.title == row.title)
            })
            .or_else(|| same.iter().find(|item| item.title.is_none()))
            .or_else(|| same.iter().find(|item| item.status == Status::Candidate))
            .copied();
    }
    let keys: Vec<String> = row
        .lines
        .iter()
        .map(|line| store::company_key(line))
        .collect();
    here.clone()
        .find(|item| item.external_id.as_deref() == Some(row.id.as_str()))
        .or_else(|| {
            here.find(|item| {
                item.external_id.is_none() && keys.contains(&store::company_key(&item.company))
            })
        })
}

fn rank(status: Status) -> u8 {
    match status {
        Status::Candidate | Status::Hold => 0,
        Status::Applied => 1,
        Status::Passed => 2,
        Status::Interview => 3,
        Status::Rejected => 4,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::{Value, json};

    use super::*;

    /// 주소마다 정해 둔 화면을 돌려주는 가짜 브라우저.
    struct Fake {
        now: Mutex<String>,
        opened: Mutex<Vec<String>>,
        rows: Value,
    }

    #[async_trait]
    impl PageReader for Fake {
        async fn open(&self, url: &str) -> Result<()> {
            *self.now.lock().unwrap() = if url.contains("saramin") {
                "https://www.saramin.co.kr/zf_user/auth/login".into()
            } else {
                url.into()
            };
            self.opened.lock().unwrap().push(url.into());
            Ok(())
        }

        async fn url(&self) -> Result<String> {
            Ok(self.now.lock().unwrap().clone())
        }

        async fn eval(&self, _: &str) -> Result<Value> {
            let url = self.now.lock().unwrap().clone();
            Ok(if url.contains("wanted") {
                json!({"title": "Just a moment...", "rows": []})
            } else if url.contains("?status=rejected") {
                json!({"rows": [{"id": "", "company": "(주)사아자", "title": "AI 개발자", "lines": ["2026.12.16 접수"]}]})
            } else if url.contains("?status=") {
                json!({"rows": [], "none": true})
            } else if url.contains("/applies") {
                self.rows.clone()
            } else {
                json!({"rows": [{"id": "", "lines": ["최근 수정 2026.12.15"]}], "title": "이력서"})
            })
        }
    }

    fn service(rows: Value) -> (JobService, Arc<Fake>) {
        let fake = Arc::new(Fake {
            now: Mutex::new("https://news.example.com/".into()),
            opened: Mutex::default(),
            rows,
        });
        let store = Arc::new(Store::in_memory().unwrap());
        let reader: Arc<dyn PageReader> = Arc::clone(&fake) as _;
        (JobService::new(store, Some(reader)).unwrap(), fake)
    }

    fn record(company: &str) -> NewApplication {
        NewApplication {
            company: company.into(),
            site: Site::Remember,
            status: Some(Status::Applied),
            ..NewApplication::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn sync_matches_imported_records_and_reports_each_site() {
        let (service, fake) = service(json!({"title": "지원 현황", "rows": [
            {"id": "11", "lines": ["(주)가나다", "풀스택", "지원완료", "2026.12.02"]},
            {"id": "12", "lines": ["라마바", "서류 불합격"]},
            {"id": "99", "lines": ["추천 공고"]},
        ]}));
        let store = service.store();
        let first = store.add(record("가나다"), "import", false).unwrap().id;
        let detail = Detail {
            company: "라마바".into(),
            body: "본문".into(),
            ..Detail::default()
        };
        store.save_detail(Site::Remember, "12", &detail).unwrap();

        let results = service.sync(None).await.unwrap();
        let state = |site| results.iter().find(|result| result.site == site).unwrap();
        assert_eq!(state(Site::Wanted).state, "blocked");
        assert_eq!(state(Site::Saramin).state, "login");
        let remember = state(Site::Remember);
        assert_eq!((remember.state, remember.found), ("ok", 3));
        assert_eq!(remember.changed, ["가나다 지원일 2026-12-02"]);
        assert_eq!(remember.added, ["라마바", "(주)사아자"]);

        let item = store.application(first).unwrap();
        assert_eq!(item.external_id.as_deref(), Some("11"));
        assert_eq!(item.applied_at.as_deref(), Some("2026-12-02"));
        // 보던 화면으로 돌아온다.
        let last = fake.opened.lock().unwrap().last().cloned();
        assert_eq!(last.as_deref(), Some("https://news.example.com/"));
        let view = store.overview().unwrap();
        assert_eq!(view.counts["rejected"], 2);
        let resume = view
            .sites
            .iter()
            .find(|row| row.site == Site::Remember)
            .unwrap();
        assert_eq!(resume.modified_at.as_deref(), Some("2026-12-15"));

        // 다시 맞춰도 달라지는 것이 없고, 손으로 앞서 적은 상태를 되돌리지 않는다.
        let change = ApplicationChange {
            status: Some(Status::Interview),
            ..ApplicationChange::default()
        };
        store.change(first, change, "user").unwrap();
        let again = service.sync(Some(Site::Remember)).await.unwrap();
        assert!(again[0].added.is_empty() && again[0].changed.is_empty());
        assert_eq!(store.application(first).unwrap().status, Status::Interview);
    }

    #[tokio::test]
    async fn rows_without_links_match_by_company_and_drafts_are_not_applications() {
        let (service, _) = service(json!({}));
        let store = service.store();
        let sent = store.add(record("가나다"), "import", false).unwrap().id;
        let unsent = store.add(record("라마바"), "import", false).unwrap().id;
        let row = |company: &str, line: &str| Row {
            company: Some(company.into()),
            title: Some("AI 개발자".into()),
            lines: vec![line.into()],
            ..Row::default()
        };

        let seen = row("(주)가나다코리아", "2026.12.15 접수");
        let merged = service
            .merge(Site::Remember, &seen, Status::Applied, false)
            .await
            .unwrap();
        assert!(matches!(merged, Some(Merged::Changed(_))));
        let item = store.application(sent).unwrap();
        assert_eq!(
            (item.applied_at.as_deref(), item.title.as_deref()),
            (Some("2026-12-15"), Some("AI 개발자"))
        );
        assert!(
            service
                .merge(Site::Remember, &seen, Status::Applied, false)
                .await
                .unwrap()
                .is_none()
        );

        let draft = row("라마바(Ramaba)", "2026. 12. 16");
        service
            .merge(Site::Remember, &draft, Status::Candidate, true)
            .await
            .unwrap();
        let item = store.application(unsent).unwrap();
        assert_eq!(
            (item.status, item.draft, item.applied_at),
            (Status::Candidate, true, None)
        );
        // 잘못 읽었으면 한 번에 되돌린다.
        assert_eq!(store.undo(unsent).unwrap().status, Status::Applied);
    }

    #[test]
    fn landing_elsewhere_means_signed_out() {
        let at = |url: &str| Page {
            url: url.into(),
            ..Page::default()
        };
        let opened = "https://www.jobkorea.co.kr/User/ApplyMng";
        assert!(at("https://www.jobkorea.co.kr/User/ApplyMng/?page=2").stayed_at(opened));
        assert!(!at("https://www.jobkorea.co.kr/").stayed_at(opened));
    }

    #[tokio::test]
    async fn fill_only_runs_on_the_site_of_the_posting() {
        let (service, _) = service(json!({}));
        let new = NewApplication {
            external_id: Some("1".into()),
            ..record("가나다")
        };
        let item = service.store().add(new, "user", false).unwrap();
        let error = service.fill(&item).await.unwrap_err();
        assert!(error.contains("열려 있지"), "{error}");
    }

    /// 실제 사이트의 공개 화면을 읽는다. 해석이 깨졌는지 볼 때만 손으로 돌린다.
    /// `cargo test -p jobs live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "실제 사이트에 접속한다"]
    async fn live_sites_still_parse() {
        let store = Arc::new(Store::in_memory().unwrap());
        let service = JobService::new(store, None).unwrap();
        if let Ok(dir) = std::env::var("LIVE_RESUMES") {
            service.set_resume_dir(&dir).unwrap();
        }
        println!("resumes: {}", service.scan_resumes().await.unwrap());
        if let Some((name, text)) = service.resume_for_model().unwrap() {
            println!(
                "{name}: {}자, 첫 줄 {:?}",
                text.chars().count(),
                text.lines().next()
            );
        }
        for site in [Site::Saramin, Site::Jobkorea] {
            let rows = service.search(site, "풀스택", false, 5).await.unwrap();
            assert!(!rows.is_empty());
            for row in &rows {
                println!("{} {} {}", site.label(), row.id, row.lines.join(" · "));
            }
            let detail = service.detail(site, &rows[0].id, false).await.unwrap();
            println!("{detail:?}\n");
        }
        for (site, id) in [
            (Site::Wanted, "LIVE_WANTED"),
            (Site::Remember, "LIVE_REMEMBER"),
        ] {
            if let Ok(id) = std::env::var(id) {
                println!("{:?}\n", service.detail(site, &id, false).await);
            }
        }
        println!("{:?}", service.store().site_use(1).unwrap());
    }
}
