//! 구직 사이트 네 곳의 주소와 해석. 화면 전체 대신 필요한 값만 꺼낸다.

use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Result, store::Status};

/// 공고 본문에서 남기는 글자 수.
const BODY_CHARS: usize = 2_400;
/// 이보다 짧으면 본문이 그림뿐인 공고로 본다.
const SHORT_BODY: usize = 160;
/// 검색 결과 한 건에 남기는 줄 수와 한 줄의 글자 수.
const ROW_LINES: usize = 9;
const LINE_CHARS: usize = 70;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Site {
    Wanted,
    Remember,
    Saramin,
    Jobkorea,
    /// 회사 자체 채용 사이트 등 그 밖의 곳.
    #[default]
    Direct,
}

/// 검색 결과나 지원 현황의 한 건. `lines`는 화면에 보이는 글을 줄마다 나눈 것이다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// 공고 번호. 공고 링크가 없는 지원 현황에서는 비어 있다.
    pub id: String,
    pub lines: Vec<String>,
    /// 화면에서 자리를 알 수 있을 때만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// 지원 현황의 목록 하나. `status`가 없으면 줄의 글에서 상태를 찾는다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Listing {
    pub url: &'static str,
    pub status: Option<Status>,
    /// 작성만 하고 내지 않은 지원서.
    pub draft: bool,
}

/// 공고 하나에서 남기는 값.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Detail {
    pub company: String,
    pub size: Option<String>,
    pub title: Option<String>,
    pub deadline: Option<String>,
    pub career: Option<String>,
    pub closed: bool,
    pub body: String,
    pub url: String,
}

impl Site {
    pub const JOB_SITES: [Self; 4] = [Self::Wanted, Self::Remember, Self::Saramin, Self::Jobkorea];

    pub fn id(self) -> &'static str {
        match self {
            Self::Wanted => "wanted",
            Self::Remember => "remember",
            Self::Saramin => "saramin",
            Self::Jobkorea => "jobkorea",
            Self::Direct => "direct",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wanted => "원티드",
            Self::Remember => "리멤버",
            Self::Saramin => "사람인",
            Self::Jobkorea => "잡코리아",
            Self::Direct => "자사 사이트",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::JOB_SITES
            .into_iter()
            .chain([Self::Direct])
            .find(|site| site.id() == text || site.label() == text)
    }

    pub fn posting_url(self, id: &str) -> Option<String> {
        Some(match self {
            Self::Wanted => format!("https://www.wanted.co.kr/wd/{id}"),
            Self::Remember => format!("https://career.rememberapp.co.kr/job/posting/{id}"),
            Self::Saramin => format!("https://www.saramin.co.kr/zf_user/jobs/relay/view?rec_idx={id}"),
            Self::Jobkorea => format!("https://www.jobkorea.co.kr/Recruit/GI_Read/{id}"),
            Self::Direct => return None,
        })
    }

    /// 공고 주소에서 사이트와 번호를 찾는다.
    pub fn from_url(url: &str) -> Option<(Self, String)> {
        Self::JOB_SITES.into_iter().find_map(|site| {
            if !url.contains(site.host()) {
                return None;
            }
            let id = Regex::new(site.id_pattern()).ok()?.captures(url)?.get(1)?;
            Some((site, id.as_str().to_owned()))
        })
    }

