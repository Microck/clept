#!/bin/bash
# usage: run.sh <the downloaded zip>. On a disposable machine of GitHub only, and only the first time a run is started.
# Builds nothing and changes no permission. plan.md has the order and the rules, judge.py says what the results mean.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-}" = "true github-hosted" ] || { echo "Only for GitHub's own machines"; exit 1; }
[ "$GITHUB_RUN_ATTEMPT" = 1 ] || { echo "No second attempt"; exit 1; }
kit=$(cd "$(dirname "$0")" && pwd) work=$RUNNER_TEMP/isolation out=$PWD/evidence
mkdir "$work" "$out" "$out/clean" "$out/pairs"
(cd "$kit" && shasum -a 256 keys.py run.sh judge.py plan.md) > "$out/kit.sha256"

check() { echo "$1  $2" | shasum -a 256 -c; }
# In brackets of its own and without ||, or bash would go on after a wrong hash. The log has the seven checks only.
(
  check 94693092ad3fd68f508b2b5e3cfb2f7d04f193717d634169f2171c20c167cb67 "$1"
  unzip -q "$1" -d "$work/package"
  cd "$work"
  check ffa813ec1f5b864184d680fe0bab37d44450d234b402cd76e11a5eeded75021d package/control.tar
  check b4ffad102c4d566e3aa677f041a6cfc7e1dc2a5bb4713325219a46f137dc8254 package/candidate.tar
  check 4daf0099b198842a38af2c3b655ff59e479972134f0a273f9d26480e2b6321e0 package/build.json
  check 43a2b582ebce6260ca5b05fc006188bfde00e50611577cacffe89ece2b4d33ad package/tests
  for arm in control candidate; do
    mkdir "$arm"
    tar xf "package/$arm.tar" -C "$arm"
  done
  check 5ab9c3c6c231c7f3538183d7211f9ba219d5427de140dc90c2d0bb1d48436ad0 control/Clept.app/Contents/MacOS/clept
  check 7870987c66e4dd7a0dff14e4155fd4130ba4e631313d8b45ffe729d826d6cd60 candidate/Clept.app/Contents/MacOS/clept
  chmod +x package/tests
) > "$out/package.log"

python3 - "$out/environment.json" <<'PY'
import ctypes, json, os, platform, subprocess, sys
# Only looks. Nothing here asks for a permission.
graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
allowed = {}
for name, look in {"post": graphics.CGPreflightPostEventAccess, "accessibility": services.AXIsProcessTrusted}.items():
    look.restype = ctypes.c_bool
    allowed[name] = look()
about = {"permissions": allowed, "system": platform.mac_ver()[0], "image": os.environ.get("ImageVersion", ""),
         "python": platform.python_version(), "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
         **{name: os.environ["GITHUB_" + name.upper()] for name in ("run_id", "run_attempt", "sha")}}
json.dump(about, open(sys.argv[1], "w"))
print(about)
assert all(allowed.values()), "INCONCLUSIVE: this machine may not press keys"
PY

chain=$RUNNER_TEMP/isolation.keychain-db password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$chain"
trap 'security delete-keychain "$chain"' EXIT
security unlock-keychain -p "$password" "$chain"
security set-keychain-settings -lut 21600 "$chain"
security list-keychains -d user -s "$chain"
security default-keychain -d user -s "$chain"

# TextEdit's first opening on a new machine is slow. No key is pressed.
: > "$work/first.txt"
open -F -a TextEdit "$work/first.txt"
sleep 8
pkill -x TextEdit || echo "TextEdit was not open"

hashes() { shasum -a 256 "$1/Contents/MacOS/clept" "$work/package/tests"; }
# start <file without its ending> <arm> <clear or leave>. Never fails for what the test says: the judge reads that.
start() {
  local file=$out/$1 app=$work/$2/Clept.app code=0
  # With `clear` this ends the run when something is still held.
  python3 "$kit/keys.py" start "$file" "$3"
  hashes "$app" > "$file.program"
  CLEPT_APP=$app "$work/package/tests" --ignored --exact --nocapture --test-threads=1 each_of_several_items_is_pasted > "$file.log" 2>&1 || code=$?
  # First, so that nothing after it can lose the real exit.
  echo "$code" > "$file.exit"
  python3 "$kit/keys.py" read "$file.after"
  hashes "$app" >> "$file.program"
  echo "$1 $2 $3: $code"
}

at=0
for arm in candidate control control candidate control candidate candidate control; do
  at=$((at + 1))
  start "clean/$at-$arm" $arm clear
done
pair=0
for how in leave clear leave clear leave clear; do
  pair=$((pair + 1))
  start "pairs/$pair-control" control clear
  start "pairs/$pair-candidate" candidate $how
done
touch "$out/done"
