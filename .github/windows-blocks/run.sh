#!/bin/bash
# usage: run.sh <folder of build.sh> <new folder for the evidence>. The one run: the first surprise ends it, and nothing runs twice.
set -uo pipefail
if [ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-}" != "true github-hosted 1" ]; then
  echo "Only for GitHub's own machines, and once" >&2; exit 1
fi
programs=$(cd "$1" && pwd) || exit 1
mkdir "$2" "$2/logs" "$2/pictures" || exit 1
out=$(cd "$2" && pwd)
stop() { echo "STOP: $*" | tee -a "$out/stopped.txt" >&2; exit 1; }
windows() { if command -v cygpath > /dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
ROWS=$(windows "$out/rows.jsonl") PICTURES=$(windows "$out/pictures"); export ROWS PICTURES
# What the programs were built from, how each build ended, and their hashes then.
cp "$programs/trees.txt" "$programs/exits.txt" "$programs/programs.sha256" "$out/" || stop "the notes of the build"
hashes() { (cd "$programs" && sha256sum {old,new,same}/clept-window.exe {old,new,same}/clept.exe native.exe); }

# Every condition is asked for by itself. `set -e` once let a busy machine through.
hashes > "$out/before.sha256" || stop "hashing the programs"
cmp -s "$out/before.sha256" "$out/programs.sha256" || stop "the programs are not those that were built"
free=$(powershell.exe -NoProfile -Command '(Get-CimInstance Win32_OperatingSystem).FreeVirtualMemory' | tr -d '\r') || stop "asking for free memory"
echo "$free" > "$out/free-kib.txt"
[[ "$free" =~ ^[0-9]+$ ]] || stop "free memory is not a number"
[ "$free" -ge 6000000 ] || stop "less than 6 GB of commit is free"
# Windows has another timeout, which only waits.
[[ "$(/usr/bin/timeout --version)" == *GNU* ]] || stop "no GNU timeout"

# step <name> <build> <test> [exit code, line that the log must have], with LOOK, PAIR and LIMIT from outside.
step() {
  local code wanted=${4:-0} line=${5:-test result: ok. 1 passed; 0 failed}
  CLEPT_EXE=$(windows "$programs/$2/clept.exe") BUILD=$2 /usr/bin/timeout -k 10 180 "$programs/native.exe" --ignored --exact "$3" --nocapture --test-threads=1 > "$out/logs/$1.txt" 2>&1
  code=$?
  # A name that matches no test ends with 0 as well, and a test may fail for another reason than the one named here.
  if [ $code = "$wanted" ] && ! tr -d '\r' < "$out/logs/$1.txt" | grep -qE "^$line"; then code=99; fi
  echo "$1 $code" >> "$out/steps.txt"
  [ $code = "$wanted" ] || stop "$1 ended with $code"
}
pictures() { (cd "$out/pictures" && sha256sum flat.png dense.png gray.png big.png broken.png); }
step clean old native_clean
step pictures old native_pictures
pictures > "$out/pictures-before.sha256" || stop "the pictures"
for build in old new; do
  step "own-$build" $build copies_are_kept_and_put_back
  step "clips-$build" $build native_clips
  step "kinds-$build" $build native_kinds
done
step big-put old native_big_put
step big-read old native_big_read
for LIMIT in 150000000 300000000; do
  export LIMIT
  for build in old new; do step "refusal-$LIMIT-$build" $build native_refusal; done
done
# The project's own test for this. B ends before it can warn, which refusal-*-old has shown in detail.
step own-refusal-old old native_own_refusal 101 'waited too long for the warning$'
step own-refusal-new new native_own_refusal
for build in old new; do step "busy-$build" $build native_busy; done
for PAIR in 1 2 3 4 5 6 7 8; do
  export PAIR
  for LOOK in flat dense gray big broken text noise; do
    export LOOK
    other=new; [ $LOOK != noise ] || other=same
    if [ $((PAIR % 2)) = 1 ]; then order="old $other"; else order="$other old"; fi
    for build in $order; do step "$PAIR-$LOOK-$build" "$build" native_memory; done
  done
done
hashes > "$out/after.sha256" || stop "hashing the programs again"
pictures > "$out/pictures-after.sha256" || stop "hashing the pictures again"
echo "finished 0" >> "$out/steps.txt"