    fn host(self) -> &'static str {
        match self {
            Self::Wanted => "wanted.co.kr",
            Self::Remember => "rememberapp.co.kr",
            Self::Saramin => "saramin.co.kr",
            Self::Jobkorea => "jobkorea.co.kr",
            Self::Direct => "",
        }
    }

    /// 공고 번호를 찾는 식. 화면 안 스크립트(JS)와 Rust가 같이 쓴다.
    pub(crate) fn id_pattern(self) -> &'static str {
        match self {
            Self::Wanted => r"/wd/(\d+)",
            Self::Remember => r"/job/postings?/(\d+)",
            Self::Saramin => r"rec_idx=(\d+)",
            Self::Jobkorea => r"(?:GI_Read/|GI_No=|Gno=)(\d+)",
            Self::Direct => r"$^",
        }
    }

    /// 검색 화면을 서버가 바로 읽을 수 있는지. 아니면 내장 브라우저로 연다.
    pub(crate) fn plain_search(self) -> bool {
        matches!(self, Self::Saramin | Self::Jobkorea)
    }

    pub(crate) fn search_url(self, query: &str, large: bool) -> Result<String> {
        let build = |base: &str, pairs: &[(&str, &str)]| {
            reqwest::Url::parse_with_params(base, pairs)
                .map(String::from)
                .map_err(|error| error.to_string())
        };
        match self {
            Self::Wanted => build(
                "https://www.wanted.co.kr/search",
                &[("query", query), ("tab", "position")],
            ),
            Self::Remember => {
                // 풀스택은 검색어보다 직무 갈래가 정확하다.
                let compact: String = query.to_lowercase().split_whitespace().collect();
                let search = if matches!(compact.as_str(), "풀스택" | "fullstack" | "full-stack") {
                    serde_json::json!({"jobCategoryNames": [{"level1": "SW개발", "level2": "풀스택"}]})
                } else {
                    serde_json::json!({"keywords": [query]})
                };
                build(
                    "https://career.rememberapp.co.kr/job/postings",
                    &[("search", &search.to_string())],
                )
            }
            Self::Saramin => build(
                "https://www.saramin.co.kr/zf_user/search/recruit",
                &[("searchword", query)],
            ),
            Self::Jobkorea => {
                let mut pairs = vec![("stext", query)];
                if large {
                    pairs.push(("cotype", "1,2"));
                }
                build("https://www.jobkorea.co.kr/Search/", &pairs)
            }
            Self::Direct => Err("자사 사이트는 검색할 수 없습니다".into()),
        }
    }

    /// 로그인한 사람의 지원 현황 화면.
    pub fn applied_url(self) -> Option<&'static str> {
        Some(match self {
            Self::Wanted => "https://www.wanted.co.kr/status/applications/applied",
            Self::Remember => "https://profile.rememberapp.co.kr/applies",
            Self::Saramin => "https://www.saramin.co.kr/zf_user/persons/apply-status-list",
            Self::Jobkorea => "https://www.jobkorea.co.kr/User/ApplyMng",
            Self::Direct => return None,
        })
    }

    /// 지원 현황을 이루는 목록들. 첫 목록은 `applied_url`이다.
    pub(crate) fn listings(self) -> Vec<Listing> {
        let list = |url, status, draft| Listing { url, status, draft };
        match self {
            Self::Wanted => vec![
                list("https://www.wanted.co.kr/status/applications/applied", None, false),
                list("https://www.wanted.co.kr/status/applications/outlink-applied", Some(Status::Applied), false),
                list("https://www.wanted.co.kr/status/applications/write", Some(Status::Candidate), true),
            ],
            // 상태별 목록의 줄에는 어디서든 "접수"라고 적혀 있다.
            Self::Remember => vec![
                list("https://profile.rememberapp.co.kr/applies", None, false),
                list("https://profile.rememberapp.co.kr/applies?status=resume_accepted", Some(Status::Passed), false),
                list("https://profile.rememberapp.co.kr/applies?status=final_accepted", Some(Status::Interview), false),
                list("https://profile.rememberapp.co.kr/applies?status=rejected", Some(Status::Rejected), false),
            ],
            _ => self.applied_url().map(|url| list(url, None, false)).into_iter().collect(),
        }
    }

    /// 로그인한 사람의 이력서 관리 화면.
    pub fn resume_url(self) -> Option<&'static str> {
        Some(match self {
            Self::Wanted => "https://www.wanted.co.kr/cv/list",
            Self::Remember => "https://profile.rememberapp.co.kr/home",
            Self::Saramin => "https://www.saramin.co.kr/zf_user/resume/resume-manage",
            Self::Jobkorea => "https://www.jobkorea.co.kr/User/ResumeMng",
            Self::Direct => return None,
        })
    }
}

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static regex")
}

