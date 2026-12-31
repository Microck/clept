#!/bin/bash
# usage: build.sh source|core|clippy|tests|controls|trial. Each once and in this order. Every stage leaves its real output and exit in evidence/build.
# Clippy and the tests see the corrected product as it is. Only after them the trial and the controls are put on it.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-} ${GITHUB_REF:-}" = "true github-hosted 1 refs/heads/perf/desktop" ] \
  || { echo "Only for GitHub's own machines, on perf/desktop, and once"; exit 1; }
for name in GH_TOKEN GITHUB_TOKEN MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD CLEPT_SIGN_AS APPLE_API_KEY APPLE_API_KEY_ID APPLE_API_ISSUER; do
  [ -z "${!name:-}" ] || { echo "$name is set, and nothing here may have it"; exit 1; }
done
stage=$1 kit=$(cd "$(dirname "$0")" && pwd) out=$GITHUB_WORKSPACE/evidence tree=$RUNNER_TEMP/tree
stages="source core clippy tests controls trial"

if [ "${2:-}" != inner ]; then
  mkdir -p "$out/build" "$out/units" "$out/programs"
  # Whatever stops the job, the evidence never lacks a verdict. Only prove.py writes another, at its end.
  [ -e "$out/verdict.txt" ] || echo "INCONCLUSIVE: the job did not come to its end" > "$out/verdict.txt"
  for one in $stages; do
    [ "$one" != "$stage" ] || break
    [ "$(cat "$out/build/$one.exit" 2>/dev/null)" = 0 ] || { echo "$one has to end well first"; exit 1; }
  done
  [ ! -e "$out/build/$stage.log" ] || { echo "$stage was started before"; exit 1; }
  code=0
  bash "$0" "$stage" inner > "$out/build/$stage.log" 2> "$out/build/$stage.err" || code=$?
  echo "$code" > "$out/build/$stage.exit"
  tail -n 60 "$out/build/$stage.err" "$out/build/$stage.log"
  exit "$code"
fi

pin() { python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["trees"][sys.argv[2]])' "$kit/inputs.json" "$1"; }
same() { [ "$2" = "$3" ] || { echo "$1 is $2 and has to be $3"; exit 1; }; echo "$1: $2"; }
# Of all files as they are in the folder now, also new ones.
is() { local want; want=$(pin "$1"); git add -A; same "$1" "$(git write-tree)" "$want"; }
# usage: cargo_program <kind of target> <new file> <what cargo builds...>
cargo_program() {
  local kind=$1 to=$2 rows=$RUNNER_TEMP/rows.json
  shift 2
  cargo "$@" --release --locked --message-format=json > "$rows"
  cp "$(python3 -I -c 'import json, sys
found = [row["executable"] for row in map(json.loads, open(sys.argv[1])) if row.get("executable") and row["target"]["kind"] == [sys.argv[2]]]
assert len(found) == 1, found
print(found[0])' "$rows" "$kind")" "$to"
  # The judge compares it with what ran.
  (cd "$out/programs" && shasum -a 256 "$(basename "$to")") | tee -a "$out/build/programs.sha256"
}
# The product's own test alone, on whatever product is in the folder. It has a pasteboard of its own.
unit() {
  cargo_program lib "$out/programs/units-$1" test --lib --no-run
  local code=0
  env -u RUST_BACKTRACE "$out/programs/units-$1" --exact --nocapture --test-threads=1 mac::clipboard::what_was_there_when_pause_ended_stays_out_and_the_next_copy_goes_in \
    > "$out/units/$1.stdout" 2> "$out/units/$1.stderr" || code=$?
  echo "$code" > "$out/units/$1.exit"
}

case $stage in
  source)
    (cd "$kit" && shasum -a 256 -c kit.sha256)
    cd "$GITHUB_WORKSPACE"
    same "this commit" "$(git rev-parse HEAD)" "$GITHUB_SHA"
    same "the tree before it" "$(git rev-parse 'HEAD^^{tree}')" "$(pin base)"
    # Nothing but this kit and the one workflow came with it.
    git diff --name-only HEAD^ HEAD | LC_ALL=C sort > "$RUNNER_TEMP/came"
    { echo .github/workflows/bench.yml; echo .github/mac-pause/kit.sha256; sed 's#^.*  #.github/mac-pause/#' "$kit/kit.sha256"; } | LC_ALL=C sort | diff - "$RUNNER_TEMP/came"
    git worktree add --detach "$tree" HEAD^
    cd "$tree"
    is base
    git apply "$kit/1-picker.patch"; is picker
    git apply "$kit/2-pause.patch"; is old-product
    git apply "$kit/3-correction.patch"; is corrected
    git apply "$kit/4-start.patch"; is product
    ;;
  core)
    cd "$tree"
    { sw_vers; echo "image ${ImageOS:-} ${ImageVersion:-}"; uname -mv; xcodebuild -version; xcrun --show-sdk-version; rustc -Vv; cargo -V; python3 --version; } \
      > "$out/build/machine.txt" 2>&1
    scripts/build-core.sh
    is product
    ;;
  clippy)
    cd "$tree"
    cargo clippy --release --locked --workspace --all-targets -- -D warnings
    is product
    ;;
  tests)
    cd "$tree"
    # The same commands as build.yml.
    code=0
    cargo test --release --locked --workspace > "$out/build/units.log" 2> "$out/build/units.err" || code=$?
    echo "$code" > "$out/build/units.exit"
    tail -n 40 "$out/build/units.err"
    [ "$code" = 0 ]
    (cd core && blood test)
    is product
    ;;
  controls)
    cd "$tree"
    unit product
    for name in $(python3 -I -c 'import json, sys; print(*json.load(open(sys.argv[1]))["units"])' "$kit/inputs.json"); do
      [ "$name" != old ] || { git apply -R "$kit/4-start.patch"; git apply -R "$kit/3-correction.patch"; is old-product; }
      git apply "$kit/control-$name.patch"; is "$name"
      unit "$name"
      git apply -R "$kit/control-$name.patch"
      [ "$name" != old ] || { git apply "$kit/3-correction.patch"; git apply "$kit/4-start.patch"; }
      is product
    done
    ;;
  trial)
    cd "$tree"
    git apply "$kit/trial.patch"; is trial
    cargo_program example "$out/programs/trial-product" build --example pause-trial
    for name in $(python3 -I -c 'import json, sys; print(*json.load(open(sys.argv[1]))["trials"])' "$kit/inputs.json"); do
      git apply "$kit/control-$name.patch"; is "trial-$name"
      cargo_program example "$out/programs/trial-$name" build --example pause-trial
      git apply -R "$kit/control-$name.patch"
    done
    is trial
    git apply -R "$kit/trial.patch"; is product
    ;;
  *) echo "Which stage?"; exit 1;;
esac
