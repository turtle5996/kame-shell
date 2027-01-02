#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 [--notes TEXT] [--skip-build]" >&2
  exit 2
}

notes=''
build=true
while (($#)); do
  case "$1" in
    --notes) (($# >= 2)) || usage; notes=$2; shift 2 ;;
    --skip-build) build=false; shift ;;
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

stop_gradle_daemons() {
  local java_home="${JAVA_HOME:-}"
  if [[ -z "$java_home" && -d '/Applications/Android Studio.app/Contents/jbr/Contents/Home' ]]; then
    java_home='/Applications/Android Studio.app/Contents/jbr/Contents/Home'
  fi
  if [[ -n "$java_home" ]]; then
    JAVA_HOME="$java_home" android/gradlew -p android --stop >/dev/null 2>&1 || true
  else
    android/gradlew -p android --stop >/dev/null 2>&1 || true
  fi
  pkill -f 'org.jetbrains.kotlin.daemon.KotlinCompileDaemon' >/dev/null 2>&1 || true
}

if $build; then
  trap 'stop_gradle_daemons' EXIT
  flutter build apk --release
  stop_gradle_daemons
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
