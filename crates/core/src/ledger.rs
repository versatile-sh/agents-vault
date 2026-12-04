use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::balance::{self, Balance};
use crate::limits::{self, Limits};
use crate::model::{Account, Auth, Config, Harness, Provider};
use crate::secrets;
use crate::status::{self, Status};
use crate::store::Store;

/// Everything needed to register an account.
pub struct NewAccount {
    pub label: String,
    pub harness: Harness,
    pub auth: Auth,
    pub model: Option<String>,
    pub fast_model: Option<String>,
    pub key: Option<String>,
}

/// An account with its last known limits and session state.
#[derive(Clone, Debug, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub account: Account,
    pub limits: Option<Limits>,
    pub status: Option<Status>,
    pub balance: Option<Balance>,
    pub default: bool,
}

/// Account information safe to pass to a usage panel, without profile or login identifiers.
#[derive(Serialize)]
pub struct UsageAccount {
    id: String,
    label: String,
    harness: Harness,
    login: bool,
    limits: Option<Limits>,
    status: Option<UsageStatus>,
    default: bool,
}

#[derive(Serialize)]
struct UsageStatus {
    logged_in: bool,
    plan: Option<String>,
}

impl UsageAccount {
    fn new(
        account: &Account,
        limits: Option<Limits>,
        status: Option<Status>,
        default: bool,
    ) -> Self {
        Self {
            id: account.id.clone(),
            label: account.label.clone(),
            harness: account.harness,
            login: account.is_login(),
            limits,
            status: status.map(|state| UsageStatus {
                logged_in: state.logged_in,
                plan: state.plan,
            }),
            default,
        }
    }
}

impl From<Row> for UsageAccount {
    fn from(row: Row) -> Self {
        Self::new(&row.account, row.limits, row.status, row.default)
    }
}

/// A provider with the balance its key reports, when the provider tells.
#[derive(Clone, Debug, Serialize)]
pub struct ProviderRow {
    #[serde(flatten)]
    pub provider: Provider,
    pub balance: Option<Balance>,
}

/// Trims an optional text field, mapping blank to absent.
pub fn clearable(value: String) -> Option<String> {
    Some(value.trim().to_string()).filter(|text| !text.is_empty())
}

fn label_taken(config: &Config, label: &str) -> bool {
    config
        .accounts
        .iter()
        .any(|other| other.label.eq_ignore_ascii_case(label))
}

/// Registers an account; an API key goes to the OS keychain, never to the ledger.
pub fn create(store: &Store, new: NewAccount) -> Result<Account> {
    if new.harness == Harness::Antigravity {
        bail!("Antigravity uses a shared local login; use `vvault adopt <name> --harness antigravity` instead");
    }
    let mut account = Account::new(&new.label, new.harness, new.auth)?;
    account.model = new.model.and_then(clearable);
    account.fast_model = new.fast_model.and_then(clearable);
    account.validate()?;
    if label_taken(&store.load()?, &account.label) {
        bail!("an account named `{}` already exists", account.label);
    }
    match (&account.auth, &new.key) {
        (Auth::ApiKey { .. }, Some(key)) => secrets::set(&account.id, key)?,
        (Auth::ApiKey { .. }, None) => bail!("an API key is required for this account"),
        (Auth::Login, _) => {}
    }
    let saved = store.update(|config| {
        if label_taken(config, &account.label) {
            bail!("an account named `{}` already exists", account.label);
        }
        config.accounts.push(account.clone());
        Ok(())
    });
    if saved.is_err() {
        let _ = secrets::delete(&account.id);
    }
    saved.map(|_| account)
}

/// Tracks an existing harness home in place; nothing is copied or moved.
pub fn adopt(
    store: &Store,
    label: &str,
    harness: Harness,
    dir: Option<PathBuf>,
) -> Result<Account> {
    let native = harness
        .native_home()
        .context("could not resolve the home directory")?;
    let home = match dir {
        Some(path) => path
            .canonicalize()
            .with_context(|| format!("{} does not exist", path.display()))?,
        None => native.clone(),
    };
    if !home.is_dir() {
        bail!("{} is not a directory", home.display());
    }
    if harness == Harness::Antigravity
        && home != native
        && !native.canonicalize().is_ok_and(|path| path == home)
    {
        bail!("Antigravity only supports its native ~/.gemini profile; separate Google logins are not isolated");
    }
    let mut account = Account::new(label, harness, Auth::Login)?;
    account.native_home = home == native || native.canonicalize().is_ok_and(|path| path == home);
    account.home = Some(home.clone());
    store.update(|config| {
        if label_taken(config, &account.label)
            || config.accounts.iter().any(|other| {
                store.home(other) == home
                    || (harness == Harness::Antigravity && other.harness == harness)
            })
        {
            bail!("that label or directory is already in the ledger");
        }
        config.accounts.push(account.clone());
        Ok(())
    })?;
    let _ = status::check(store, &account);
    Ok(account)
}

