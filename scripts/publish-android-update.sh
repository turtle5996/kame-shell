#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 [--notes TEXT] [--skip-build] [--skip-live-box]" >&2
  exit 2
}

notes=''
build=true
live_box=true
while (($#)); do
  case "$1" in
    --notes) (($# >= 2)) || usage; notes=$2; shift 2 ;;
    --skip-build) build=false; shift ;;
    --skip-live-box) live_box=false; shift ;;
    *) usage ;;
  esac
done

: "${KAME_SERVER_URL:?Set KAME_SERVER_URL}"
: "${KAME_SERVER_TOKEN:?Set KAME_SERVER_TOKEN}"
cd "$(dirname "$0")/../mobile"
version=$(awk '/^version:/ {print $2; exit}' pubspec.yaml)
if [[ ! $version =~ ^([^+]+)\+([0-9]+)$ ]]; then
  echo "Expected version: name+code in mobile/pubspec.yaml" >&2
  exit 1
fi
name=${BASH_REMATCH[1]}
code=${BASH_REMATCH[2]}

if $build; then
  flutter build apk --release
fi
apk=build/app/outputs/flutter-apk/app-release.apk
sha256=$(shasum -a 256 "$apk" | awk '{print $1}')
curl --fail-with-body --silent --show-error \
  -H "Authorization: Bearer $KAME_SERVER_TOKEN" \
  -H 'Content-Type: application/vnd.android.package-archive' \
  --url-query "version_name=$name" --url-query "version_code=$code" \
  --url-query "notes=$notes" --url-query "sha256=$sha256" \
  --upload-file "$apk" "${KAME_SERVER_URL%/}/api/v1/mobile/android/apk"
echo

if $live_box; then
  payload=$(mktemp)
  trap 'rm -f "$payload"' EXIT
  python3 - "$apk" "$name" "$code" "$payload" <<'PY'
import base64, json, sys
apk_path, ver_name, ver_code, out_path = sys.argv[1:5]
with open(apk_path, 'rb') as f:
    encoded = base64.b64encode(f.read()).decode('ascii')
body = {
    'name': f'kame-shell-{ver_name}+{ver_code}.apk',
    'mime_type': 'application/vnd.android.package-archive',
    'title': f'kame-shell Android {ver_name}+{ver_code}',
    'data_base64': encoded,
}
with open(out_path, 'w', encoding='utf-8') as out:
    json.dump(body, out)
PY
  curl --fail-with-body --silent --show-error \
    -X POST \
    -H "Authorization: Bearer $KAME_SERVER_TOKEN" \
    -H 'Content-Type: application/json' \
    --data-binary "@$payload" \
    "${KAME_SERVER_URL%/}/api/v1/voice/live/files"
  echo
fi
