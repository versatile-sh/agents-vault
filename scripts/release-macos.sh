#!/usr/bin/env bash
set -euo pipefail

target=$(rustc -vV | sed -n 's/^host: //p')
case "$target" in
  aarch64-apple-darwin) arch=arm64 ;;
  x86_64-apple-darwin) arch=x86_64 ;;
  *) echo "Unsupported macOS target: $target" >&2; exit 1 ;;
esac

version=$(python3 scripts/release.py version)
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p vvault --target "$target"
mkdir -p app/src-tauri/binaries
install -m755 "$CARGO_TARGET_DIR/$target/release/vvault" "app/src-tauri/binaries/vvault-$target"
config='{"mainBinaryName":"vvault-app","bundle":{"externalBin":["binaries/vvault"]}}'
if [[ ${SIGNED_RELEASE:-false} != true ]]; then
  export APPLE_SIGNING_IDENTITY=-
fi
(
  cd app/src-tauri
  npm exec --yes --package=@tauri-apps/cli@2.11.0 -- tauri build \
    --ci --target "$target" --bundles dmg --config "$config" -- --locked
)

bundle="$CARGO_TARGET_DIR/$target/release/bundle"
dmgs=("$bundle"/dmg/*.dmg)
test "${#dmgs[@]}" -eq 1
test -f "${dmgs[0]}"
app="$bundle/macos/Versatile Vault.app"
codesign --verify --deep --strict "$app"
if [[ ${SIGNED_RELEASE:-false} == true ]]; then
  xcrun stapler validate "$app"
fi

mount=$(mktemp -d)
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mount" "${dmgs[0]}"
trap 'hdiutil detach -quiet "$mount"; rmdir "$mount"' EXIT
test -x "$mount/Versatile Vault.app/Contents/MacOS/vvault-app"
python3 scripts/release.py verify-cli "$mount/Versatile Vault.app/Contents/MacOS/vvault"
mkdir -p release-build/assets
cp "${dmgs[0]}" "release-build/assets/agents-vault-$version-macos-$arch.dmg"
