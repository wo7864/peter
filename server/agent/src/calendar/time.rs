//! 일정 시각 해석과 변환. 시각 일정은 RFC 3339 + IANA 시간대, 종일 일정은 날짜만 다룬다.

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

use domain::calendar::{Event, INSTANCE_SEPARATOR};

pub const DATE_FORMAT: &str = "%Y-%m-%d";
const MINUTE_MS: i64 = 60_000;

/// 일정의 한 끝. 종일 일정은 날짜, 시각 일정은 시간대 안의 시각.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Date(NaiveDate),
    At(DateTime<Tz>),
}

impl Moment {
    /// Unix 밀리초. 종일 일정은 `zone`의 그날 0시다.
    pub fn millis(self, zone: Tz) -> i64 {
        match self {
            Self::Date(date) => date_start_ms(date, zone),
            Self::At(at) => at.timestamp_millis(),
        }
    }

    /// 저장 형식: 날짜는 `YYYY-MM-DD`, 시각은 그 시간대 오프셋의 RFC 3339.
    pub fn to_stored(self) -> String {
        match self {
            Self::Date(date) => date.format(DATE_FORMAT).to_string(),
            Self::At(at) => at.fixed_offset().to_rfc3339(),
        }
    }

    /// 반복 회차를 가리키는 원래 시작 형식(UTC 또는 날짜).
    pub fn original_key(self) -> String {
        match self {
            Self::Date(date) => date.format(DATE_FORMAT).to_string(),
            Self::At(at) => at
                .with_timezone(&Utc)
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string(),
        }
    }

    pub fn date(self) -> NaiveDate {
        match self {
            Self::Date(date) => date,
            Self::At(at) => at.date_naive(),
        }
    }
}

pub fn parse_zone(name: &str) -> Result<Tz, String> {
    name.parse::<Tz>()
        .map_err(|_| format!("unknown time zone `{name}`; use an IANA name such as Asia/Seoul"))
}

/// 시간대가 붙은 ISO 8601 시각만 받는다.
pub fn parse_date_time(text: &str) -> Result<DateTime<FixedOffset>, String> {
    let text = text.trim();
    DateTime::parse_from_rfc3339(text).map_err(|_| {
        if NaiveDate::parse_from_str(text, DATE_FORMAT).is_ok() {
            format!("`{text}` is a date; timed events need a time with a UTC offset such as 2026-12-03T15:00:00+09:00 (or set all_day)")
        } else {
            format!("`{text}` is not an ISO 8601 time with a UTC offset; use e.g. 2026-12-03T15:00:00+09:00")
        }
    })
}

pub fn parse_date(text: &str) -> Result<NaiveDate, String> {
    let text = text.trim();
    NaiveDate::parse_from_str(text, DATE_FORMAT)
        .map_err(|_| format!("`{text}` is not a date; all-day events take YYYY-MM-DD"))
}

/// 저장된 값(`start`·`end`)을 읽는다.
pub fn parse_stored(text: &str, all_day: bool, zone: Tz) -> Result<Moment, String> {
    if all_day {
        parse_date(text).map(Moment::Date)
    } else {
        parse_date_time(text).map(|at| Moment::At(at.with_timezone(&zone)))
    }
}

/// 일정의 시간대. 알 수 없으면 `fallback`.
pub fn event_zone(event: &Event, fallback: Tz) -> Tz {
    event.time_zone.parse().unwrap_or(fallback)
}

pub fn event_start(event: &Event, fallback: Tz) -> Result<Moment, String> {
    parse_stored(&event.start, event.all_day, event_zone(event, fallback))
}

pub fn event_end(event: &Event, fallback: Tz) -> Result<Moment, String> {
    parse_stored(&event.end, event.all_day, event_zone(event, fallback))
}

/// `zone`에서 그날 0시(Unix 밀리초). 0시가 없는 날(서머타임)은 그 뒤 첫 시각.
pub fn date_start_ms(date: NaiveDate, zone: Tz) -> i64 {
    let midnight = date.and_time(NaiveTime::MIN);
    zone.from_local_datetime(&midnight)
        .earliest()
        .or_else(|| {
            zone.from_local_datetime(&(midnight + Duration::hours(1)))
                .earliest()
        })
        .map_or_else(
            || midnight.and_utc().timestamp_millis(),
            |at| at.timestamp_millis(),
        )
}

/// 일정 길이. 종일 일정은 일 단위, 시각 일정은 밀리초 단위로 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length {
    Days(i64),
    Millis(i64),
}

pub fn length(start: Moment, end: Moment) -> Length {
    match (start, end) {
        (Moment::Date(start), Moment::Date(end)) => Length::Days((end - start).num_days()),
        (start, end) => Length::Millis(end.millis(chrono_tz::UTC) - start.millis(chrono_tz::UTC)),
    }
}

