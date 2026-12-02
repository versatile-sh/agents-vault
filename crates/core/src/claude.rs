use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::http::get_json;
use crate::launch::harness_command;
use crate::limits::{Limits, Window};
use crate::model::{Account, Harness};
use crate::proc;
use crate::store::{now, Store};

const USAGE: &str = "https://api.anthropic.com/api/oauth/usage";
const PROFILE: &str = "https://api.anthropic.com/api/oauth/profile";
const BETA: &str = "oauth-2025-04-20";

/// Access token Claude Code saved for an account, read only and never stored elsewhere.
pub struct Token {
    pub access: String,
    pub expires_at: i64,
}

/// Reads the saved access token of a Claude Code home, if it keeps one on disk.
pub fn token(home: &Path) -> Option<Token> {
    let raw = std::fs::read_to_string(home.join(".credentials.json")).ok()?;
    parse_token(&raw)
}

fn parse_token(raw: &str) -> Option<Token> {
    // Ignore every other section and field, including refresh tokens and plugin secrets.
    // Keychain returns one opaque item; see docs/macos-keychain.md for its read boundary.
    #[derive(Deserialize)]
    struct Credentials {
        #[serde(rename = "claudeAiOauth")]
        oauth: OAuth,
    }
    #[derive(Deserialize)]
    struct OAuth {
        #[serde(rename = "accessToken")]
        access: String,
        #[serde(default, rename = "expiresAt")]
        expires_at: i64,
    }
    let saved: Credentials = serde_json::from_str(raw).ok()?;
    if saved.oauth.access.is_empty() {
        return None;
    }
    Some(Token {
        access: saved.oauth.access,
        expires_at: saved.oauth.expires_at / 1000,
    })
}

#[cfg(target_os = "macos")]
fn keychain_service(home: &Path, native: bool) -> String {
    use sha2::{Digest, Sha256};
    let suffix = if native {
        String::new()
    } else {
        format!("-{:x}", Sha256::digest(home.to_string_lossy().as_bytes()))[..9].to_string()
    };
    format!("Claude Code-credentials{suffix}")
}

#[cfg(target_os = "macos")]
fn keychain_path(raw: &str) -> Option<std::path::PathBuf> {
    let path: String = serde_json::from_str(raw.trim()).ok()?;
    if path.chars().any(char::is_control) {
        return None;
    }
    let path = std::path::PathBuf::from(path);
    path.is_absolute().then_some(path)
}

#[cfg(target_os = "macos")]
fn keychain_token(service: &str, account: &str) -> Option<Token> {
    use std::process::Command;
    use std::time::Instant;
    if service.is_empty() || account.is_empty() {
        return None;
    }
    // Claude Code itself reads through /usr/bin/security. Keep that reader,
    // constrain it to the user's default Keychain, and bound its lifetime.
    // No shell, enumeration, ACL changes, unlocks, or write/delete subcommands.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut resolve = Command::new("/usr/bin/security");
    resolve.args(["default-keychain", "-d", "user"]);
    let resolved = proc::run(resolve, deadline.checked_duration_since(Instant::now())?).ok()?;
    if !resolved.success {
        return None;
    }
    let path = keychain_path(&resolved.stdout)?;
    let mut read = Command::new("/usr/bin/security");
    read.args(["find-generic-password", "-s", service, "-a", account, "-w"])
        .arg(path);
    // Only stdout is piped into memory. The credential is never an argument or
    // diagnostic. A denied or stalled read returns no token; do not broaden it.
    let output = proc::run(read, deadline.checked_duration_since(Instant::now())?).ok()?;
    output
        .success
        .then(|| parse_token(&output.stdout))
        .flatten()
}

/// Reads this account's credentials where Claude Code saved them, without copying them.
pub fn account_token(store: &Store, account: &Account) -> Option<Token> {
    if account.harness != Harness::Claude || !account.is_login() {
        return None;
    }
    let home = store.home(account);
    if account.native_home {
        let native = Harness::Claude.native_home()?;
        if home != native && !(home.canonicalize().ok()? == native.canonicalize().ok()?) {
            return None;
        }
    }
    let disk = token(&home);
    #[cfg(target_os = "macos")]
    {
        let user = std::env::var("USER").unwrap_or_else(|_| "claude-code-user".into());
        let user = if !user.is_empty()
            && user
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        {
            user.as_str()
        } else {
            "claude-code-user"
        };
        // One exact (service, OS user) lookup. Never enumerate, modify, or delete
        // Claude's Keychain items. Never fall back to another profile's service.
        let saved = keychain_token(&keychain_service(&home, account.native_home), user);
        [disk, saved]
            .into_iter()
            .flatten()
            .max_by_key(|token| token.expires_at)
    }
    #[cfg(not(target_os = "macos"))]
    disk
}

