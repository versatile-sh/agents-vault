# Releasing Versatile Vault

The first stable version is `v0.1.0`. CLI, desktop app, Homebrew, and AUR use one product version. Release Please opens a PR with the changelog and version updates. The Rust workspace, Cargo lockfile, and Tauri config must agree with `version.txt`.

## Try the pipeline without publishing

Open a PR with release changes or run the **Release** workflow manually in `check` mode. Both paths build on Arch x86_64 and both macOS architectures without publishing anything. The Arch job builds and installs the `-bin` recipe in a fresh container and validates its desktop entry. Every platform runs the shipped CLI against a synthetic Antigravity ledger. macOS check builds are ad-hoc signed, not notarized.

The platform builds run in parallel and reuse Cargo caches. New pushes cancel superseded PR builds, but do not interrupt a publishing run.

## Set up repository secrets

| Secret | What to set |
| --- | --- |
| `RELEASE_PLEASE_TOKEN` | Fine-grained token for `versatile-sh/agents-vault` with **Contents** and **Pull requests** write access. Use a separate token so the generated release PR triggers normal checks. |
| `HOMEBREW_TAP_TOKEN` | Fine-grained token with **Contents** write access only to `versatile-sh/homebrew-tap`. |
| `AUR_SSH_PRIVATE_KEY` | Dedicated SSH private key without a passphrase. Register its public key with the AUR account maintaining `agents-vault-bin`. |
| `APPLE_CERTIFICATE` | Base64 of the Developer ID Application certificate in PKCS#12 format. |
| `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` | Password for the certificate and its full Developer ID Application identity. |
| `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | Apple account, app-specific password, and team ID for notarization. |

For the AUR, generate the key on your machine, add the `.pub` file under **My Account → SSH Public Key**, then upload the private file directly to GitHub Actions. Do not commit it.

```bash
ssh-keygen -t ed25519 -N '' -f ~/.ssh/agents-vault-aur
gh secret set AUR_SSH_PRIVATE_KEY --repo versatile-sh/agents-vault < ~/.ssh/agents-vault-aur
```

The first authenticated push creates the package if its name is available. If an AUR account already owns `agents-vault-bin`, it must grant the publishing account permission first. The AUR receives only `PKGBUILD` and `.SRCINFO`. See the [AUR submission guide](https://wiki.archlinux.org/title/AUR_submission_guidelines) and [Tauri signing guide](https://v2.tauri.app/distribute/sign/macos/).

Set the Actions variable `AUR_PUBLISH_ENABLED=true` once the maintainer account and key are ready. Until then, stable releases still validate the Arch package and publish its tarball. To publish an existing stable release later, run **Publish AUR** from `main` with its tag. It checks the published tarball and publishes the recipe without rebuilding or replacing release assets.

## Publish

After configuring the secrets, the next push to `main` runs the bot. To start it without making a new commit, dispatch **Release** from `main` in `release-bot` mode.

1. Review the Release Please PR and its checks, then merge it when ready to ship. Use Conventional Commits on feature PRs so the generated changelog and version bump are meaningful.
2. The same workflow builds from the release commit and verifies the installers. When both platform jobs pass, it attaches the artifacts and `SHA256SUMS` and publishes the GitHub Release draft.
3. Separate jobs update `Casks/versatile-vault.rb` in the Homebrew tap and, if enabled, push the AUR recipe. Both use the published checksums. A prerelease tag on `main` must match the version files and only publishes to GitHub.

If a job fails, reopen the workflow run and rerun **failed jobs** after fixing the cause. A tap or AUR failure does not require a rebuild. Published assets are never overwritten. If an artifact is bad, ship a corrected version.

## Install

After the stable channel jobs succeed:

```bash
brew install --cask versatile-sh/tap/versatile-vault
# Arch Linux
yay -S agents-vault-bin
```

Both install the CLI and the desktop app. On Arch, the package puts **Versatile Vault** in the launcher (including `Super+Space` on Omarchy). The Omarchy widget is shipped under `/usr/share/agents-vault/omarchy` but is not enabled automatically. Follow [the widget setup](usage.md#omarchy) using that directory as the plugin source.

If a shell still resolves an older executable, run `type -a vvault` to see which copy takes precedence.

## Commit message checks

Install the local hook once and require the `commitlint` check on `main` in GitHub. The CI check validates new PR commits even if local hooks are skipped.

```bash
mise install
mise exec -- npm ci --prefix tools/commitlint --ignore-scripts
lefthook install
```
