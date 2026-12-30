#!/bin/bash
# usage: run.sh trial | checks. On a disposable machine of GitHub only, and only the first time a run is started.
# Changes no permission. Without the ones it needs it stops. It never starts anything twice.
set -euo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] && [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ] || { echo "Only for GitHub's own machines"; exit 1; }
[ "$GITHUB_RUN_ATTEMPT" = 1 ] || { echo "No second attempt"; exit 1; }
part=$1 work=$RUNNER_TEMP/paste out=$PWD/evidence/$1
mkdir -p "$work" "$out"
for arm in control candidate; do
  mkdir "$work/$arm"
  tar xf "package/$arm.tar" -C "$work/$arm"
done
chmod +x package/tests
tar xf package/receivers.tar -C "$work"
export RECEIVERS=$work
cp package/build.json "$out/build.json"
shasum -a 256 package/tests | cut -d' ' -f1 > "$out/tests.sha256"
PYTHONPATH=bench/desktop:bench python3 - "$out/environment.json" <<'PY'
import json, os, platform, subprocess, sys
import packages
allowed = packages.permissions()
about = {"permissions": allowed, "system": platform.mac_ver()[0],
         "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
         **{name: os.environ["GITHUB_" + name.upper()] for name in ("run_id", "run_attempt", "sha")}}
json.dump(about, open(sys.argv[1], "w"))
print(about)
assert allowed["post"] and allowed["accessibility"], "INCONCLUSIVE: this machine may not press keys"
PY

chain=$RUNNER_TEMP/paste.keychain-db password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$chain"
trap 'security delete-keychain "$chain"' EXIT
security unlock-keychain -p "$password" "$chain"
security set-keychain-settings -lut 21600 "$chain"
security list-keychains -d user -s "$chain"
security default-keychain -d user -s "$chain"

# start <file without its ending> <arm> <name of the test> [settings]. One test of one app. Its exit and the hash of the
# app before and after are written down here and not by the test. The judge says what they mean, so this never fails.
start() {
  local file=$out/$1 app=$work/$2/Clept.app code=0
  mkdir -p "$(dirname "$file")"
  shasum -a 256 "$app/Contents/MacOS/clept" > "$file.program"
  env CLEPT_APP="$app" STUDY_ARM="$2" STUDY_SHA="$(cut -d' ' -f1 "$file.program")" STUDY_OUT="$file.jsonl" "${@:4}" \
    package/tests --ignored --exact --nocapture --test-threads=1 "$3" > "$file.log" 2>&1 || code=$?
  echo "$code $3" > "$file.exit"
  shasum -a 256 "$app/Contents/MacOS/clept" >> "$file.program"
  echo "$1 $2 $3: $code"
}
study=release::paste_release
case $part in
  trial)
    at=0
    for arm in control candidate candidate control candidate control control candidate control candidate candidate control; do
      at=$((at + 1))
      start "$(printf %02d $at)-$arm" $arm $study STUDY_PART=batch
    done
    ;;
  checks)
    at=0
    for arm in control candidate candidate control; do
      at=$((at + 1))
      start "usual/$at-$arm" $arm $study STUDY_PART=usual
    done
    for name in each_of_several_items_is_pasted a_picked_item_is_pasted; do
      for arm in control candidate; do start "tests/$name-$arm" $arm $name; done
    done
    # Last, as macOS may ask something then and leave it on the screen.
    for arm in control candidate; do start "normal/$arm" $arm $study STUDY_PART=batch STUDY_LAUNCH=open; done
    ;;
esac
touch "$out/done"
