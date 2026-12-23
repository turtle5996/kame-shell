#!/bin/bash
# Signs a macOS app bundle locally with the kame-shell self-signed certificate.
# Usage: scripts/sign-macos.sh path/to/kame-shell.app
#
# codesign only finds identities in the keychain search list. That list is stored
# under $HOME, so this runs with a temporary HOME and the user's own list is never
# touched: a badly restored list breaks other apps' logins (agy: "exit status 45").
set -euo pipefail

app="${1:?usage: $0 path/to/kame-shell.app}"
[ -d "$app/Contents" ] || { echo "not an app bundle: $app" >&2; exit 1; }
p12="$HOME/.tauri/kame-shell-signing.p12"
p12_password="$(cat "$HOME/.tauri/kame-shell-signing.password")"

tmp="$(mktemp -d)"
keychain="$tmp/signing.keychain-db"
cleanup() {
  security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT

export HOME="$tmp/home"
mkdir -p "$HOME/Library/Preferences" "$HOME/Library/Keychains"

security create-keychain -p ci "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p ci "$keychain"
security import "$p12" -k "$keychain" -P "$p12_password" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k ci "$keychain" >/dev/null
security list-keychains -d user -s "$keychain"

codesign --force --deep --keychain "$keychain" --sign "kame-shell Self-Signed" "$app"
codesign --verify --deep --strict "$app"
requirement="$(codesign -dr - "$app" 2>&1)"
case "$requirement" in
  *"certificate leaf"*) echo "signed: $app" ;;
  *) echo "signed without the certificate: $requirement" >&2; exit 1 ;;
esac
