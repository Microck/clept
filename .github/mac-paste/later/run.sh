#!/bin/bash
# usage: run.sh <1 to 6, or tests> <the zip of the package, run 52834730291> <the zip of the study program, run 52858270270> <the zip of the candidate>
# All zips as GitHub keeps them. Builds nothing. One machine of the study, or the one for the tests of the repository. On a disposable machine of
# GitHub only, and only the first time a run is started. Changes no permission and never starts anything twice. study.py says what the results mean.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-}" = "true github-hosted" ] || { echo "Only for GitHub's own machines"; exit 1; }
[ "$GITHUB_RUN_ATTEMPT" = 1 ] || { echo "No second attempt"; exit 1; }
here=$(cd "$(dirname "$0")" && pwd) kit=$(cd "$(dirname "$0")/../pilot" && pwd) work=$RUNNER_TEMP/paste tests=6493e229da24807a65a6b1354baf7b25ef049133e4b80e05fc7e4662cf5824cd
# Of the one build of tree 8498f035. The same four are in study.py.
candidate_zip=cb8de5593d464a6937769578743312ae26c5eec37f0d9d143520fd15c703d22f
candidate_tar=53e1a2b26b273bfe245db3d6301ed2640dedd7d5ef0190982f0c3389f2ec9158
candidate=f9883a5bc24740af0cefb39093aac9df6990d955207034cf82f1c7e9988ff270
candidate_tests=75435308ec66459f0bbccb6383bd7697ac6e78f5fed867d2418f75d76ec9c5fa
machine=$1
case $machine in
  # The folder of the tests may hold nothing but the tests.
  tests) out=$PWD/evidence/tests about=$PWD/evidence/tests-machine; mkdir -p "$out" "$about";;
  [1-6]) out=$PWD/evidence/machines/$machine about=$out; mkdir -p "$out/launch-services";;
  *) echo "Which machine?"; exit 1;;
esac
mkdir "$work"
(cd "$kit" && shasum -a 256 judge.py keys.py normal.py run.sh watch.py; cd "$here" && shasum -a 256 rules.py run.sh study.py) > "$about/kit.sha256"
cp "$2" "$work/package.zip"
cp "$3" "$work/study.zip"
cp "$4" "$work/candidate.zip"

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
) > "$about/package.log"
# By itself, as the frozen list above has no place for it. What each machine had is written down below.
(
  cd "$work"
  check "$candidate_zip" candidate.zip
  unzip -q candidate.zip -d candidate-package
  check "$candidate_tar" candidate-package/candidate.tar
  mkdir candidate
  tar xf candidate-package/candidate.tar -C candidate
  check "$candidate" candidate/Clept.app/Contents/MacOS/clept
  mv candidate-package/tests candidate-tests
  check "$candidate_tests" candidate-tests
  chmod +x candidate-tests
)
hash() { shasum -a 256 "$1" | cut -d' ' -f1; }
had="$(hash "$work/candidate.zip") $(hash "$work/candidate-package/candidate.tar") $(hash "$work/candidate/Clept.app/Contents/MacOS/clept") $(hash "$work/candidate-tests")"

HAD=$had MACHINE=$machine TESTS=$tests python3 - "$about/environment.json" <<'PY'
import ctypes, json, os, platform, subprocess, sys
# Only looks. Nothing here asks for a permission.
graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
allowed = {}
for name, look in {"post": graphics.CGPreflightPostEventAccess, "accessibility": services.AXIsProcessTrusted}.items():
    look.restype = ctypes.c_bool
    allowed[name] = look()
about = {"permissions": allowed, "machine": os.environ["MACHINE"], "system": platform.mac_ver()[0], "image": os.environ.get("ImageVersion", ""),
         "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
         "runner": os.environ["RUNNER_NAME"], "hosted": os.environ["RUNNER_ENVIRONMENT"], "tests": os.environ["TESTS"],
         "package": dict(zip(("candidate.zip", "candidate.tar", "candidate", "candidate-tests"), os.environ["HAD"].split())),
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

# start <file without its ending> <control or candidate> <program> <name of the test> [setting]. The keys, the exit and the hashes are written down
# here and not by the program. Never fails for what a test says: the judge reads that.
start() {
  local file=$out/$1 app=$work/$2/Clept.app program=$3 code=0 watcher=
  local parts=("$app/Contents/MacOS/clept" "$program")
  # The study leaves its rows and the receivers' own logs beside the file.
  [ "$4" != study::paste_study ] || parts+=("$work/a.app/Contents/MacOS/receiver" "$work/b.app/Contents/MacOS/receiver")
  # Writes down what is held, lets go of Cmd, writes it down again, and ends the run when something is still held.
  python3 "$kit/keys.py" start "$file" clear
  # Of everything that takes part, before and after each start.
  shasum -a 256 "${parts[@]}" > "$file.program"
  # Only looks, see watch.py. In a timed start nothing runs beside the study.
  case $1 in launch-services/*) python3 "$kit/watch.py" "$file" > "$work/watch.log" 2>&1 & watcher=$!;; esac
  env CLEPT_APP="$app" "${@:5}" "$program" --ignored --exact --nocapture --test-threads=1 "$4" > "$file.log" 2>&1 || code=$?
  # First, so that nothing after it can lose the real exit.
  echo "$code" > "$file.exit"
  python3 "$kit/keys.py" read "$file.after"
  shasum -a 256 "${parts[@]}" >> "$file.program"
  # Without its record the start counts as unknown, so its exit is only shown.
  if [ -n "$watcher" ]; then wait "$watcher" || { echo "The watcher ended with $?"; cat "$work/watch.log"; }; fi
  echo "$1 $2 $4: $code"
}
# study <file without its ending> <arm> <rounds> [setting]
study() {
  start "$1" "$2" "$work/tests" study::paste_study RECEIVERS="$work" STUDY_ARM="$2" STUDY_SHA="$(hash "$work/$2/Clept.app/Contents/MacOS/clept")" \
    STUDY_ROUNDS="$3" STUDY_OUT="$out/$1.jsonl" "${@:4}"
}
if [ "$machine" = tests ]; then
  # The list of rules.py, in its order: number, build, whose tests, name.
  python3 -c 'import runpy, sys
for at, (whose, arm, test) in enumerate(runpy.run_path(sys.argv[1])["TESTS"], 1): print(f"{at:02}", arm, whose, test)' "$here/rules.py" > "$work/list"
  while read -r at arm whose test <&3; do
    program=$work/tests
    [ "$whose" = control ] || program=$work/candidate-tests
    start "$at" "$arm" "$program" "$test"
  done 3< "$work/list"
else
  order="control candidate candidate control"
  [ $((machine % 2)) = 0 ] || order="candidate control control candidate"
  at=0
  for arm in $order; do
    at=$((at + 1))
    study "$at-$arm" "$arm" 8
  done
  # Last, as macOS may ask something then and leave it on the screen.
  for arm in control candidate; do study "launch-services/$arm" "$arm" 1 STUDY_LAUNCH=open; done
fi
touch "$out/done"
