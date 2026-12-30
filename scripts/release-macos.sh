#!/bin/bash
# Builds the macOS files of a release on this Mac and uploads them to its draft.
# CI builds the rest and publishes the release once these files are there.
# Usage: scripts/release-macos.sh v1.2.3   (after pushing the tag)
#        scripts/release-macos.sh --build-only
set -euo pipefail
cd "$(dirname "$0")/.."

tag="${1:?usage: $0 <tag>|--build-only}"
repo="turtle5996/kame-shell"
app_name="kame-shell-macos-aarch64.app.tar.gz"

if [ "$tag" != "--build-only" ]; then
  [ "v$(jq -r .version ui/src-tauri/tauri.conf.json)" = "$tag" ] || { echo "$tag is not the app version" >&2; exit 1; }
  [ -z "$(git status --porcelain)" ] || { echo "uncommitted changes" >&2; exit 1; }
  remote="$(git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}" | tail -1 | cut -f1)"
  [ "$(git rev-parse HEAD)" = "$remote" ] || { echo "HEAD is not the pushed tag $tag" >&2; exit 1; }
fi

# Apart from the development builds, and without this Mac's paths in the binaries.
export CARGO_TARGET_DIR="$HOME/.cache/kame-release-target"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
dist="$CARGO_TARGET_DIR/dist"
rm -rf "$dist"
mkdir -p "$dist"

for arch in aarch64 x86_64; do
  cargo build --release --locked --target "$arch-apple-darwin" -p kame-core -p kame-cli
  COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -czf "$dist/kame-server-macos-$arch.tar.gz" \
    -C "$CARGO_TARGET_DIR/$arch-apple-darwin/release" kame-core kame
done

TAURI_SIGNING_PRIVATE_KEY="$(cat "$HOME/.tauri/kame-shell.key")"
export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
host_arch="$(uname -m)"
[ "$host_arch" = arm64 ] && host_arch=aarch64
mkdir -p ui/src-tauri/bin
cp "$CARGO_TARGET_DIR/$host_arch-apple-darwin/release/kame" "ui/src-tauri/bin/kame-$host_arch-apple-darwin"
(cd ui && npm ci && npx tauri build --bundles app)
bundle="$CARGO_TARGET_DIR/release/bundle/macos"
xattr -cr "$bundle/kame-shell.app"
scripts/sign-macos.sh "$bundle/kame-shell.app"
COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -czf "$dist/$app_name" -C "$bundle" kame-shell.app
(cd ui && npx tauri signer sign "$dist/$app_name")

# The updater cannot unpack the AppleDouble (._*) files macOS tar adds.
# Python lists them, as macOS tar hides them.
for file in "$dist"/*.tar.gz; do
  names="$(python3 -c 'import sys, tarfile; print(*tarfile.open(sys.argv[1]).getnames(), sep="\n")' "$file")"
  if grep -qE '(^|/)\._' <<< "$names"; then
    echo "AppleDouble files in $file" >&2; exit 1
  fi
done
ls -l "$dist"
[ "$tag" != "--build-only" ] || exit 0

# CI creates the draft right after the tag is pushed.
for _ in $(seq 60); do
  gh release view "$tag" -R "$repo" > /dev/null 2>&1 && break
  sleep 10
done
[ "$(gh release view "$tag" -R "$repo" --json isDraft -q .isDraft)" = true ] ||
  { echo "$tag is already published" >&2; exit 1; }
gh release upload "$tag" "$dist"/* --clobber -R "$repo"
echo "uploaded; CI publishes $tag when its own builds are done"
