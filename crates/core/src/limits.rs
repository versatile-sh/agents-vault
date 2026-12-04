use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::claude;
use crate::codex;
use crate::launch::harness_command;
use crate::model::{Account, Harness};
use crate::proc;
use crate::store::{now, read_json, write_json, Store};

const WEEK_MINUTES: i64 = 10_080;
const MIN_PROBE_GAP: i64 = 15;
// Longer than the 60s refresh loops, so a failing probe is not simply retried on every tick.
const FAILED_PROBE_GAP: i64 = 300;

/// Usage of one rate-limit window, as a 0–100 percentage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub percent: f64,
    pub resets_at: Option<i64>,
}

/// Last known subscription limits of an account.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub session: Option<Window>,
    pub weekly: Option<Window>,
    pub captured_at: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
}

/// Independent model-family quotas, with the same used-percentage semantics as other limits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub session: Option<Window>,
    pub weekly: Option<Window>,
}

fn busiest<'a>(windows: impl Iterator<Item = &'a Option<Window>>) -> Option<Window> {
    windows
        .flatten()
        .filter(|window| window.percent.is_finite())
        .max_by(|a, b| a.percent.total_cmp(&b.percent))
        .cloned()
}

impl Limits {
    /// Zeroes every window whose reset time has already passed.
    pub fn settled(mut self, now: i64) -> Self {
        let group_windows = self
            .groups
            .iter_mut()
            .flat_map(|group| [&mut group.session, &mut group.weekly]);
        for window in [&mut self.session, &mut self.weekly]
            .into_iter()
            .chain(group_windows)
            .flatten()
        {
            if window.resets_at.is_some_and(|at| at <= now) {
                *window = Window {
                    percent: 0.0,
                    resets_at: None,
                };
            }
        }
        self.summarize_groups();
        self
    }

    /// Summary windows are the highest used percentage across the model groups, never a sum.
    pub fn summarize_groups(&mut self) {
        if !self.groups.is_empty() {
            self.session = busiest(self.groups.iter().map(|group| &group.session));
            self.weekly = busiest(self.groups.iter().map(|group| &group.weekly));
        }
    }
}

fn window(percent: Option<f64>, resets_at: Option<i64>) -> Option<Window> {
    let percent = percent.filter(|value| value.is_finite())?;
    Some(Window {
        percent: percent.clamp(0.0, 100.0),
        resets_at: resets_at.filter(|at| *at > 0),
    })
}

/// Reads the cached limits of an account with expired windows reset.
pub fn read(store: &Store, id: &str) -> Option<Limits> {
    let path = store.cache("limits", id, "json").ok()?;
    read_json::<Limits>(&path).map(|limits| limits.settled(now()))
}