/// Token that is still valid, asking Claude Code to renew its own session first when it lapsed.
pub fn fresh_token(store: &Store, account: &Account) -> Result<Token> {
    let live = |token: &Token| token.expires_at == 0 || token.expires_at > now() + 60;
    let saved = account_token(store, account)
        .context("Claude Code has no readable sign-in for this account")?;
    if live(&saved) {
        return Ok(saved);
    }
    let mut command = harness_command(store, account)?;
    command.args(["auth", "status"]);
    proc::run(command, Duration::from_secs(120))?;
    account_token(store, account)
        .filter(live)
        .context("the sign-in expired; sign in again")
}

fn get(url: &str, token: &str) -> Result<Value> {
    let authorization = format!("Bearer {token}");
    get_json(
        url,
        &[("Authorization", &authorization), ("anthropic-beta", BETA)],
    )
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Parses an RFC 3339 timestamp into Unix seconds.
pub fn parse_time(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (date, rest) = (text.get(..19)?, text.get(19..)?);
    let bytes = date.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') {
        return None;
    }
    let seconds = days_from_civil(number(0..4)?, number(5..7)?, number(8..10)?) * 86_400
        + number(11..13)? * 3600
        + number(14..16)? * 60
        + number(17..19)?;
    let zone = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first() {
        None | Some(b'Z') | Some(b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let hours: i64 = zone.get(1..3)?.parse().ok()?;
            let minutes: i64 = zone.get(4..6).and_then(|m| m.parse().ok()).unwrap_or(0);
            (hours * 3600 + minutes * 60) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    Some(seconds - offset)
}

fn window(payload: &Value, names: &[&str]) -> Option<Window> {
    let bucket = names
        .iter()
        .filter_map(|name| payload.get(name))
        .find(|bucket| bucket.is_object())?;
    let percent = bucket
        .get("utilization")?
        .as_f64()
        .filter(|value| value.is_finite())?;
    let resets_at = bucket
        .get("resets_at")
        .and_then(Value::as_str)
        .and_then(parse_time);
    Some(Window {
        percent: percent.clamp(0.0, 100.0),
        resets_at,
    })
}

fn parse_usage(payload: &Value) -> Limits {
    let idle = || {
        Some(Window {
            percent: 0.0,
            resets_at: None,
        })
    };
    Limits {
        session: window(payload, &["five_hour"]).or_else(idle),
        weekly: window(payload, &["seven_day_oauth_apps", "seven_day"]).or_else(idle),
        captured_at: now(),
        groups: Vec::new(),
    }
}

/// Asks Anthropic for the 5-hour and weekly usage of the signed-in account.
pub fn usage(token: &str) -> Result<Limits> {
    let payload = get(USAGE, token)?;
    if !payload.is_object() {
        bail!("the usage endpoint returned no limits");
    }
    Ok(parse_usage(&payload))
}

fn parse_plan(payload: &Value) -> Option<String> {
    let organization = payload.get("organization")?;
    ["plan_display_name", "plan_display_label"]
        .iter()
        .filter_map(|key| organization.get(key)?.as_str())
        .map(str::trim)
        .find(|name| !name.is_empty())
        .map(str::to_string)
}

/// Asks Anthropic for the plan name shown to the signed-in account.
pub fn plan(token: &str) -> Result<Option<String>> {
    Ok(parse_plan(&get(PROFILE, token)?))
}

/// Turns a tier id such as `max_20x` into the label people read: `Max 20x`.
pub fn tier_label(tier: &str) -> String {
    let words: Vec<String> = tier
        .trim_start_matches("default_claude_")
        .split('_')
        .filter(|word| !word.is_empty())
        .enumerate()
        .map(|(index, word)| {
            let mut letters = word.chars();
            match (index, letters.next()) {
                (0, Some(first)) => first.to_uppercase().chain(letters).collect(),
                _ => word.to_string(),
            }
        })
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_timestamps_with_fractions_and_offsets() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_time("2026-11-18T04:59:59.940912+00:00"),
            Some(1_794_977_999)
        );
        assert_eq!(parse_time("2026-11-18T01:59:59-03:00"), Some(1_794_977_999));
        assert_eq!(parse_time("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(parse_time("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(parse_time("soon"), None);
    }

    #[test]
    fn reads_usage_and_treats_an_absent_window_as_unused() {
        let limits = parse_usage(&json!({
            "five_hour": null,
            "seven_day": { "utilization": 46.0, "resets_at": "2026-11-18T04:59:59.940912+00:00" }
        }));
        assert_eq!(
            limits.session,
            Some(Window {
                percent: 0.0,
                resets_at: None
            })
        );
        assert_eq!(
            limits.weekly,
            Some(Window {
                percent: 46.0,
                resets_at: Some(1_794_977_999)
            })
        );
    }

    #[test]
    fn prefers_the_display_name_of_the_plan() {
        let payload = json!({ "organization": { "plan_display_name": " Ultra ", "plan_display_label": "x" } });
        assert_eq!(parse_plan(&payload).as_deref(), Some("Ultra"));
        assert_eq!(
            parse_plan(&json!({ "organization": { "plan_display_name": "" } })),
            None
        );
    }

    #[test]
    fn labels_a_tier_id() {
        assert_eq!(tier_label("max_20x"), "Max 20x");
        assert_eq!(tier_label("default_claude_max_5x"), "Max 5x");
        assert_eq!(tier_label("pro"), "Pro");
    }

    #[test]
    fn reads_only_a_present_token() {
        let directory = tempfile::tempdir().unwrap();
        assert!(token(directory.path()).is_none());
        std::fs::write(
            directory.path().join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"abc","expiresAt":1700000000000}}"#,
        )
        .unwrap();
        let saved = token(directory.path()).unwrap();
        assert_eq!(
            (saved.access.as_str(), saved.expires_at),
            ("abc", 1_700_000_000)
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn matches_claude_keychain_names_without_crossing_profile_boundaries() {
        let home = Path::new("/tmp/work-profile");
        assert_eq!(keychain_service(home, true), "Claude Code-credentials");
        assert_eq!(
            keychain_service(home, false),
            "Claude Code-credentials-daf0411e"
        );
        assert_ne!(
            keychain_service(home, false),
            keychain_service(Path::new("/tmp/other-profile"), false)
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn only_accepts_one_absolute_user_keychain_path() {
        assert_eq!(
            keychain_path("  \"/tmp/login.keychain-db\"\n"),
            Some("/tmp/login.keychain-db".into())
        );
        assert!(keychain_path("\"login.keychain-db\"").is_none());
        assert!(keychain_path("\"/tmp/one\"\n\"/tmp/two\"").is_none());
        assert!(keychain_path("\"/tmp/line\\nbreak\"").is_none());
    }

    #[test]
    fn ignores_unreadable_or_empty_keychain_credentials() {
        assert!(parse_token("not json").is_none());
        assert!(parse_token(r#"{"claudeAiOauth":{"accessToken":""}}"#).is_none());
    }

    #[test]
    fn only_extracts_the_claude_oauth_access_token_and_expiry() {
        let saved = parse_token(r#"{"unrelated":{"accessToken":"wrong"},"claudeAiOauth":{"accessToken":"right","expiresAt":1700000000000,"refreshToken":{"unexpected":"ignored"}},"pluginSecrets":{"accessToken":"also-wrong"}}"#).unwrap();
        assert_eq!(saved.access, "right");
        assert_eq!(saved.expires_at, 1_700_000_000);
        assert!(parse_token(r#"{"pluginSecrets":{"accessToken":"wrong"}}"#).is_none());
    }

    #[test]
    fn refuses_other_harnesses_api_keys_and_mismatched_native_homes() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::at(directory.path().join("ledger")).unwrap();
        let mut account = Account::new("wrong-agent", Harness::Codex, crate::Auth::Login).unwrap();
        account.home = Some(directory.path().to_path_buf());
        std::fs::write(
            directory.path().join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"must-not-read"}}"#,
        )
        .unwrap();
        assert!(account_token(&store, &account).is_none());
        account.harness = Harness::Claude;
        account.auth = crate::Auth::ApiKey {
            base_url: None,
            bearer: false,
        };
        assert!(account_token(&store, &account).is_none());
        account.auth = crate::Auth::Login;
        account.native_home = true;
        assert!(account_token(&store, &account).is_none());
    }
}
