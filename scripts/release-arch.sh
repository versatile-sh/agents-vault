#!/usr/bin/env bash
set -euo pipefail

# Run as root in a fresh Arch container with the checkout as its working directory.
pacman -Syu --noconfirm --needed python rustup webkit2gtk-4.1 libayatana-appindicator desktop-file-utils hicolor-icon-theme
rust_toolchain=$(python -c 'import tomllib; print(tomllib.load(open("mise.toml", "rb"))["tools"]["rust"])')
rustup default "$rust_toolchain"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
cargo test --locked --workspace
cargo build --locked --release -p vvault -p vvault-app --features vvault-app/custom-protocol

out="$PWD/release-build"
archive=$(python scripts/release.py linux target/release "$out/assets")
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT
python scripts/release.py aur --archive "$archive" "$stage/PKGBUILD"
cp "$archive" "$stage/"
chown -R nobody:nobody "$stage"
(
  cd "$stage"
  runuser -u nobody -- env HOME="$stage" makepkg --cleanbuild --noconfirm
  runuser -u nobody -- env HOME="$stage" makepkg --printsrcinfo > .SRCINFO
  pacman -U --noconfirm ./*.pkg.tar.zst
)
desktop-file-validate /usr/share/applications/sh.versatile.vault.desktop
test -x /usr/bin/vvault-app
test -f /usr/share/agents-vault/omarchy/versatile.vvault/manifest.json
libraries=$(ldd /usr/bin/vvault-app)
if [[ $libraries == *"not found"* ]]; then
  echo 'Installed app has unresolved libraries' >&2
  exit 1
fi
python scripts/release.py verify-cli /usr/bin/vvault
