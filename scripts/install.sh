#!/bin/sh
# Installs the kame-shell server (kame-core) and the kame CLI from the latest
# GitHub release, and keeps the server running as a service.
#
#   curl -fsSL https://raw.githubusercontent.com/turtle5996/kame-shell/main/scripts/install.sh | sh
#
# Run it again to reinstall. Afterwards the server updates itself from the
# app's update button. Options, as environment variables:
#   KAME_BIND         address to listen on (default: this machine's Tailscale
#                     address, or else 127.0.0.1), with port 7878
#   KAME_INSTALL_DIR  where the binaries go (default: ~/.kame/bin)
#   KAME_VERSION      a release tag such as v0.2.0 (default: the latest)
#   KAME_NO_SERVICE=1 install only, without starting a service
set -eu

REPO="${KAME_UPDATE_REPO:-turtle5996/kame-shell}"
PORT=7878
BIN_DIR="${KAME_INSTALL_DIR:-$HOME/.kame/bin}"

say() { printf '\n==> %s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

# ---- what to download ----

case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) fail "unsupported system $(uname -s); on Windows use scripts/install.ps1" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "unsupported processor $(uname -m)" ;;
esac
archive="kame-server-$os-$arch.tar.gz"
if [ -n "${KAME_VERSION:-}" ]; then
    base="https://github.com/$REPO/releases/download/$KAME_VERSION"
else
    base="https://github.com/$REPO/releases/latest/download"
fi

if has curl; then
    fetch() { curl -fsSL -o "$2" "$1"; }
elif has wget; then
    fetch() { wget -qO "$2" "$1"; }
else
    fail "curl or wget is needed"
fi
if has sha256sum; then
    sum() { sha256sum "$1" | cut -d' ' -f1; }
elif has shasum; then
    sum() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
    fail "sha256sum or shasum is needed"
fi

if [ "$os" = macos ] && [ -d /Applications/kame-shell.app ] && [ "${KAME_NO_SERVICE:-}" != 1 ]; then
    echo "Note: the kame-shell app on this Mac already contains a server, and both"
    echo "would share one data folder. Use this only on Macs without the app."
fi

# ---- download and check ----

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
say "Downloading $archive"
fetch "$base/$archive" "$work/$archive" || fail "cannot download $base/$archive"
fetch "$base/SHA256SUMS" "$work/SHA256SUMS" || fail "cannot download the checksums"
expected=$(awk -v f="$archive" '$2 == f || $2 == "*" f { print $1 }' "$work/SHA256SUMS")
[ -n "$expected" ] || fail "the release has no checksum for $archive"
[ "$(sum "$work/$archive")" = "$expected" ] || fail "checksum mismatch: the download is damaged"
tar -xzf "$work/$archive" -C "$work"

# ---- install ----

say "Installing into $BIN_DIR"
mkdir -p "$BIN_DIR"
for name in kame-core kame; do
    # Replaced rather than overwritten, as the server may be running.
    cp "$work/$name" "$BIN_DIR/$name.new"
    chmod 755 "$BIN_DIR/$name.new"
    mv -f "$BIN_DIR/$name.new" "$BIN_DIR/$name"
    echo "    $BIN_DIR/$name"
done

# ---- where to listen ----

if [ -z "${KAME_BIND:-}" ]; then
    ip=""
    for program in tailscale /Applications/Tailscale.app/Contents/MacOS/Tailscale; do
        if [ -z "$ip" ] && has "$program"; then
            ip=$("$program" ip -4 2>/dev/null | head -n 1 || true)
        fi
    done
    if [ -n "$ip" ]; then
        KAME_BIND="$ip:$PORT"
    else
        KAME_BIND="127.0.0.1:$PORT"
        echo "No Tailscale address was found, so only this machine can connect."
        echo "Install Tailscale and run this again to let other machines in."
    fi
fi
url="http://$KAME_BIND"

# ---- keep it running ----

service=none
if [ "${KAME_NO_SERVICE:-}" != 1 ]; then
    if [ "$os" = macos ]; then
        say "Starting it at login (launchd)"
        plist="$HOME/Library/LaunchAgents/dev.kameshell.core.plist"
        mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
        cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>dev.kameshell.core</string>
    <key>ProgramArguments</key>
    <array><string>$BIN_DIR/kame-core</string><string>--bind</string><string>$KAME_BIND</string></array>
    <key>EnvironmentVariables</key>
    <dict><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$HOME/.local/bin</string></dict>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><true/>
    <key>StandardOutPath</key><string>$HOME/Library/Logs/kame-core.log</string>
    <key>StandardErrorPath</key><string>$HOME/Library/Logs/kame-core.log</string>
</dict>
</plist>
EOF
        launchctl bootout "gui/$(id -u)/dev.kameshell.core" 2>/dev/null || true
        launchctl bootstrap "gui/$(id -u)" "$plist"
        service=launchd
    elif has systemctl && systemctl --user show-environment >/dev/null 2>&1 && [ "$(id -u)" != 0 ]; then
        say "Starting it as a systemd user service"
        unit_dir="$HOME/.config/systemd/user"
        mkdir -p "$unit_dir"
        cat > "$unit_dir/kame-core.service" <<EOF
[Unit]
Description=kame-shell server
After=network-online.target

[Service]
ExecStart=$BIN_DIR/kame-core --bind $KAME_BIND
WorkingDirectory=$HOME
Environment=PATH=$HOME/.local/bin:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
EOF
        systemctl --user daemon-reload
        systemctl --user enable kame-core.service >/dev/null
        systemctl --user restart kame-core.service
        # Keeps it running without a login session; may need privileges.
        loginctl enable-linger "$(id -un)" 2>/dev/null ||
            echo "To keep it running after logout: sudo loginctl enable-linger $(id -un)"
        service=systemd-user
    elif has systemctl && [ "$(id -u)" = 0 ] && [ -d /run/systemd/system ]; then
        say "Starting it as a systemd service"
        cat > /etc/systemd/system/kame-core.service <<EOF
[Unit]
Description=kame-shell server
After=network-online.target

[Service]
ExecStart=$BIN_DIR/kame-core --bind $KAME_BIND
WorkingDirectory=$HOME
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
EOF
        systemctl daemon-reload
        systemctl enable kame-core.service >/dev/null
        systemctl restart kame-core.service
        service=systemd
    else
        say "Starting it in the background"
        pkill -f "$BIN_DIR/kame-core" 2>/dev/null || true
        nohup "$BIN_DIR/kame-core" --bind "$KAME_BIND" >> "$HOME/.kame/kame-core.log" 2>&1 &
        echo "No service manager was found, so it does not start again after a reboot."
        echo "Add this to your startup scripts:"
        echo "    nohup $BIN_DIR/kame-core --bind $KAME_BIND >> $HOME/.kame/kame-core.log 2>&1 &"
        service=nohup
    fi
fi

# ---- pair ----

if [ "$service" != none ]; then
    printf 'Waiting for the server'
    tries=0
    until "$BIN_DIR/kame" --server "$url" pair >"$work/code" 2>/dev/null; do
        tries=$((tries + 1))
        [ "$tries" -lt 30 ] || { echo; fail "the server did not start; see its log"; }
        printf '.'
        sleep 1
    done
    echo
    say "Pairing code (paste it into the app: Settings > Servers > add a server)"
    echo "It contains this server's API token: treat it like a password."
    echo
    cat "$work/code"
fi

case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) printf '\nTo use the kame CLI, add it to PATH:\n    export PATH="%s:$PATH"\n' "$BIN_DIR" ;;
esac
printf '\nDone. Server: %s\n' "$url"