/// Removes an account and its key; returns it and whether its managed profile was deleted.
pub fn remove(store: &Store, key: &str, purge: bool) -> Result<(Account, bool)> {
    let removed = store.update(|config| {
        let index = config.position(key)?;
        let removed = config.accounts.remove(index);
        config.defaults.retain(|_, id| id != &removed.id);
        Ok(removed)
    })?;
    let _ = secrets::delete(&removed.id);
    let _ = crate::machine::apply(store);
    for (kind, extension) in [
        ("limits", "json"),
        ("probe-failed", "json"),
        ("status", "json"),
        ("status", "lock"),
        ("balance", "json"),
    ] {
        if let Ok(path) = store.cache(kind, &removed.id, extension) {
            let _ = std::fs::remove_file(path);
        }
    }
    let home = store.home(&removed);
    let purged = purge
        && removed.home.is_none()
        && home.starts_with(store.root().join("profiles"))
        && std::fs::remove_dir_all(&home).is_ok();
    Ok((removed, purged))
}

/// Registers a provider; its key goes to the OS keychain, never to the ledger.
pub fn create_provider(store: &Store, provider: Provider, key: &str) -> Result<Provider> {
    provider.validate()?;
    let taken = |config: &Config| {
        config
            .providers
            .iter()
            .any(|other| other.label.eq_ignore_ascii_case(&provider.label))
    };
    if taken(&store.load()?) {
        bail!("a provider named `{}` already exists", provider.label);
    }
    secrets::set(&provider.id, key)?;
    let saved = store.update(|config| {
        if taken(config) {
            bail!("a provider named `{}` already exists", provider.label);
        }
        config.providers.push(provider.clone());
        Ok(())
    });
    if saved.is_err() {
        let _ = secrets::delete(&provider.id);
    }
    saved.map(|_| provider)
}

/// Removes a provider and its key; returns it and whether its profiles were deleted.
pub fn remove_provider(store: &Store, key: &str, purge: bool) -> Result<(Provider, bool)> {
    let removed = store.update(|config| {
        let index = config.provider_position(key)?;
        Ok(config.providers.remove(index))
    })?;
    let _ = secrets::delete(&removed.id);
    if let Ok(path) = store.cache("balance", &removed.id, "json") {
        let _ = std::fs::remove_file(path);
    }
    let home = store.root().join("profiles").join(&removed.id);
    let purged = purge && home.is_dir() && std::fs::remove_dir_all(&home).is_ok();
    Ok((removed, purged))
}

fn account_balance(store: &Store, account: &Account, max_age: i64) -> Option<Balance> {
    match &account.auth {
        Auth::ApiKey { base_url, .. } => {
            balance::current(store, &account.id, base_url.as_deref(), max_age)
        }
        Auth::Login => None,
    }
}

/// Every account with limits and balance no older than `max_age` seconds where they can be asked.
pub fn rows(store: &Store, config: &Config, max_age: i64) -> Vec<Row> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = config
            .accounts
            .iter()
            .map(|account| {
                scope.spawn(move || {
                    (
                        limits::current(store, account, max_age),
                        account_balance(store, account, max_age),
                    )
                })
            })
            .collect();
        config
            .accounts
            .iter()
            .zip(handles)
            .map(|(account, handle)| {
                let (limits, balance) = handle.join().unwrap_or((None, None));
                Row {
                    account: account.clone(),
                    limits,
                    status: status::read(store, &account.id),
                    balance,
                    default: config.defaults.get(account.harness.program()) == Some(&account.id),
                }
            })
            .collect()
    })
}

/// Read the usage panel from cache, or ask only for subscription limits when `max_age` is set.
pub fn usage_accounts(store: &Store, config: &Config, max_age: Option<i64>) -> Vec<UsageAccount> {
    let account_view = |account: &Account, limits| {
        UsageAccount::new(
            account,
            limits,
            status::read(store, &account.id),
            config.defaults.get(account.harness.program()) == Some(&account.id),
        )
    };
    let Some(max_age) = max_age else {
        return config
            .accounts
            .iter()
            .map(|account| account_view(account, limits::read(store, &account.id)))
            .collect();
    };
    std::thread::scope(|scope| {
        let handles: Vec<_> = config
            .accounts
            .iter()
            .map(|account| scope.spawn(move || limits::current(store, account, max_age)))
            .collect();
        config
            .accounts
            .iter()
            .zip(handles)
            .map(|(account, handle)| account_view(account, handle.join().unwrap_or(None)))
            .collect()
    })
}

