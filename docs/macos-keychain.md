# Reading Claude Code credentials on macOS

Vault reads one account-specific Claude Code credential item to show subscription usage and the plan name. This is a narrowly scoped exception to the rule that each harness owns its credentials. It is not a general Keychain integration or a credential import feature.

The implementation lives in `crates/core/src/claude.rs`. It uses the same fixed system reader observed in Claude Code 2.1.332, `/usr/bin/security`. Vault preserves macOS's existing access policy for that reader and does not change which applications macOS trusts to read the item.

Each read first resolves exactly the user-domain default Keychain with `security default-keychain -d user`. The output must describe one absolute path; multiple results, relative paths, malformed quoting and control characters are refused. Vault then calls `security find-generic-password` with that explicit Keychain path and both exact service/account selectors. There is no search through the user's Keychain search list and no system-domain fallback.

Both helper calls share a three-second deadline. The child process is killed and reaped if it stalls; a blocked OS credential request must not freeze usage polling. OS permission or unlock requests are never approved by Vault. If the existing access policy does not let the fixed reader finish within the deadline, usage stays unavailable or uses cached observations. The deadline bounds the helper process, not every internal macOS service operation. Vault does not disable user interaction process-wide or alter a Keychain's settings.

## Exactly which item may be read

Both selectors are required:

| Account type | Keychain service | Keychain account |
| --- | --- | --- |
| Adopted native Claude home (`~/.claude`) | `Claude Code-credentials` | Current OS username |
| Managed or explicitly adopted custom Claude home | `Claude Code-credentials-<hash>` | Current OS username |

`<hash>` is the first eight lowercase hexadecimal characters of SHA-256 of the account-home path string passed to Claude Code. This matches the service naming observed in the locally installed Claude Code 2.1.332 implementation. For example, `/tmp/work-profile` maps to `Claude Code-credentials-daf0411e`. Native homes use no hash. The account username follows Claude Code's `USER` naming rule: ASCII letters, digits, `.`, `_`, and `-`; otherwise the fallback is `claude-code-user`.

Both selectors must be nonempty. Empty Keychain attributes can behave as wildcards; Vault refuses empty selectors before constructing the query and uses a fixed nonempty service plus a validated nonempty username. Do not replace these selectors with optional or empty values.

Only login accounts whose harness is Claude may enter this path. A native-home flag whose configured path does not identify the actual native Claude home is refused before credential access. An API-key account, a Codex/Grok/Antigravity account, or a mismatched native home must never cause a Claude Keychain lookup.

A custom profile must never fall back to the unqualified native service. A missing, denied, interaction-blocked, or timed-out item must never trigger searches through other profiles, services, usernames, or Keychains. Vault does not enumerate items, dump a Keychain, alter access-control lists, unlock a Keychain, or request access to unrelated entries.

The logical read has this shape (selectors and path are passed as separate process arguments, never interpolated through a shell):

```text
/usr/bin/security default-keychain -d user
/usr/bin/security find-generic-password -s <exact-service> -a <exact-account> -w <resolved-user-keychain>
```

Only service/account/path identifiers occur in arguments. The credential returned by `-w` stays in an anonymous stdout pipe into Vault memory. Stderr is discarded; neither the child output nor the parsed token is printed or attached to errors. This internal pipe is not a terminal transcript or persisted export. Do not run the credential-returning command in diagnostics that record stdout.

## Exactly which data is used

macOS stores the credential JSON as one opaque Keychain secret. Its API returns the whole value of that single item; it cannot return only one nested JSON field. Vault therefore briefly receives that item in process memory. This limitation must not be described as a field-level OS read.

Typed deserialization extracts only:

- `claudeAiOauth.accessToken`, used as the bearer credential for the two account requests below.
- `claudeAiOauth.expiresAt`, converted from milliseconds to seconds to decide whether Claude Code must check its session.

