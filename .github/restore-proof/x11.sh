#!/bin/bash
# Runs every row of job 1 once, in the order of judge.py, and then the product's own X11 tests on new.
# A row that fails stops nothing and is never repeated. judge.py decides.
set -euo pipefail
kit=$(cd "$(dirname "$0")" && pwd) out=$GITHUB_WORKSPACE/evidence

if [ "${1:-}" != inner ]; then
  [ "${GITHUB_ACTIONS:-} ${GITHUB_RUN_ATTEMPT:-}" = "true 1" ] || { echo "Only for GitHub's own machines, and once"; exit 1; }
  mkdir "$out/rows"
  for name in $(compgen -e); do
    case $name in MALLOC_* | GLIBC_TUNABLES) echo "$name is set"; exit 1;; esac
  done
  { uname -a; ldd --version | sed -n 1p; cat /sys/kernel/mm/transparent_hugepage/enabled; free -k; nproc
    dpkg-query -W xvfb openbox gnome-keyring dbus-x11 mousepad; } > "$out/x11-machine.txt"
  # D-Bus starts services with its own environment, so they get the same disposable home as the rows.
  mkdir "$RUNNER_TEMP/x11" "$RUNNER_TEMP/x11/tmp" "$RUNNER_TEMP/x11/home"
  export HOME=$RUNNER_TEMP/x11/home TMPDIR=$RUNNER_TEMP/x11/tmp PROOF_PAYLOADS=$RUNNER_TEMP/x11/payloads
  python3 -I -B "$kit/fixtures.py" "$PROOF_PAYLOADS" > "$out/x11-fixtures.txt"
  export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share XDG_CACHE_HOME=$HOME/.cache XDG_RUNTIME_DIR=$HOME/run
  mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- bash "$0" inner
fi

ring="" wm=""
cleanup() { [ -z "$ring" ] || kill "$ring" 2>/dev/null || true; [ -z "$wm" ] || kill "$wm" 2>/dev/null || true; }
trap cleanup EXIT
gnome-keyring-daemon --foreground --unlock --components=secrets < <(printf trial) >/dev/null &
ring=$!
gdbus wait --session --timeout 30 org.freedesktop.secrets
openbox >/dev/null 2>&1 &
wm=$!
sleep 1

python3 -I -B "$kit/judge.py" plan x11 > "$out/x11-plan.txt"
while read -r name row arm; do
  # Far over what a sound row needs, and not a gate.
  code=0 limit=60
  [ "$row" != readers ] || limit=150
  CLEPT_BIN="$out/package/$arm" PROOF_ROW="$row" PROOF_OUT="$out/rows/$name.jsonl" timeout -k 5 "$limit" \
    "$RUNNER_TEMP/restore_proof-tests" --ignored --exact restore_proof --nocapture --test-threads=1 \
    < /dev/null > "$out/rows/$name.log" 2> "$out/rows/$name.err" || code=$?
  echo "$code" > "$out/rows/$name.exit"
  echo "$name: exit $code"
done < "$out/x11-plan.txt"

code=0
CLEPT_BIN="$out/package/new" timeout -k 5 300 "$RUNNER_TEMP/linux-tests" --ignored --nocapture --test-threads=1 \
  < /dev/null > "$out/tests.log" 2> "$out/tests.err" || code=$?
echo "$code" > "$out/tests.exit"
echo "existing tests: exit $code"
