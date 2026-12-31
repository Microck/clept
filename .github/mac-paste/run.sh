#!/bin/bash
# usage: run.sh <the zip of the package, run 52834730291> <the zip of the study program, run 52858270270>. Both as GitHub keeps them. Builds nothing.
# The pilot of contract.md: only the control. On a disposable machine of GitHub only, and only the first time a run is started. Changes no
# permission and never starts anything twice. normal.py says what the results mean.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-}" = "true github-hosted" ] || { echo "Only for GitHub's own machines"; exit 1; }
[ "$GITHUB_RUN_ATTEMPT" = 1 ] || { echo "No second attempt"; exit 1; }
kit=$(cd "$(dirname "$0")" && pwd) work=$RUNNER_TEMP/paste out=$PWD/evidence/0 tests=6493e229da24807a65a6b1354baf7b25ef049133e4b80e05fc7e4662cf5824cd
mkdir "$work"
mkdir -p "$out/launch-services"
(cd "$kit" && shasum -a 256 judge.py keys.py normal.py run.sh watch.py) > "$out/kit.sha256"
cp "$1" "$work/package.zip"
cp "$2" "$work/study.zip"

check() { echo "$1  $2" | shasum -a 256 -c; }
# In brackets of its own and without ||, or bash would go on after a wrong hash.
(
  cd "$work"
  check 533212050f78a6cd357c0cfff14c2bdf539e2c9923bae221389da27bc2c5a828 study.zip
  unzip -q study.zip tests
  check 94693092ad3fd68f508b2b5e3cfb2f7d04f193717d634169f2171c20c167cb67 package.zip
  unzip -q package.zip -d package
  check b4ffad102c4d566e3aa677f041a6cfc7e1dc2a5bb4713325219a46f137dc8254 package/candidate.tar
  check 5b2f4c9251f5b8a5a4a73f8832723729e0920215d15ad8458bd240d9bb9fd0a3 package/receivers.tar
  # The candidate of that run is the control here.
  mkdir control
  tar xf package/candidate.tar -C control
  tar xf package/receivers.tar
  check 7870987c66e4dd7a0dff14e4155fd4130ba4e631313d8b45ffe729d826d6cd60 control/Clept.app/Contents/MacOS/clept
  check 841c2eb9370c8b47588a231301bf9e9ba7c1862f91c848dff811bbb9ce00e422 a.app/Contents/MacOS/receiver
  check 5421d91ac9e6af8f359478eea6b4124343c96d65c50162366e6caf7bf7b8cd86 b.app/Contents/MacOS/receiver
  check "$tests" tests
  chmod +x tests
) > "$out/package.log"

TESTS=$tests python3 - "$out/environment.json" <<'PY'
import ctypes, json, os, platform, subprocess, sys
# Only looks. Nothing here asks for a permission.
graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
allowed = {}
for name, look in {"post": graphics.CGPreflightPostEventAccess, "accessibility": services.AXIsProcessTrusted}.items():
    look.restype = ctypes.c_bool
    allowed[name] = look()
about = {"permissions": allowed, "machine": "0", "system": platform.mac_ver()[0], "image": os.environ.get("ImageVersion", ""),
         "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
         "runner": os.environ["RUNNER_NAME"], "hosted": os.environ["RUNNER_ENVIRONMENT"], "tests": os.environ["TESTS"],
         **{name: os.environ["GITHUB_" + name.upper()] for name in ("run_id", "run_attempt", "sha")}}
with open(sys.argv[1], "w") as file:
    json.dump(about, file)
print(about)
assert all(allowed.values()), "INCONCLUSIVE: this machine may not press keys"
PY

chain=$RUNNER_TEMP/paste.keychain-db password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$chain"
trap 'security delete-keychain "$chain"' EXIT
security unlock-keychain -p "$password" "$chain"
security set-keychain-settings -lut 21600 "$chain"
security list-keychains -d user -s "$chain"
security default-keychain -d user -s "$chain"

app=$work/control/Clept.app
# Of everything that takes part, before and after each start.
hashes() { shasum -a 256 "$app/Contents/MacOS/clept" "$work/tests" "$work/a.app/Contents/MacOS/receiver" "$work/b.app/Contents/MacOS/receiver"; }
# start <file without its ending> <rounds> [setting]. The study leaves its rows and the receivers' own logs beside the file. The keys, the exit and the hashes are written down here and not by the study. Never
# fails for what the study says: the judge reads that.
start() {
  local file=$out/$1 code=0 watcher=
  # Writes down what is held, lets go of Cmd, writes it down again, and ends the run when something is still held.
  python3 "$kit/keys.py" start "$file" clear
  hashes > "$file.program"
  # Only looks, see watch.py. In the timed start nothing runs beside the study.
  if [ "$1" = launch-services/control ]; then python3 "$kit/watch.py" "$file" > "$work/watch.log" 2>&1 & watcher=$!; fi
  env CLEPT_APP="$app" RECEIVERS="$work" STUDY_ARM=control STUDY_SHA="$(head -1 "$file.program" | cut -d' ' -f1)" \
    STUDY_ROUNDS="$2" STUDY_OUT="$file.jsonl" "${@:3}" \
    "$work/tests" --ignored --exact --nocapture --test-threads=1 study::paste_study > "$file.log" 2>&1 || code=$?
  # First, so that nothing after it can lose the real exit.
  echo "$code" > "$file.exit"
  python3 "$kit/keys.py" read "$file.after"
  hashes >> "$file.program"
  # Without its record the start counts as unknown, so its exit is only shown.
  if [ -n "$watcher" ]; then wait "$watcher" || { echo "The watcher ended with $?"; cat "$work/watch.log"; }; fi
  echo "$1: $code"
}
start 1-control 3
# Last, as macOS may ask something then and leave it on the screen.
start launch-services/control 1 STUDY_LAUNCH=open
touch "$out/done"