static HIDDEN: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?is)<script\b.*?</script>|<style\b.*?</style>|<!--.*?-->"));
static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)<[^>]+(?:>|$)"));
static NEXT_DATA: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?s)id="__NEXT_DATA__"[^>]*>(.*?)</script>"#));
static LD_JSON: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?s)ld\+json"[^>]*>(.*?)</script>"#));
static META: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"<meta name="description" content="([^"]*)""#));
static SARAMIN_CARD: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"<div\s+class="item_recruit"\s+value="(\d+)""#));
static JOBKOREA_CARD: LazyLock<Regex> = LazyLock::new(|| regex(r#"data-sentry-component="CardJob""#));
static DATE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:20)?(\d{2})\s*[.\-/년]\s*(\d{1,2})\s*[.\-/월]\s*(\d{1,2})"));

fn unescape(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        // 원티드 글에 섞여 있는 너비 없는 빈칸.
        .replace('\u{200b}', "")
}

/// 태그를 줄바꿈으로 바꾸고 빈 줄을 뺀다.
fn lines(html: &str) -> Vec<String> {
    let text = HIDDEN.replace_all(html, "\n");
    unescape(&TAG.replace_all(&text, "\n"))
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect()
}

fn clip(text: &str, limit: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// 목록 한 건에 쓸모없는 버튼 글을 빼고 줄 수·길이를 줄인다.
pub(crate) fn tidy(raw: Vec<String>) -> Vec<String> {
    const NOISE: [&str; 9] = [
        "스크랩",
        "입사지원",
        "즉시 지원",
        "홈페이지 지원",
        "외",
        ",",
        "북마크",
        "관심기업",
        "합격보상금",
    ];
    let mut kept: Vec<String> = Vec::new();
    for line in raw {
        let line = clip(&line.split_whitespace().collect::<Vec<_>>().join(" "), LINE_CHARS);
        if line.is_empty() || NOISE.contains(&line.as_str()) || kept.contains(&line) {
            continue;
        }
        kept.push(line);
        if kept.len() == ROW_LINES {
            break;
        }
    }
    kept
}

/// 사람인·잡코리아 검색 화면.
pub(crate) fn parse_search(site: Site, html: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut push = |id: String, raw: Vec<String>| {
        if !rows.iter().any(|row| row.id == id) {
            rows.push(Row { id, lines: tidy(raw), ..Row::default() });
        }
    };
    match site {
        Site::Saramin => {
            let cards: Vec<_> = SARAMIN_CARD.captures_iter(html).collect();
            for (index, card) in cards.iter().enumerate() {
                let (Some(whole), Some(id)) = (card.get(0), card.get(1)) else { continue };
                let end = cards
                    .get(index + 1)
                    .and_then(|next| next.get(0))
                    .map_or(html.len(), |next| next.start());
                let part = &html[whole.start()..end];
                // 제목·날짜·조건·회사만. 배지·갈래·추천 문구는 버린다.
                let mut raw = Vec::new();
                for (from, to) in [
                    (r#"class="job_tit""#, "</h2>"),
                    (r#"class="corp_name""#, "</strong>"),
                    (r#"class="date""#, "</span>"),
                    (r#"class="job_condition""#, "</div>"),
                ] {
                    if let Some(piece) = between(part, from, to) {
                        let separator = if from.contains("condition") { " · " } else { " " };
                        raw.push(lines(&format!("<a {piece}")).join(separator));
                    }
                }
                push(id.as_str().to_owned(), raw);
            }
        }
        Site::Jobkorea => {
            let Ok(pattern) = Regex::new(site.id_pattern()) else { return rows };
            for part in JOBKOREA_CARD.split(html).skip(1) {
                let Some(id) = pattern.captures(part).and_then(|found| found.get(1)) else { continue };
                push(id.as_str().to_owned(), lines(&format!("<a {part}")));
            }
        }
        _ => {}
    }
    rows
}

fn between<'a>(text: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let start = text.find(from)?;
    let rest = &text[start..];
    Some(&rest[..rest.find(to)?])
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(unescape)
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn day(value: &Value) -> Option<String> {
    value.as_str()?.get(..10).map(str::to_owned)
}

fn years(from: &Value, to: &Value) -> Option<String> {
    match (from.as_i64(), to.as_i64()) {
        (Some(0), None) => Some("경력 무관".into()),
        (Some(from), None) => Some(format!("{from}년 이상")),
        // 원티드는 위 끝이 없으면 100년으로 적는다.
        (Some(from), Some(to)) if to >= 50 => Some(format!("{from}년 이상")),
        (Some(from), Some(to)) => Some(format!("{from}~{to}년")),
        _ => None,
    }
}

/// 본문 조각을 제목과 함께 잇는다. 길면 조각마다 고르게 줄인다.
fn body(sections: &[(&str, Option<String>)]) -> String {
    let filled: Vec<_> = sections
        .iter()
        .filter_map(|(name, text)| text.as_deref().map(|text| (name, text)))
        .collect();
    let each = BODY_CHARS / filled.len().max(1);
    filled
        .iter()
        .map(|(name, text)| {
            let compact: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
            format!("[{name}]\n{}", clip(&compact.join("\n"), each))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn next_data(html: &str) -> Result<Value> {
    let found = NEXT_DATA
        .captures(html)
        .and_then(|found| found.get(1))
        .ok_or("공고 자료를 찾지 못했습니다")?;
    serde_json::from_str(found.as_str()).map_err(|error| format!("공고 자료를 읽지 못했습니다: {error}"))
}

/// 공고 화면을 읽는다. `extra`는 본문이 다른 주소에 있는 사이트(사람인·잡코리아)의 본문 화면이다.
pub(crate) fn parse_detail(site: Site, id: &str, html: &str, extra: &str) -> Result<Detail> {
    let url = site.posting_url(id).unwrap_or_default();
    let detail = match site {
        Site::Wanted => {
            let data = next_data(html)?;
            let post = &data["props"]["pageProps"]["initialData"];
            Detail {
                company: text(&post["company"]["company_name"]).unwrap_or_default(),
                size: None,
                title: text(&post["position"]),
                deadline: day(&post["due_time"]),
                career: years(&post["career"]["annual_from"], &post["career"]["annual_to"]),
                closed: post["status"].as_str() == Some("close"),
                body: body(&[
                    ("업무", text(&post["main_tasks"])),
                    ("자격", text(&post["requirements"])),
                    ("우대", text(&post["preferred_points"])),
                ]),
                url,
            }
        }
        Site::Remember => {
            let data = next_data(html)?;
            let post = data["props"]["pageProps"]["dehydratedState"]["queries"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|query| query["queryKey"].to_string().contains(&format!("/job_postings/{id}")))
                .map(|query| &query["state"]["data"]["data"])
                .ok_or("공고 자료를 찾지 못했습니다")?;
            let size = post["chips"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|chip| text(&chip["value"]))
                .find(|value| value.ends_with('명'));
            Detail {
                company: text(&post["organization"]["name"]).unwrap_or_default(),
                size,
                title: text(&post["title"]),
                deadline: day(&post["endsAt"]),
                career: years(&post["minExperience"], &post["maxExperience"]),
                closed: post["status"].as_str() == Some("closed"),
                body: body(&[
                    ("업무", text(&post["jobDescription"])),
                    ("자격", text(&post["qualifications"])),
                    ("우대", text(&post["preferredQualifications"])),
                ]),
                url,
            }
        }
        Site::Saramin => {
            let meta = META
                .captures(html)
                .and_then(|found| found.get(1))
                .map(|found| unescape(found.as_str()))
                .ok_or("공고 자료를 찾지 못했습니다")?;
            let (company, rest) = meta.split_once(", ").ok_or("공고 자료를 읽지 못했습니다")?;
            let title = rest.split(", 경력:").next().unwrap_or(rest);
            let field = |name: &str| {
                let after = rest.split_once(name)?.1;
                Some(after.split(',').next().unwrap_or(after).trim().to_owned())
            };
            Detail {
                company: company.to_owned(),
                size: None,
                title: Some(title.to_owned()),
                // 상시 채용이면 날짜가 아닌 글이 온다.
                deadline: field("마감일:").filter(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()),
                career: field("경력:"),
                closed: html.contains("마감된 공고") || html.contains("접수가 마감"),
                body: body(&[("본문", Some(lines(extra).join("\n")).filter(|text| !text.is_empty()))]),
                url,
            }
        }
        Site::Jobkorea => {
            let post = LD_JSON
                .captures_iter(html)
                .filter_map(|found| serde_json::from_str::<Value>(found.get(1)?.as_str()).ok())
                .find(|value| value["@type"] == "JobPosting")
                .ok_or("공고 자료를 찾지 못했습니다(마감된 공고일 수 있습니다)")?;
            let size = html
                .find("사원수")
                .and_then(|start| {
                    let end = (start + 3_000).min(html.len());
                    lines(html.get(start..end).unwrap_or_default()).get(1).cloned()
                })
                .filter(|value| value.contains('명'));
            Detail {
                company: text(&post["hiringOrganization"]["name"]).unwrap_or_default(),
                size,
                title: text(&post["title"]),
                deadline: day(&post["validThrough"]),
                career: text(&post["experienceRequirements"]),
                closed: false,
                body: body(&[("본문", Some(lines(extra).join("\n")).filter(|text| !text.is_empty()))]),
                url,
            }
        }
        Site::Direct => return Err("자사 사이트 공고는 읽을 수 없습니다".into()),
    };
    if detail.company.is_empty() {
        return Err("공고에서 회사 이름을 찾지 못했습니다".into());
    }
    Ok(Detail {
        body: if detail.body.chars().count() < SHORT_BODY {
            format!("{}\n(본문이 그림이거나 비어 있어 글로 읽을 수 없음)", detail.body).trim().to_owned()
        } else {
            detail.body
        },
        ..detail
    })
}

/// 줄에서 찾은 날짜(`YYYY-MM-DD`).
pub(crate) fn dates(text: &str) -> Vec<String> {
    DATE.captures_iter(text)
        .filter_map(|found| {
            let part = |index: usize| found.get(index)?.as_str().parse::<u32>().ok();
            let year = i32::try_from(part(1)?).ok()? + 2000;
            NaiveDate::from_ymd_opt(year, part(2)?, part(3)?)
        })
        .map(|day| day.format("%Y-%m-%d").to_string())
        .collect()
}

/// 지원 현황 한 건의 글에서 상태를 찾는다. 모르는 말이면 `None`.
pub(crate) fn status(lines: &[String]) -> Option<Status> {
    let text: String = lines.join(" ").split_whitespace().collect();
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if has(&["불합격", "탈락", "미선정", "불채용"]) {
        Some(Status::Rejected)
    } else if has(&["면접제안", "면접예정", "면접진행", "면접합격", "면접전형"]) {
        Some(Status::Interview)
    } else if has(&["서류통과", "서류합격", "서류전형합격"]) {
        Some(Status::Passed)
    } else if has(&["지원완료", "접수", "열람", "지원일", "검토중", "서류전형", "지원함"]) {
        Some(Status::Applied)
    } else {
        None
    }
}

/// 지원 현황을 읽는 스크립트. 사이트마다 회사·직무·상태가 놓인 자리를 보고 읽는다(원티드·리멤버는 공고 링크도 없다).
pub(crate) fn applied_script(site: Site, limit: usize) -> String {
    let pick = match site {
        Site::Wanted => {
            r#"[...document.querySelectorAll('li[class*="List_table_tr"]')].map((el) => {
    const at = (name) => el.querySelector(`[class*="List_table_td_${name}"]`)?.innerText ?? '';
    const id = el.querySelector('a[href*="/wd/"]')?.getAttribute('href').match(/\/wd\/(\d+)/)?.[1] ?? '';
    return { id, company: at('company_name'), title: at('position'), lines: [at('create_time'), at('status')] };
  })"#
        }
        Site::Remember => {
            r#"[...document.querySelectorAll('article')].filter((el) => el.querySelector('h4')).map((el) => {
    const title = el.querySelector('h4').innerText, company = el.querySelector('p')?.innerText ?? '';
    return { company, title, lines: el.innerText.split('\n').filter((t) => ![title, company, '자세히 보기'].includes(t.trim())) };
  })"#
        }
        Site::Saramin => {
            r#"[...document.querySelectorAll('._apply_list[data-rec_idx]')].map((el) => {
    const at = (name) => el.querySelector(name)?.innerText ?? '', { rec_idx, company_nm, recruittitle } = el.dataset;
    return { id: rec_idx, company: company_nm ?? '', title: recruittitle ?? '', lines: [at('.col_date'), ...at('.status').split('\n')].filter((t) => !/분석|통계/.test(t)) };
  })"#
        }
        Site::Jobkorea => {
            r#"[...document.querySelectorAll('tr')].filter((el) => el.querySelector('.apply-status')).map((el) => {
    const at = (name) => el.querySelector(name)?.innerText ?? '';
    const id = el.querySelector('a[href*="GI_Read/"]')?.getAttribute('href').match(/GI_Read\/(\d+)/)?.[1] ?? '';
    const title = at('.description').trim().replace(/\s*\((마감|상시채용|~[\d/.]+)\)$/, '');
    return { id, company: at('.company'), title, lines: [at('.apply-status'), at('.apply-progress'), at('.reading')] };
  })"#
        }
        Site::Direct => return rows_script(site, limit),
    };
    format!(
        r#"(() => {{
  const clean = (t) => t.replace(/\s+/g, ' ').trim().slice(0, 100);
  const rows = {pick}
    .map((row) => ({{ id: row.id ?? '', company: clean(row.company), title: clean(row.title), lines: row.lines.map(clean).filter(Boolean).slice(0, 8) }}))
    .filter((row) => row.company).slice(0, {limit});
  const text = document.body ? document.body.innerText : '';
  return {{
    rows,
    title: document.title.slice(0, 120),
    login: [...document.querySelectorAll('input[type=password]')].some((el) => el.getClientRects().length > 0),
    none: !rows.length && /(공고|결과|내역)[이가] 없습니다/.test(text),
    size: text.length,
    text: rows.length ? '' : text.replace(/\s*\n\s*/g, '\n').slice(0, 8000),
  }};
}})()"#
    )
}

