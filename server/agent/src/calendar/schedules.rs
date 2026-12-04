//! 예약 실행 겹쳐 보기. 예약은 캘린더와 별개이며, 캘린더에는 읽기 전용 회차로만 보여 준다.

use domain::{calendar::ScheduleRun, schedule::Schedule};

/// 예약 하나가 기간 안에서 보여 줄 최대 회차 수(짧은 간격 예약이 화면을 덮지 않게).
const MAX_RUNS_PER_SCHEDULE: usize = 200;
const DAY_MS: u64 = 24 * 60 * 60_000;

/// `[from_ms, to_ms)` 안의 지난 실행(마지막 실행)과 다음 실행 예정 회차.
pub fn schedule_runs(schedules: &[Schedule], from_ms: i64, to_ms: i64) -> Vec<ScheduleRun> {
    let from = u64::try_from(from_ms).unwrap_or_default();
    let to = u64::try_from(to_ms).unwrap_or_default();
    let mut runs = Vec::new();
    for schedule in schedules {
        if let Some(last) = schedule.last_run_at.filter(|at| (from..to).contains(at)) {
            runs.push(run(schedule, last, true));
        }
        if !schedule.enabled {
            continue;
        }
        let step = if schedule.daily_at.is_some() {
            DAY_MS
        } else {
            u64::from(schedule.interval_minutes.max(1)) * 60_000
        };
        let mut at = schedule.next_run_at;
        if at < from {
            at += (from - at).div_ceil(step) * step;
        }
        let mut count = 0;
        while at < to && count < MAX_RUNS_PER_SCHEDULE {
            runs.push(run(schedule, at, false));
            at += step;
            count += 1;
        }
    }
    runs.sort_by_key(|run| run.at);
    runs
}

fn run(schedule: &Schedule, at: u64, past: bool) -> ScheduleRun {
    ScheduleRun {
        schedule_id: schedule.id.clone(),
        name: schedule.name.clone(),
        at,
        past,
    }
}

#[cfg(test)]
mod tests {
    use domain::ids::ScheduleId;

    use super::*;

    fn schedule(interval: u32, daily_at: Option<u16>, next: u64, last: Option<u64>) -> Schedule {
        Schedule {
            id: ScheduleId::new("s"),
            name: "랭킹 측정".into(),
            prompt: "p".into(),
            interval_minutes: interval,
            daily_at,
            enabled: true,
            created_at: 0,
            next_run_at: next,
            last_run_at: last,
            last_session_id: None,
        }
    }

    #[test]
    fn lists_past_and_upcoming_runs_in_range() {
        let daily = schedule(60, Some(540), 5 * DAY_MS, Some(4 * DAY_MS));
        let runs = schedule_runs(&[daily], 0, 8 * DAY_MS as i64);
        let ats: Vec<(u64, bool)> = runs.iter().map(|run| (run.at / DAY_MS, run.past)).collect();
        assert_eq!(ats, [(4, true), (5, false), (6, false), (7, false)]);

        // 범위가 다음 실행보다 뒤면 간격에 맞춰 건너뛴다.
        let hourly = schedule(60, None, 0, None);
        let runs = schedule_runs(&[hourly], 90 * 60_000, 4 * 60 * 60_000);
        let hours: Vec<u64> = runs.iter().map(|run| run.at / 3_600_000).collect();
        assert_eq!(hours, [2, 3]);
    }
}
