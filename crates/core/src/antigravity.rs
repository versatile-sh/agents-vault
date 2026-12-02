use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::claude::parse_time;
use crate::launch::harness_command;
use crate::limits::{Group, Limits, Window};
use crate::model::Account;
use crate::proc;
use crate::store::{now, Store};

fn parse_usage(payload: &Value) -> Result<Limits> {
    if payload.get("status").and_then(Value::as_str) != Some("SUCCESS")
        || payload.pointer("/command/name").and_then(Value::as_str) != Some("usage")
    {
        bail!("Antigravity did not return a successful built-in usage command");
    }
    let entries = payload
        .pointer("/command/data/groups")
        .and_then(Value::as_array)
        .context("Antigravity returned no quota groups")?;
    let mut groups = Vec::new();
    for entry in entries {
        let Some(name) = entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let mut group = Group {
            name: name.into(),
            ..Group::default()
        };
        for bucket in entry
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(remaining) = bucket
                .get("remaining_fraction")
                .and_then(Value::as_f64)
                .filter(|remaining| remaining.is_finite() && (0.0..=1.0).contains(remaining))
            else {
                continue;
            };
            let window = Window {
                percent: (1.0 - remaining) * 100.0,
                resets_at: bucket
                    .get("reset_time")
                    .and_then(Value::as_str)
                    .and_then(parse_time)
                    .filter(|time| *time > 0),
            };
            match bucket.get("window").and_then(Value::as_str) {
                Some("5h") => group.session = Some(window),
                Some("weekly") => group.weekly = Some(window),
                _ => {}
            }
        }
        if group.session.is_some() || group.weekly.is_some() {
            groups.push(group);
        }
    }
    if groups.is_empty() {
        bail!("Antigravity returned no supported quota windows");
    }
    let mut limits = Limits {
        captured_at: now(),
        groups,
        ..Limits::default()
    };
    limits.summarize_groups();
    Ok(limits)
}

/// Reads the official CLI's built-in /usage response. Vault never reads Google's credentials.
pub fn usage(store: &Store, account: &Account) -> Result<Limits> {
    let mut command = harness_command(store, account)?;
    command.args([
        "--print",
        "/usage",
        "--output-format",
        "json",
        "--print-timeout",
        "20s",
    ]);
    let output = proc::run(command, Duration::from_secs(30))?;
    if !output.success {
        bail!("Antigravity could not read usage; run `agy` to check its sign-in");
    }
    let payload: Value =
        serde_json::from_str(&output.stdout).context("Antigravity returned unreadable usage")?;
    parse_usage(&payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
            {"name":"Gemini Models","buckets":[
                {"window":"5h","remaining_fraction":0.75,"reset_time":"2030-01-01T00:00:00Z"},
                {"window":"weekly","remaining_fraction":0.9,"reset_time":"2030-01-02T00:00:00Z"}]},
            {"name":"Claude and GPT models","buckets":[
                {"window":"5h","remaining_fraction":1.0,"reset_time":"1970-01-01T00:00:00Z"},
                {"window":"weekly","remaining_fraction":0.5,"reset_time":"2030-01-03T00:00:00Z"}]}
        ]}}})
    }

    #[test]
    fn converts_remaining_to_used_and_preserves_independent_groups() {
        let limits = parse_usage(&fixture()).unwrap();
        assert_eq!(limits.groups.len(), 2);
        assert_eq!(limits.session.unwrap().percent, 25.0);
        assert_eq!(limits.weekly.unwrap().percent, 50.0);
        assert_eq!(limits.groups[1].session.as_ref().unwrap().percent, 0.0);
        assert_eq!(limits.groups[1].session.as_ref().unwrap().resets_at, None);
    }

    #[test]
    fn refuses_agent_answers_and_malformed_or_out_of_range_usage() {
        assert!(parse_usage(&json!({"status":"SUCCESS","response":"25%"})).is_err());
        let mut payload = fixture();
        payload["command"]["data"]["groups"][0]["buckets"][0]["remaining_fraction"] = json!(2.0);
        let limits = parse_usage(&payload).unwrap();
        assert!(limits.groups[0].session.is_none());
        assert_eq!(limits.session.unwrap().percent, 0.0);
    }

    #[test]
    fn recalculates_summary_when_a_group_resets() {
        let limits = parse_usage(&fixture())
            .unwrap()
            .settled(parse_time("2030-01-02T12:00:00Z").unwrap());
        assert_eq!(limits.session.unwrap().percent, 0.0);
        assert_eq!(limits.weekly.unwrap().percent, 50.0);
        assert_eq!(limits.groups[0].weekly.as_ref().unwrap().percent, 0.0);
    }
}
