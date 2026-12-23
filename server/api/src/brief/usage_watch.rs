//! 최근 30분의 계정 사용률만 메모리에 유지한다. 같은 계정·창끼리만 비교한다.
use super::{AccountUsage, provider_name};
use std::collections::VecDeque;

const MIN: i64 = 60_000;
const LOOKBACK: i64 = 30 * MIN;
const MAX_AGE: i64 = 10 * MIN;
const FAST: f64 = 20.0;
const HIGH: f64 = 85.0;

#[derive(Default)]
pub(super) struct Watch {
    pub(super) latest: Vec<AccountUsage>,
    history: VecDeque<Sample>,
}

struct Sample {
    at: i64,
    entries: Vec<Entry>,
}

struct Entry {
    key: String,
    name: String,
    percent: f64,
    expires: i64,
}

pub(super) struct Warning {
    pub key: String,
    pub description: String,
    pub until: i64,
    pub rapid: bool,
}

impl Watch {
    pub(super) fn record(&mut self, at: i64, accounts: Vec<AccountUsage>) {
        self.history
            .retain(|s| (0..=LOOKBACK).contains(&(at - s.at)));
        let mut entries = Vec::new();
        for account in &accounts {
            if account.limit_reached.is_some() {
                continue;
            }
            for (index, window) in [&account.primary, &account.secondary]
                .into_iter()
                .enumerate()
            {
                let Some(window) = window else { continue };
                let (Some(minutes), Some(reset)) = (window.window_minutes, window.resets_at) else {
                    continue;
                };
                let Ok(seconds) = i64::try_from(reset) else {
                    continue;
                };
                let expires = seconds.saturating_mul(1000);
                if !(1..=1440).contains(&minutes)
                    || expires <= at
                    || !(0.0..100.0).contains(&window.used_percent)
                {
                    continue;
                }
                let provider = provider_name(account);
                let model = account.model.as_deref().unwrap_or("");
                let span = if minutes % 60 == 0 {
                    format!("{}시간", minutes / 60)
                } else {
                    format!("{minutes}분")
                };
                entries.push(Entry {
                    key: format!("{provider}:{model}:{index}:{minutes}:{reset}"),
                    name: format!("{provider} {span}"),
                    percent: window.used_percent,
                    expires,
                });
            }
        }
        self.latest = accounts;
        self.history.push_back(Sample { at, entries });
        while self.history.len() > 12 {
            self.history.pop_front();
        }
    }

    fn compare(&self, entry: &Entry, sample_at: i64, now: i64) -> Option<Warning> {
        let baseline = self
            .history
            .iter()
            .filter(|s| (MIN..=LOOKBACK).contains(&(sample_at - s.at)))
            .find_map(|s| {
                let previous = s.entries.iter().find(|old| old.key == entry.key)?;
                Some((s.at, previous.percent))
            });
        let left = (100.0 - entry.percent).round().max(1.0) as u32;
        let rapid = baseline.filter(|(_, value)| entry.percent - value >= FAST);
        let description = if let Some((at, previous)) = rapid {
            let elapsed = (sample_at - at + MIN - 1) / MIN;
            let increase = entry.percent - previous;
            format!(
                "{} 한도 사용률이 {elapsed}분 동안 {increase:.0}%p 올랐어요. 남은 한도는 약 {left}%예요.",
                entry.name
            )
        } else if entry.percent >= HIGH {
            format!("{} 한도가 약 {left}% 남았어요.", entry.name)
        } else {
            return None;
        };
        Some(Warning {
            key: format!("quota:{}", entry.key),
            description,
            until: entry.expires.min(now + LOOKBACK),
            rapid: rapid.is_some(),
        })
    }

    pub(super) fn warnings(&self, now: i64) -> Vec<Warning> {
        let Some(latest) = self
            .history
            .back()
            .filter(|s| (0..MAX_AGE).contains(&(now - s.at)))
        else {
            return Vec::new();
        };
        let mut ranked: Vec<_> = latest
            .entries
            .iter()
            .filter(|e| e.expires > now)
            .filter_map(|e| {
                self.compare(e, latest.at, now)
                    .map(|warning| (e.percent, warning))
            })
            .collect();
        ranked.sort_by(|a, b| b.1.rapid.cmp(&a.1.rapid).then_with(|| b.0.total_cmp(&a.0)));
        ranked.into_iter().map(|(_, warning)| warning).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::usage::UsageWindow;
    impl Watch {
        fn warning(&self, now: i64) -> Option<Warning> {
            self.warnings(now).into_iter().next()
        }
    }

    fn account(percent: f64, reset: u64) -> Vec<AccountUsage> {
        vec![AccountUsage {
            provider: Some("codex".into()),
            primary: Some(UsageWindow {
                used_percent: percent,
                window_minutes: Some(300),
                resets_at: Some(reset),
            }),
            ..Default::default()
        }]
    }
    #[test]
    fn detects_change_only_in_same_window() {
        let mut watch = Watch::default();
        watch.record(0, account(11., 18000));
        watch.record(10 * MIN, account(31., 18000));
        let warning = watch.warning(10 * MIN).unwrap();
        assert!(warning.rapid);
        assert!(warning.description.contains("20%p"));
        watch.record(15 * MIN, account(57., 20000));
        assert!(watch.warning(15 * MIN).is_none());
        watch.record(20 * MIN, account(86., 20000));
        assert!(watch.warning(20 * MIN).is_some());
        assert!(watch.warning(31 * MIN).is_none());
    }
    #[test]
    fn expired_or_exhausted_windows_are_not_advice() {
        let mut watch = Watch::default();
        watch.record(0, account(90., 60));
        assert!(watch.warning(0).is_some());
        assert!(watch.warning(MIN).is_none());
        watch.record(2 * MIN, account(100., 18000));
        assert!(watch.warning(2 * MIN).is_none());
        watch.record(3 * MIN, account(90., 120));
        assert!(watch.warning(3 * MIN).is_none());
    }
}