Other fields and sections are ignored during deserialization. Vault does not retain a parsed copy of refresh tokens, API keys, MCP credentials, plugin secrets, or unrelated account metadata present in that JSON. The temporary credential JSON is dropped after extraction. Ordinary Rust string deallocation does not guarantee immediate memory zeroization; do not claim it does.

The access token is not written to the ledger, usage/status caches, temporary files, logs, errors, command arguments, frontend IPC responses, HTML, or screenshots. Credential types intentionally do not derive `Debug` or `Serialize`. UI responses contain percentages, reset times, session metadata, and plan labels, never credentials.

## Allowed network destinations

The extracted access token is passed through an `Authorization: Bearer ...` header only to these fixed HTTPS endpoints:

- `https://api.anthropic.com/api/oauth/usage`
- `https://api.anthropic.com/api/oauth/profile`

The shared HTTP client refuses redirects and applies a ten-second timeout. User-supplied provider URLs and router endpoints do not participate in this path. Errors name the host and failure, never the header or response credential JSON. These account endpoints are undocumented and may change.

## When reads happen

Normal background usage refresh runs every 60 seconds over configured login accounts. Session checks may also request a plan label, and an explicit refresh can request usage again. Each read stays within that configured account's exact item; monitoring several configured accounts does not authorize reading any other Claude profile. Concurrent CLI/app requests can cause repeated reads of the same allowed item; there is no global Keychain-read lock.

Opening the macOS popover reads cached observations only. Its IPC payload contains account identity, login state, plan label, percentages and reset times; it excludes home paths, environment variables, launch arguments, email addresses and credentials. Refresh uses the same restricted provider probes as the main window.

Antigravity quotas are obtained through the official `agy --print /usage --output-format json` command. Vault does not inspect Google Keychain items for that integration.

## Credential lifetime and fallback

Vault also supports Claude Code's `<account-home>/.credentials.json`. If both this file and the exact Keychain item contain a token, Vault uses the token with the later recorded expiry. Each source is restricted to the same account. The file is not a backup Vault creates, and Vault never writes it.

If the selected token expires within 60 seconds, Vault asks the official Claude CLI to check its session with `claude auth status` in that account's environment, then reads the same sources again. Vault does not call a refresh-token endpoint, use a refresh token, or implement OAuth token rotation. If no readable valid credential remains, usage is unavailable and previously cached usage/status-line observations may still be displayed. Vault never signs a user out to repair a usage display.

## Maintenance and review checklist

1. Verify naming against the installed Claude implementation before changing service selection. Do not guess service prefixes or probe several variants until one works. Claude normalizes configuration paths to NFC; non-ASCII path compatibility needs explicit verification before broadening the current lookup.
2. Keep the harness, authentication-mode, and native-home guards ahead of file and Keychain reads.
3. Resolve only the user-domain default Keychain and keep one exact service/account credential lookup per account read. Keep the three-second shared deadline and kill/reap behavior. Never add wildcard searches, enumeration, native-profile fallback, Keychain write/delete operations, or access-control changes.
4. Keep the parser restricted to access token and expiry. Never add credential-bearing fields to `Row`, `Status`, `Limits`, events, command replies, or diagnostics.
5. Keep destinations fixed and redirects disabled. Never reuse the Claude access token for custom providers or allow a UI argument to choose its destination.
6. Use synthetic credentials for tests. Unit tests must not create, overwrite, enumerate, or delete real Claude Keychain entries. Real-account smoke checks must print only success/failure, percentages, reset times, or plan labels.
7. If the OS denies access, blocks on interaction, or exceeds the helper deadline, report unavailable usage and keep valid cached observations. Respect the OS decision; do not bypass it or broaden access. Usage display must not require replacing Claude's Keychain entry.

The regression tests cover exact native/hashed service names, distinct profile hashes, malformed/empty JSON, ignored unrelated credential sections, rejection of other harnesses, API-key accounts, and mismatched native paths, single absolute-Keychain-path parsing, plus cancellation of stalled helper processes using a synthetic sleeper. Live validation for this change read the user's existing configured Claude item and successfully fetched usage; no credential was copied to another storage location.