pub fn add_length(start: Moment, length: Length) -> Moment {
    match (start, length) {
        (Moment::Date(date), Length::Days(days)) => Moment::Date(date + Duration::days(days)),
        (Moment::Date(date), Length::Millis(millis)) => {
            Moment::Date(date + Duration::days(millis / (24 * 60 * MINUTE_MS)))
        }
        (Moment::At(at), Length::Millis(millis)) => Moment::At(at + Duration::milliseconds(millis)),
        (Moment::At(at), Length::Days(days)) => Moment::At(at + Duration::days(days)),
    }
}

/// `<원본 id>@<회차 원래 시작>`.
pub fn instance_id(master: &str, original_key: &str) -> String {
    format!("{master}{INSTANCE_SEPARATOR}{original_key}")
}

/// 회차 ID를 원본 ID와 원래 시작으로 나눈다. 회차 ID가 아니면 `None`.
pub fn split_instance_id(id: &str) -> Option<(&str, &str)> {
    id.split_once(INSTANCE_SEPARATOR)
}

/// 원래 시작 형식을 시각으로 읽는다.
pub fn parse_original_key(key: &str, all_day: bool, zone: Tz) -> Result<Moment, String> {
    if all_day {
        parse_date(key).map(Moment::Date)
    } else {
        parse_date_time(key).map(|at| Moment::At(at.with_timezone(&zone)))
    }
}

/// 조회 기간의 한 끝. 날짜(`YYYY-MM-DD`), RFC 3339 시각, Unix 밀리초를 받는다.
/// `end_of_day`면 날짜를 그날 끝(다음 날 0시)으로 읽는다.
pub fn parse_bound(text: &str, zone: Tz, end_of_day: bool) -> Result<i64, String> {
    let text = text.trim();
    if let Ok(millis) = text.parse::<i64>() {
        return Ok(millis);
    }
    if let Ok(date) = NaiveDate::parse_from_str(text, DATE_FORMAT) {
        let date = if end_of_day {
            date.succ_opt().unwrap_or(date)
        } else {
            date
        };
        return Ok(date_start_ms(date, zone));
    }
    DateTime::parse_from_rfc3339(text)
        .map(|at| at.timestamp_millis())
        .map_err(|_| {
            format!("`{text}` is not a date (YYYY-MM-DD) or an ISO 8601 time with a UTC offset")
        })
}

/// 턴마다 사용자 메시지 앞에 붙이는 현재 시각 줄.
pub fn current_time_line(zone: Tz, now: DateTime<Utc>) -> String {
    let local = now.with_timezone(&zone);
    format!(
        "Current time: {} ({}) {} {}",
        local.format(DATE_FORMAT),
        local.weekday(),
        local.format("%H:%M"),
        zone.name()
    )
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_current_time_line() {
        let now = Utc.with_ymd_and_hms(2026, 12, 1, 5, 5, 0).unwrap();
        assert_eq!(
            current_time_line(chrono_tz::Asia::Seoul, now),
            "Current time: 2026-12-01 (Tue) 14:05 Asia/Seoul"
        );
    }

    #[test]
    fn rejects_times_without_offsets_with_a_reason() {
        assert!(parse_date_time("2026-12-03T15:00:00+09:00").is_ok());
        assert!(
            parse_date_time("2026-12-03T15:00:00")
                .unwrap_err()
                .contains("UTC offset")
        );
        assert!(
            parse_date_time("2026-12-03")
                .unwrap_err()
                .contains("all_day")
        );
        assert!(parse_date("12/3").is_err());
    }

    #[test]
    fn bounds_accept_dates_times_and_millis() {
        let seoul = chrono_tz::Asia::Seoul;
        let start = parse_bound("2026-12-01", seoul, false).unwrap();
        assert_eq!(
            start,
            parse_bound("2026-11-30T15:00:00Z", seoul, false).unwrap()
        );
        assert_eq!(
            parse_bound("2026-12-01", seoul, true).unwrap() - start,
            86_400_000
        );
        assert_eq!(parse_bound("42", seoul, false).unwrap(), 42);
    }

    #[test]
    fn original_keys_are_utc_or_dates() {
        let at = parse_stored("2026-12-01T09:00:00+09:00", false, chrono_tz::Asia::Seoul).unwrap();
        assert_eq!(at.original_key(), "2026-12-01T00:00:00Z");
        assert_eq!(at.to_stored(), "2026-12-01T09:00:00+09:00");
        let date = parse_stored("2026-12-01", true, chrono_tz::Asia::Seoul).unwrap();
        assert_eq!(date.original_key(), "2026-12-01");
        assert_eq!(
            split_instance_id(&instance_id("e1", "2026-12-01")),
            Some(("e1", "2026-12-01"))
        );
    }
}
