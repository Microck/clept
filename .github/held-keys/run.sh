#!/bin/bash
# Runs the observer once in a session of its own: run.sh PACKAGE EVIDENCE
# The session is the one of build.yml for X11: a home, D-Bus and keyring that go away afterwards.
set -euo pipefail
kit=$(cd "$(dirname "$0")" && pwd)
package=$(realpath "$1")
mkdir -p "$2"
evidence=$(realpath "$2")
(cd "$(dirname "$package")" && sha256sum -c "$kit/control.sha256")

home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
mkdir "$home/package"
tar -xJf "$package" -C "$home/package" --strip-components=1
# D-Bus starts services with its own environment, so all of this has to be there before it.
export HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share"
export XDG_CACHE_HOME="$home/.cache" XDG_RUNTIME_DIR="$home/run"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
mkdir -m 700 "$XDG_RUNTIME_DIR"
# Ubuntu's own, as python3-xlib belongs to that one. The test puts a stand-in here.
export python=${PYTHON:-/usr/bin/python3}
export kit package evidence home

cat > "$home/session.sh" <<'SESSION'
set -euo pipefail
gnome-keyring-daemon --foreground --unlock --components=secrets < <(printf trial) > /dev/null &
ring=$!
wm=
trap 'kill $ring $wm 2> /dev/null || true' EXIT
gdbus wait --session --timeout 30 org.freedesktop.secrets
openbox > "$evidence/openbox.txt" 2>&1 &
wm=$!
sleep 1
check=0
observer=1
timeout 60 "$python" -I "$kit/observer.py" --check > "$evidence/check.txt" 2>&1 || check=$?
if [ "$check" = 0 ]; then
  observer=0
  timeout 300 "$python" -I "$kit/observer.py" "$package" "$home/package/bin" "$evidence/held.log" \
    > "$evidence/observer.txt" 2>&1 || observer=$?
fi
# The real exits, written by the shell and not by the program that they are about.
touch "$evidence/held.log"
printf '{"row":"exit","n":%d,"check":%d,"observer":%d}\n' "$(wc -l < "$evidence/held.log")" "$check" "$observer" \
  >> "$evidence/held.log"
[ "$check$observer" = 00 ]
SESSION
xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- bash "$home/session.sh"
