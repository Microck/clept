#!/bin/bash
# usage: run.sh <folder of build.sh> <new folder for the evidence>. The one run: the first error ends it, and nothing runs twice.
set -uo pipefail
if [ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-}" != "true github-hosted 1" ]; then
  echo "Only for GitHub's own machines, and once" >&2; exit 1
fi
programs=$(cd "$1" && pwd) || exit 1
mkdir "$2" "$2/logs" "$2/curves" || exit 1
out=$(cd "$2" && pwd)
stop() { echo "STOP: $*" | tee -a "$out/stopped.txt" >&2; exit 1; }
windows() { if command -v cygpath > /dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
ROWS=$(windows "$out/rows.jsonl") CURVES=$(windows "$out/curves"); export ROWS CURVES
hashes() { (cd "$programs" && sha256sum base/clept-window.exe base/clept.exe base/stage.exe b/clept-window.exe b/clept.exe b/stage.exe native.exe); }

# Every condition is asked for by itself. `set -e` once let a busy machine through.
hashes > "$out/before.sha256" || stop "hashing the programs"
cmp -s "$out/before.sha256" "$programs/programs.sha256" || stop "the programs are not those that were built"
free=$(powershell.exe -NoProfile -Command '(Get-CimInstance Win32_OperatingSystem).FreeVirtualMemory' | tr -d '\r') || stop "asking for free memory"
echo "$free" > "$out/free-kib.txt"
[[ "$free" =~ ^[0-9]+$ ]] || stop "free memory is not a number"
[ "$free" -ge 4000000 ] || stop "less than 4 GB of commit is free"
# Windows has another timeout, which only waits.
[[ "$(/usr/bin/timeout --version)" == *GNU* ]] || stop "no GNU timeout"

# step <name> <arm> <program> <test>, with BLOCK from outside. `again` is base once more.
step() {
  local code folder=$2
  if [ "$2" = again ]; then folder=base; fi
  CLEPT_EXE=$(windows "$programs/$folder/clept.exe") ARM=$2 /usr/bin/timeout -k 10 180 "$programs/${3/ARM/$folder}" --ignored --exact "$4" --nocapture --test-threads=1 > "$out/logs/$1.txt" 2>&1
  code=$?
  # A name that matches no test ends with 0 as well.
  if [ $code = 0 ] && ! grep -q "1 passed; 0 failed" "$out/logs/$1.txt"; then code=99; fi
  echo "$1 $code" >> "$out/steps.txt"
  [ $code = 0 ] || stop "$1 ended with $code"
}
step clean base native.exe native_clean
for arm in base b; do
  step "own-$arm" $arm native.exe copies_are_kept_and_put_back
  step "clips-$arm" $arm native.exe native_clips
  step "limits-$arm" $arm native.exe native_limits
done
orders=("base b again" "b again base" "again base b" "base again b" "b base again" "again b base")
export BLOCK
for BLOCK in {1..30}; do
  for arm in ${orders[(BLOCK - 1) % 6]}; do step "stage-$BLOCK-$arm" "$arm" ARM/stage.exe win::formats::stage::native_stage; done
done
for BLOCK in {1..30}; do
  for arm in ${orders[(BLOCK - 1) % 6]}; do step "use-$BLOCK-$arm" "$arm" native.exe native_use; done
done
pairs=("base b" "b base" "base b")
for BLOCK in 1 2 3; do
  for arm in ${pairs[BLOCK - 1]}; do step "curve-$BLOCK-$arm" "$arm" native.exe native_curve; done
done
for arm in base b; do step "room-$arm" $arm native.exe native_room; done
step refuse-base base native.exe native_refuse
step refuse-b b native.exe native_refuse
hashes > "$out/after.sha256" || stop "hashing the programs again"
echo "finished 0" >> "$out/steps.txt"