fn save(store: &Store, id: &str, limits: &Limits) -> Result<()> {
    write_json(&store.cache("limits", id, "json")?, limits)?;
    if let Ok(path) = store.cache("probe-failed", id, "json") {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// Extracts `rate_limits` from Claude Code status line input and caches it.
pub fn capture_claude(store: &Store, id: &str, input: &Value) -> Result<Option<Limits>> {
    let read_window = |name: &str| {
        let entry = input.get("rate_limits")?.get(name)?;
        window(
            entry.get("used_percentage")?.as_f64(),
            entry.get("resets_at").and_then(Value::as_i64),
        )
    };
    let (session, weekly) = (read_window("five_hour"), read_window("seven_day"));
    if session.is_none() && weekly.is_none() {
        return Ok(None);
    }
    let previous = read(store, id).unwrap_or_default();
    let limits = Limits {
        session: session.or(previous.session),
        weekly: weekly.or(previous.weekly),
        captured_at: now(),
        groups: Vec::new(),
    };
    save(store, id, &limits)?;
    Ok(Some(limits))
}

fn codex_window(entry: &Value) -> Option<(bool, Window)> {
    let window = window(
        entry.get("usedPercent")?.as_f64(),
        entry.get("resetsAt").and_then(Value::as_i64),
    )?;
    let weekly = entry.get("windowDurationMins").and_then(Value::as_i64) == Some(WEEK_MINUTES);
    Some((weekly, window))
}

fn parse_codex(result: &Value) -> Limits {
    let mut limits = Limits {
        captured_at: now(),
        ..Limits::default()
    };
    for name in ["primary", "secondary"] {
        match result
            .pointer(&format!("/rateLimits/{name}"))
            .and_then(codex_window)
        {
            Some((true, window)) => limits.weekly = Some(window),
            Some((false, window)) => limits.session = Some(window),
            None => {}
        }
    }
    limits
}

/// Asks the Codex CLI itself for the account limits and caches the answer.
pub fn probe_codex(store: &Store, account: &Account) -> Result<Limits> {
    let result = codex::request(store, account, "account/rateLimits/read", Value::Null)?;
    let limits = parse_codex(&result);
    if limits.session.is_none() && limits.weekly.is_none() {
        bail!("codex returned no rate limits for this account");
    }
    save(store, &account.id, &limits)?;
    Ok(limits)
}

fn parse_grok(reply: &Value) -> Result<Limits> {
    if reply.get("status").and_then(Value::as_str) != Some("ok") {
        bail!("grok did not report a usage limit");
    }
    let window = window(
        reply.get("usedPercent").and_then(Value::as_f64),
        reply
            .get("resetsAt")
            .and_then(Value::as_str)
            .and_then(claude::parse_time),
    )
    .context("grok returned no usage percentage")?;
    // Only a weekly window has a column; any other period would be mislabelled as 5 hours.
    let period = reply.get("period").and_then(Value::as_str);
    if period != Some("weekly") {
        bail!("grok reported an unsupported usage period {period:?}");
    }
    Ok(Limits {
        weekly: Some(window),
        captured_at: now(),
        ..Limits::default()
    })
}

/// Asks the Grok CLI for the plan's usage limit; the credentials stay in the account home.
pub fn probe_grok(store: &Store, account: &Account) -> Result<Limits> {
    let mut command = harness_command(store, account)?;
    command.args(["usage", "--json"]);
    let output = proc::run(command, Duration::from_secs(30))?;
    if !output.success {
        bail!(
            "grok could not read usage for {0}; run `vvault run {0} -- usage` to see why",
            account.label
        );
    }
    let reply: Value =
        serde_json::from_str(&output.stdout).context("grok returned unreadable usage")?;
    let limits = parse_grok(&reply)?;
    save(store, &account.id, &limits)?;
    Ok(limits)
}

/// Asks Anthropic for the limits of a Claude Code account, using the token Claude Code saved.
pub fn probe_claude(store: &Store, account: &Account) -> Result<Limits> {
    let token = claude::fresh_token(store, account)?;
    let limits = claude::usage(&token.access)?;
    save(store, &account.id, &limits)?;
    Ok(limits)
}

/// Best known limits: cached when fresh enough, otherwise asked from the provider.
pub fn current(store: &Store, account: &Account, max_age: i64) -> Option<Limits> {
    if !account.is_login() {
        return None;
    }
    let cached = read(store, &account.id);
    if cached
        .as_ref()
        .is_some_and(|limits| now() - limits.captured_at < max_age.max(MIN_PROBE_GAP))
        || failed_within(store, &account.id, max_age)
    {
        return cached;
    }
    let probed = match account.harness {
        Harness::Claude => probe_claude(store, account),
        Harness::Codex => probe_codex(store, account),
        Harness::Antigravity => crate::antigravity::usage(store, account).and_then(|limits| {
            save(store, &account.id, &limits)?;
            Ok(limits)
        }),
        Harness::Grok => probe_grok(store, account),
    };
    if probed.is_err() {
        if let Ok(path) = store.cache("probe-failed", &account.id, "json") {
            let _ = write_json(&path, &now());
        }
    }
    probed.ok().or(cached)
}

/// A failed probe saves no limits, so without this every refresh would run it again.
/// `max_age` 0 (refresh, right after sign-in) always probes; a clock that went back never blocks.
fn failed_within(store: &Store, id: &str, max_age: i64) -> bool {
    max_age > 0
        && store
            .cache("probe-failed", id, "json")
            .ok()
            .and_then(|path| read_json::<i64>(&path))
            .is_some_and(|at| (0..max_age.max(FAILED_PROBE_GAP)).contains(&(now() - at)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "0b0e7a52-5d0c-4b62-9d43-0d2f6a0f5a11";

    fn store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::at(directory.path().to_path_buf()).unwrap();
        (directory, store)
    }

    #[test]
    fn reads_the_grok_weekly_plan_limit() {
        let reply = json!({ "status": "ok", "plan": "Super", "period": "weekly",
            "usedPercent": 15.05, "resetsAt": "2030-01-01T00:00:00Z",
            "payAsYouGo": { "mode": "unlimited", "usedCents": 0 } });
        let limits = parse_grok(&reply).unwrap();
        assert_eq!(limits.session, None);
        assert_eq!(
            limits.weekly,
            Some(Window {
                percent: 15.05,
                resets_at: Some(1_893_456_000)
            })
        );
        assert!(parse_grok(&json!({ "status": "error" })).is_err());
        assert!(parse_grok(&json!({ "status": "ok", "period": "weekly" })).is_err());
        let monthly = json!({ "status": "ok", "period": "monthly", "usedPercent": 1.0 });
        assert!(parse_grok(&monthly).is_err());
    }

    #[test]
    fn a_recent_failed_probe_waits_for_max_age() {
        let (_guard, store) = store();
        let path = store.cache("probe-failed", ID, "json").unwrap();
        write_json(&path, &(now() - 61)).unwrap();
        assert!(failed_within(&store, ID, 60), "outlives a 60s refresh loop");
        assert!(
            !failed_within(&store, ID, 0),
            "a forced refresh always probes"
        );
        write_json(&path, &(now() + 3600)).unwrap();
        assert!(
            !failed_within(&store, ID, 60),
            "a clock that went back never blocks"
        );
        write_json(&path, &(now() - FAILED_PROBE_GAP)).unwrap();
        assert!(!failed_within(&store, ID, 60));
        write_json(&path, &now()).unwrap();
        save(&store, ID, &Limits::default()).unwrap();
        assert!(
            !failed_within(&store, ID, 60),
            "a success clears the failure"
        );
    }

    #[test]
    fn captures_both_windows_from_status_line_input() {
        let (_guard, store) = store();
        let later = now() + 3600;
        let input = json!({ "rate_limits": {
            "five_hour": { "used_percentage": 23.5, "resets_at": later },
            "seven_day": { "used_percentage": 141.0, "resets_at": later }
        }});
        capture_claude(&store, ID, &input).unwrap().unwrap();
        let limits = read(&store, ID).unwrap();
        assert_eq!(
            limits.session,
            Some(Window {
                percent: 23.5,
                resets_at: Some(later)
            })
        );
        assert_eq!(limits.weekly.unwrap().percent, 100.0);
    }

    #[test]
    fn keeps_the_last_known_window_when_one_is_missing() {
        let (_guard, store) = store();
        let later = now() + 3600;
        let full = json!({ "rate_limits": {
            "five_hour": { "used_percentage": 10, "resets_at": later },
            "seven_day": { "used_percentage": 40, "resets_at": later }
        }});
        capture_claude(&store, ID, &full).unwrap();
        let partial = json!({ "rate_limits": { "five_hour": { "used_percentage": 12, "resets_at": later } } });
        let limits = capture_claude(&store, ID, &partial).unwrap().unwrap();
        assert_eq!(limits.session.unwrap().percent, 12.0);
        assert_eq!(limits.weekly.unwrap().percent, 40.0);
    }

    #[test]
    fn ignores_input_without_rate_limits() {
        let (_guard, store) = store();
        assert!(capture_claude(&store, ID, &json!({ "model": {} }))
            .unwrap()
            .is_none());
        assert!(read(&store, ID).is_none());
    }

    #[test]
    fn resets_a_window_once_its_reset_time_passes() {
        let limits = Limits {
            session: Some(Window {
                percent: 90.0,
                resets_at: Some(100),
            }),
            weekly: Some(Window {
                percent: 50.0,
                resets_at: Some(300),
            }),
            captured_at: 50,
            groups: Vec::new(),
        }
        .settled(200);
        assert_eq!(
            limits.session,
            Some(Window {
                percent: 0.0,
                resets_at: None
            })
        );
        assert_eq!(limits.weekly.unwrap().percent, 50.0);
    }

    #[test]
    fn sorts_codex_windows_by_duration() {
        let limits = parse_codex(&json!({ "rateLimits": {
            "primary": { "usedPercent": 7, "windowDurationMins": 300, "resetsAt": 9_999_999_999i64 },
            "secondary": { "usedPercent": 61, "windowDurationMins": 10080, "resetsAt": 9_999_999_999i64 }
        }}));
        assert_eq!(limits.session.unwrap().percent, 7.0);
        assert_eq!(limits.weekly.unwrap().percent, 61.0);
    }
}