/// Every provider with the balance of its key where the provider reports one.
pub fn provider_rows(store: &Store, config: &Config, max_age: i64) -> Vec<ProviderRow> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = config
            .providers
            .iter()
            .map(|provider| {
                scope.spawn(move || {
                    let endpoint = provider
                        .openai_url
                        .as_deref()
                        .or(provider.anthropic_url.as_deref());
                    balance::current(store, &provider.id, endpoint, max_age)
                })
            })
            .collect();
        config
            .providers
            .iter()
            .zip(handles)
            .map(|(provider, handle)| ProviderRow {
                provider: provider.clone(),
                balance: handle.join().ok().flatten(),
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_refuses_managed_or_custom_google_profiles() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::at(directory.path().join("ledger")).unwrap();
        let new = NewAccount {
            label: "google".into(),
            harness: Harness::Antigravity,
            auth: Auth::Login,
            model: None,
            fast_model: None,
            key: None,
        };
        assert!(create(&store, new)
            .unwrap_err()
            .to_string()
            .contains("shared local login"));
        assert!(adopt(
            &store,
            "google",
            Harness::Antigravity,
            Some(directory.path().to_path_buf())
        )
        .unwrap_err()
        .to_string()
        .contains("not isolated"));
        assert!(store.load().unwrap().accounts.is_empty());
    }

    fn store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::at(directory.path().join("ledger")).unwrap();
        (directory, store)
    }

    fn login(label: &str) -> NewAccount {
        NewAccount {
            label: label.into(),
            harness: Harness::Claude,
            auth: Auth::Login,
            model: Some("  ".into()),
            fast_model: None,
            key: None,
        }
    }

    #[test]
    fn cached_usage_includes_quotas_without_private_profile_or_login_details() {
        let (_guard, store) = store();
        let mut account = Account::new("Work", Harness::Claude, Auth::Login).unwrap();
        account.home = Some("/private/profile".into());
        account.env.insert("PRIVATE_VALUE".into(), "secret".into());
        account.args.push("--profile-option".into());
        let mut config = Config::default();
        config
            .defaults
            .insert(account.harness.program().into(), account.id.clone());
        config.accounts.push(account.clone());
        crate::store::write_json(
            &store.cache("status", &account.id, "json").unwrap(),
            &status::Status {
                logged_in: true,
                email: Some("not-needed@example.test".into()),
                plan: Some("Pro".into()),
                ..status::Status::default()
            },
        )
        .unwrap();
        let reset = crate::store::now() + 900;
        let limits = Limits {
            captured_at: crate::store::now(),
            groups: vec![limits::Group {
                name: "Model group".into(),
                session: Some(limits::Window {
                    percent: 42.0,
                    resets_at: Some(reset),
                }),
                weekly: None,
            }],
            ..Limits::default()
        };
        crate::store::write_json(
            &store.cache("limits", &account.id, "json").unwrap(),
            &limits,
        )
        .unwrap();

        let json = serde_json::to_value(usage_accounts(&store, &config, None)).unwrap();
        assert_eq!(
            json,
            serde_json::to_value(usage_accounts(&store, &config, Some(60))).unwrap()
        );
        let view = &json[0];
        assert_eq!(view["id"], account.id);
        assert_eq!(view["default"], true);
        assert_eq!(view["login"], true);
        assert_eq!(
            view["status"],
            serde_json::json!({"logged_in": true, "plan": "Pro"})
        );
        assert_eq!(view["limits"]["session"]["percent"], 42.0);
        assert_eq!(view["limits"]["groups"][0]["session"]["resets_at"], reset);
        for key in ["home", "env", "args", "auth"] {
            assert!(view.get(key).is_none(), "unexpected field {key}");
        }
    }

    #[test]
    fn creates_login_accounts_and_rejects_duplicate_labels() {
        let (_guard, store) = store();
        let account = create(&store, login("Work")).unwrap();
        assert_eq!(account.model, None);
        assert!(create(&store, login("work")).is_err());
        assert_eq!(store.load().unwrap().accounts.len(), 1);
    }

    #[test]
    fn refuses_an_api_key_account_without_a_key() {
        let (_guard, store) = store();
        let new = NewAccount {
            auth: Auth::ApiKey {
                base_url: None,
                bearer: false,
            },
            ..login("api")
        };
        assert!(create(&store, new).is_err());
        assert!(store.load().unwrap().accounts.is_empty());
    }

    #[test]
    fn purging_deletes_only_managed_profiles() {
        let (guard, store) = store();
        let managed = create(&store, login("managed")).unwrap();
        let managed_home = store.ensure_home(&managed).unwrap();
        let foreign = guard.path().join("foreign");
        std::fs::create_dir_all(&foreign).unwrap();
        store
            .update(|config| {
                let mut account = Account::new("adopted", Harness::Claude, Auth::Login)?;
                account.home = Some(foreign.clone());
                config.accounts.push(account);
                Ok(())
            })
            .unwrap();
        assert!(remove(&store, "managed", true).unwrap().1);
        assert!(!remove(&store, "adopted", true).unwrap().1);
        assert!(!managed_home.exists());
        assert!(foreign.is_dir());
    }
}