/// 화면에서 공고 번호가 든 요소를 찾아 그 카드의 글만 꺼내는 스크립트.
/// 카드는 다른 공고가 섞이기 직전의 가장 큰 요소다.
pub(crate) fn rows_script(site: Site, limit: usize) -> String {
    let pattern = Value::from(site.id_pattern());
    format!(
        r#"(() => {{
  const re = new RegExp({pattern}), all = new RegExp({pattern}, 'g');
  const seen = new Map();
  let total = 0;
  for (const el of document.querySelectorAll('a[href],[onclick],[data-href]')) {{
    const mark = [el.getAttribute('href'), el.getAttribute('onclick'), el.getAttribute('data-href')].join(' ');
    const hit = mark.match(re);
    if (!hit || seen.has(hit[1])) continue;
    let box = el;
    while (box.parentElement && !['BODY', 'MAIN', 'UL', 'OL', 'TBODY', 'TABLE'].includes(box.parentElement.tagName)) {{
      const up = box.parentElement;
      const ids = new Set([...up.innerHTML.matchAll(all)].map((m) => m[1]));
      if (ids.size > 1 || up.innerText.length > 700) break;
      box = up;
      if (['LI', 'TR', 'ARTICLE'].includes(box.tagName)) break;
    }}
    const lines = box.innerText.split('\n').map((t) => t.trim().slice(0, 100)).filter(Boolean).slice(0, 16);
    if (lines.length) seen.set(hit[1], lines);
    total += lines.join().length;
    // 브라우저가 한 번에 돌려주는 글은 2만 자까지다.
    if (seen.size >= {limit} || total > 14000) break;
  }}
  return {{
    rows: [...seen].map(([id, lines]) => ({{ id, lines }})),
    title: document.title.slice(0, 120),
    login: [...document.querySelectorAll('input[type=password]')].some((el) => el.getClientRects().length > 0),
    size: document.body ? document.body.innerText.length : 0,
    text: seen.size ? '' : (document.body ? document.body.innerText : '').replace(/\s*\n\s*/g, '\n').slice(0, 8000),
  }};
}})()"#
    )
}

