#!/bin/bash
# The X11 session of build.yml, with record.py in place of cargo test.
set -euo pipefail
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
# D-Bus activates services with its own environment. Give it the same
# disposable home and keyring socket as the tests from the start.
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
export HOME="$home"
export XDG_CONFIG_HOME="$home/.config"
export XDG_DATA_HOME="$home/.local/share"
export XDG_CACHE_HOME="$home/.cache"
export XDG_RUNTIME_DIR="$home/run"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
mkdir -m 700 "$XDG_RUNTIME_DIR"
cat <<'EOF' > "$RUNNER_TEMP/test-x11.sh"
set -euo pipefail
ring=""
wm=""
cleanup() {
  [ -n "$ring" ] && kill "$ring" 2>/dev/null || true
  [ -n "$wm" ] && kill "$wm" 2>/dev/null || true
}
trap cleanup EXIT
gnome-keyring-daemon --foreground --unlock --components=secrets < <(printf trial) >/dev/null &
ring=$!
gdbus wait --session --timeout 30 org.freedesktop.secrets
openbox >/dev/null 2>&1 &
wm=$!
sleep 1
python3 .github/paste-origin/record.py candidate "$(ls target/clept-*-linux-x86_64.tar.xz)" evidence/x11-candidate.log --config .cargo/linux.toml
EOF
xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- bash "$RUNNER_TEMP/test-x11.sh"
