#!/bin/bash
# usage: run.sh batch | pilot | study <number of the machine> | tests. On a disposable machine of GitHub only.
# Changes no permission. Without the ones it needs it stops.
set -euo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] && [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ] || { echo "Only for GitHub's own machines"; exit 1; }
mode=$1 machine=${2:-0} work=$RUNNER_TEMP/paste out=$PWD/evidence/${2:-$1}
mkdir -p "$work" "$out"
for app in package/c*.tar; do
  arm=$(basename "$app" .tar)
  mkdir "$work/$arm"
  tar xf "$app" -C "$work/$arm"
done
chmod +x package/*-tests
tar xf package/receivers.tar -C "$work"
export RECEIVERS=$work
cat package/*.sha256 > "$out/programs.sha256"
PYTHONPATH=bench/desktop:bench python3 - "$out/environment.json" <<'PY'
import json, platform, subprocess, sys
import packages
allowed = packages.permissions()
about = {"permissions": allowed, "system": platform.mac_ver()[0],
         "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip()}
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

# One test of a program, which has to have run: a name that matches nothing also ends with 0.
passed() { # log, program, name of the test
  local code=0
  "$2" --ignored --exact --nocapture --test-threads=1 "$3" > "$1" 2>&1 || code=$?
  # Kept, as a program can say that all is well and still end with an error.
  echo "$code $3" > "${1%.log}.exit"
  [ $code = 0 ] || return 1
  grep -q '^test result: ok\. 1 passed; 0 failed' "$1"
}
start() ( # file without its ending, arm, rounds, and perhaps one more setting
  app=$work/$2/Clept.app
  sha=$(shasum -a 256 "$app/Contents/MacOS/clept")
  # By this script and not by the study, which says itself what it ran.
  echo "$sha" > "$1.program"
  export CLEPT_APP=$app STUDY_ARM=$2 STUDY_ROUNDS=$3 STUDY_OUT=$1.jsonl STUDY_SHA=${sha%% *} "${@:4}"
  passed "$1.log" package/study-tests "study::${STUDY:-paste_study}" || { tail -n 30 "$1.log"; exit 1; }
)
block() { start "$out/$1-$2" "$2" "$3"; }
# As the user starts it. Never mixed with the times of the blocks. The judge says what a failure means.
normal() {
  mkdir -p "$out/launch-services"
  start "$out/launch-services/$1" "$1" 1 STUDY_LAUNCH=open || echo "Launch Services, $1: did not finish"
}
case $mode in
  batch)
    # Only the shipped build. Its rules are in batch.py and plan.md, and have nothing to do with the pilot.
    # The judge also reads a run that failed, but that never ends with 0.
    failed=0
    STUDY=cmd_held start "$out/batch" control 6 || failed=1
    python3 -I .github/mac-paste/batch.py "$out" || failed=1
    exit $failed
    ;;
  pilot)
    # Only the shipped build, so that no result of the candidate is known when the check is mended.
    block 1 control 3
    touch "$out/done"
    normal control
    python3 -I .github/mac-paste/judge.py pilot evidence
    ;;
  study)
    order=(control candidate candidate control)
    ((machine % 2)) && order=(candidate control control candidate)
    for at in 0 1 2 3; do block "$((at + 1))" "${order[at]}" 8; done
    touch "$out/done"
    normal control
    normal candidate
    ;;
  tests)
    # The tests of the repository. The control runs the unchanged ones of its commit.
    failed=0
    check() { # tests, arm, name of the test
      local ended=passed
      CLEPT_APP=$work/$2/Clept.app passed "$out/$1-tests-$2-$3.log" "package/$1-tests" "$3" || ended=failed
      echo "$1 $2 $3 $ended" | tee -a "$out/tests.txt"
      [ $ended = passed ] || [ "$2" = control ] || failed=1
    }
    check control control a_picked_item_is_pasted
    check candidate control a_picked_item_is_pasted
    check candidate candidate a_picked_item_is_pasted
    for name in quick_copies_after_an_image_stay_in_order search_after_a_pause_picks_the_filtered_row \
      copies_are_kept_and_put_back a_history_in_memory_leaves_no_file saved_clips_prepare_a_hidden_picker_that_exits_when_unused \
      the_prepared_picker_accepts_keys_on_first_open the_shortcut_reopens_after_the_hidden_window_exits \
      losing_the_picker_during_recording_restores_the_shortcut; do
      check candidate candidate "$name"
    done
    exit $failed
    ;;
esac
