#!/bin/bash
# Runs every row of job 2 once, in the order of judge.py, with the programs of job 1.
# usage: sway.sh <bundle.tar>, with the hash that job 1 gave in BUNDLE_SHA256
set -euo pipefail
kit=$(cd "$(dirname "$0")" && pwd) out=$GITHUB_WORKSPACE/evidence

if [ "${1:-}" != inner ]; then
  [ "${GITHUB_ACTIONS:-} ${GITHUB_RUN_ATTEMPT:-}" = "true 1" ] || { echo "Only for GitHub's own machines, and once"; exit 1; }
  mkdir -p "$out"
  [ ! -e "$out/bundle.exit" ] || { echo "It was started before"; exit 1; }
  code=0
  { (cd "$kit" && sha256sum -c kit.sha256) &&
    [[ ${BUNDLE_SHA256:-} =~ ^[0-9a-f]{64}$ ]] &&
    echo "$BUNDLE_SHA256  $1" | sha256sum -c &&
    tar xf "$1" -C "$out" &&
    python3 -I - "$out/bound.json" "$out/package" <<'END'
import hashlib, json, os, sys
from pathlib import Path
facts = json.loads(Path(sys.argv[1]).read_text())
for name, sha in facts["programs"].items():
    assert hashlib.sha256((Path(sys.argv[2]) / name).read_bytes()).hexdigest() == sha, name
assert (facts["commit"], facts["run"]) == (os.environ["GITHUB_SHA"], os.environ["GITHUB_RUN_ID"]), "from another run"
END
  } > "$out/bundle.log" 2>&1 || code=$?
  echo "$code" > "$out/bundle.exit"
  cat "$out/bundle.log"
  [ "$code" = 0 ] || exit "$code"
  mkdir "$out/rows"
  for name in $(compgen -e); do
    case $name in MALLOC_* | GLIBC_TUNABLES) echo "$name is set"; exit 1;; esac
  done
  { uname -a; ldd --version | sed -n 1p; cat /sys/kernel/mm/transparent_hugepage/enabled; free -k; nproc
    dpkg-query -W sway wl-clipboard wtype gnome-keyring dbus-x11; } > "$out/sway-machine.txt"
  mkdir "$RUNNER_TEMP/sway" "$RUNNER_TEMP/sway/tmp" "$RUNNER_TEMP/sway/home"
  # Short, as the path of a socket has a limit of 107 bytes.
  mkdir -m 700 "$RUNNER_TEMP/run"
  export HOME=$RUNNER_TEMP/sway/home TMPDIR=$RUNNER_TEMP/sway/tmp PROOF_PAYLOADS=$RUNNER_TEMP/sway/payloads XDG_RUNTIME_DIR=$RUNNER_TEMP/run
  python3 -I -B "$kit/fixtures.py" "$PROOF_PAYLOADS" > "$out/sway-fixtures.txt"
  export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share XDG_CACHE_HOME=$HOME/.cache
  mkdir -p "$XDG_CONFIG_HOME/sway" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
  printf 'output * background #406080 solid_color\ndefault_border pixel 1\n' > "$XDG_CONFIG_HOME/sway/config"
  unset DISPLAY WAYLAND_DISPLAY SWAYSOCK DBUS_SESSION_BUS_ADDRESS
  exec dbus-run-session -- bash "$0" inner
fi

ring="" sway_pid=""
cleanup() { [ -z "$sway_pid" ] || kill "$sway_pid" 2>/dev/null || true; [ -z "$ring" ] || kill "$ring" 2>/dev/null || true; }
trap cleanup EXIT
gnome-keyring-daemon --foreground --unlock --components=secrets < <(printf trial) >/dev/null 2>&1 &
ring=$!
gdbus wait --session --timeout 30 org.freedesktop.secrets
export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=sway
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 sway -c "$XDG_CONFIG_HOME/sway/config" > "$out/sway.log" 2>&1 &
sway_pid=$!
socket="" display=""
for _ in $(seq 1 50); do
  for file in "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; do [ ! -S "$file" ] || socket=$file; done
  for file in "$XDG_RUNTIME_DIR"/wayland-*; do [ ! -S "$file" ] || display=$(basename "$file"); done
  [ -z "$socket" ] || [ -z "$display" ] || break
  sleep 0.2
done
if [ -z "$socket" ] || [ -z "$display" ]; then echo "Sway did not start"; exit 1; fi
export SWAYSOCK=$socket WAYLAND_DISPLAY=$display
swaymsg output HEADLESS-1 resolution 1280x800 position 0 0 scale 1

python3 -I -B "$kit/judge.py" plan sway > "$out/sway-plan.txt"
while read -r name _ arm; do
  code=0
  timeout -k 5 120 python3 -I -B "$kit/sway.py" "$out/rows/$name.jsonl" "$out/package/$arm" "$PROOF_PAYLOADS" \
    < /dev/null > "$out/rows/$name.log" 2> "$out/rows/$name.err" || code=$?
  echo "$code" > "$out/rows/$name.exit"
  echo "$name: exit $code"
done < "$out/sway-plan.txt"