/// 이력서 관리 화면에서 수정일이 적힌 줄만 꺼내는 스크립트.
pub(crate) const RESUME_SCRIPT: &str = r#"(() => ({
  rows: document.body.innerText.split('\n').map((t) => t.trim())
    .filter((t) => t.length < 120 && /\d{2,4}\s*[.\-\/년]\s*\d{1,2}\s*[.\-\/월]\s*\d{1,2}/.test(t) && /수정|업데이트|작성|저장|등록/.test(t))
    .slice(0, 20).map((t) => ({ id: '', lines: [t] })),
  title: document.title.slice(0, 120),
  login: [...document.querySelectorAll('input[type=password]')].some((el) => el.getClientRects().length > 0),
  size: document.body.innerText.length,
}))()"#;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_posting_in_an_address() {
        for (url, site, id) in [
            ("https://www.wanted.co.kr/wd/123?x=1", Site::Wanted, "123"),
            ("https://career.rememberapp.co.kr/job/posting/344925", Site::Remember, "344925"),
            ("https://www.saramin.co.kr/zf_user/jobs/relay/view?a=b&rec_idx=55", Site::Saramin, "55"),
            ("https://www.jobkorea.co.kr/Recruit/GI_Read/50455628?Oem=C1", Site::Jobkorea, "50455628"),
        ] {
            assert_eq!(Site::from_url(url), Some((site, id.to_owned())));
            assert_eq!(Site::from_url(&site.posting_url(id).unwrap()), Some((site, id.to_owned())));
        }
        assert_eq!(Site::from_url("https://example.com/wd/123"), None);
    }

    #[test]
    fn search_addresses_carry_the_filters() {
        let url = Site::Remember.search_url("풀스택", false).unwrap();
        assert!(url.contains("jobCategoryNames"), "{url}");
        assert!(Site::Jobkorea.search_url("AI 백엔드", true).unwrap().contains("cotype=1%2C2"));
        assert!(Site::Direct.search_url("x", false).is_err());
    }

    #[test]
    fn saramin_search_keeps_four_lines() {
        let card = |id: &str| {
            format!(
                r#"<div class="item_recruit" value="{id}" data-x="y"><div class="area_badge">합격 시 50만원</div>
                <h2 class="job_tit"><a title="t" href="/v?rec_idx={id}"><span>시스템 <b>풀스택</b> 개발자</span></a></h2>
                <div class="job_date"><span class="date">~ 12/19(토)</span><button>입사지원</button></div>
                <div class="job_condition"><span><a>경기</a></span> <span>경력3년↑</span></div>
                <div class="area_corp"><strong class="corp_name"><a href="/c">(주)가나다</a></strong></div></div>"#
            )
        };
        let rows = parse_search(Site::Saramin, &format!("<body>{}{}</body>", card("1"), card("2")));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "1");
        assert_eq!(rows[0].lines, ["시스템 풀스택 개발자", "(주)가나다", "~ 12/19(토)", "경기 · 경력3년↑"]);
    }

    #[test]
    fn jobkorea_search_drops_buttons() {
        let html = r#"<div data-sentry-component="CardJob" x="1"><a href="/Recruit/GI_Read/77?a=b"><img alt="로고"/></a>
            <button><span>스크랩</span></button><a href="/Recruit/GI_Read/77"><span>풀스택 엔지니어</span></a>
            <span>㈜가나다</span><button>즉시 지원</button><span>경력3년↑</span></div>"#;
        let rows = parse_search(Site::Jobkorea, html);
        assert_eq!(rows, [Row { id: "77".into(), lines: vec!["풀스택 엔지니어".into(), "㈜가나다".into(), "경력3년↑".into()], ..Row::default() }]);
    }

    #[test]
    fn reads_each_site_detail() {
        let long = "서비스의 서버와 화면을 만들고 운영합니다. ".repeat(8);
        let wanted = serde_json::json!({"props": {"pageProps": {"initialData": {
            "position": "풀스택\u{200b}", "company": {"company_name": "가나다"}, "main_tasks": long, "requirements": "3년",
            "career": {"annual_from": 3, "annual_to": 100}, "due_time": null, "status": "active"}}}});
        let page = |value: &Value| format!(r#"<script id="__NEXT_DATA__" type="application/json">{value}</script>"#);
        let detail = parse_detail(Site::Wanted, "1", &page(&wanted), "").unwrap();
        assert_eq!((detail.title.as_deref(), detail.career.as_deref()), (Some("풀스택"), Some("3년 이상")));
        assert!(detail.body.starts_with("[업무]") && !detail.closed);

        let remember = serde_json::json!({"props": {"pageProps": {"dehydratedState": {"queries": [
            {"queryKey": ["/job_postings/9"], "state": {"data": {"data": {"title": "AX", "organization": {"name": "(주)라마바"},
            "endsAt": "2026-10-25T23:59:59.000+09:00", "status": "closed", "jobDescription": long, "minExperience": 3,
            "chips": [{"value": "301-1,000명"}]}}}}]}}}});
        let detail = parse_detail(Site::Remember, "9", &page(&remember), "").unwrap();
        assert_eq!((detail.deadline.as_deref(), detail.size.as_deref(), detail.closed), (Some("2026-10-25"), Some("301-1,000명"), true));

        let saramin = r#"<meta name="description" content="(주)사아자, 시스템, 풀스택 개발자, 경력:경력 3년 이상, 학력:무관, 마감일:2026-12-19, 홈페이지:x">"#;
        let detail = parse_detail(Site::Saramin, "2", saramin, &format!("<p>{long}</p>")).unwrap();
        assert_eq!((detail.company.as_str(), detail.title.as_deref()), ("(주)사아자", Some("시스템, 풀스택 개발자")));
        assert_eq!(detail.deadline.as_deref(), Some("2026-12-19"));

        let jobkorea = r#"<script type="application/ld+json">{"@type":"JobPosting","title":"풀스택","validThrough":"2026-12-30T23:59",
            "hiringOrganization":{"name":"㈜차카타"}}</script><span>사원수</span><b>50명 이하</b>"#;
        let detail = parse_detail(Site::Jobkorea, "3", jobkorea, "<img src='a.png'>").unwrap();
        assert_eq!((detail.deadline.as_deref(), detail.size.as_deref()), (Some("2026-12-30"), Some("50명 이하")));
        assert!(detail.body.contains("그림"));
        assert!(parse_detail(Site::Jobkorea, "3", "<html></html>", "").is_err());
    }

    #[test]
    fn reads_status_words_and_dates() {
        let status = |text: &str| status(&[text.to_owned()]);
        assert_eq!(status("지원완료 2026.12.04"), Some(Status::Applied));
        assert_eq!(status("서류 합격"), Some(Status::Passed));
        assert_eq!(status("서류전형 불합격"), Some(Status::Rejected));
        assert_eq!(status("면접 예정"), Some(Status::Interview));
        assert_eq!(status("가나다 풀스택"), None);
        assert_eq!(dates("26.12.04 지원 · 2026년 12월 9일"), ["2026-12-04", "2026-12-09"]);
        assert!(dates("경력 3~5년").is_empty());
    }
}
