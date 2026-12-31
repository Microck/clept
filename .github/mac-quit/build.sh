#!/bin/bash
# usage: build.sh source|app|clippy|tests. Each once and in this order. Builds the candidate and its tests, and starts no Clept.
# Every stage leaves its real output and exit in evidence/build.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-} ${GITHUB_REF:-}" = "true github-hosted 1 refs/heads/perf/desktop" ] \
  || { echo "Only for GitHub's own machines, on perf/desktop, and once"; exit 1; }
for name in GH_TOKEN GITHUB_TOKEN MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD CLEPT_SIGN_AS APPLE_API_KEY APPLE_API_KEY_ID APPLE_API_ISSUER; do
  [ -z "${!name:-}" ] || { echo "$name is set, and nothing here may have it"; exit 1; }
done
stage=$1 kit=$(cd "$(dirname "$0")" && pwd) out=$GITHUB_WORKSPACE/evidence tree=$RUNNER_TEMP/tree

if [ "${2:-}" != inner ]; then
  mkdir -p "$out/build" "$out/package"
  for one in source app clippy tests; do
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

pin() { python3 -I -B -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$kit/inputs.json" "$1"; }
hash() { shasum -a 256 "$1" | cut -d' ' -f1; }
same() { [ "$2" = "$3" ] || { echo "$1 is $2 and has to be $3"; exit 1; }; echo "$1: $2"; }
# Of all files as they are in the folder now, also new ones.
is() { local want got; want=$(pin "$1"); git add -A; got=$(git write-tree); same "$1" "$got" "$want"; }

case $stage in
  source)
    (cd "$kit" && shasum -a 256 -c kit.sha256)
    cd "$GITHUB_WORKSPACE"
    same "this commit" "$(git rev-parse HEAD)" "$GITHUB_SHA"
    same "the tree before it" "$(git rev-parse 'HEAD^^{tree}')" "$(pin base_tree)"
    # Nothing but this kit and the one workflow came with it.
    git diff --name-only HEAD^ HEAD | LC_ALL=C sort > "$RUNNER_TEMP/came"
    { echo .github/workflows/bench.yml; echo .github/mac-quit/kit.sha256; sed 's#^.*  #.github/mac-quit/#' "$kit/kit.sha256"; } | LC_ALL=C sort | diff - "$RUNNER_TEMP/came"
    git worktree add --detach "$tree" HEAD^
    cd "$tree"
    is base_tree
    git apply "$kit/1-source.patch"; is old_tree
    git apply "$kit/2-quit.patch"; is candidate_tree
    ;;
  app)
    cd "$tree"
    { sw_vers; echo "image ${ImageOS:-} ${ImageVersion:-}"; uname -mv; xcodebuild -version; xcrun --show-sdk-version; clang --version
      rustc -Vv; cargo -V; blood --version || true; python3 --version; } > "$out/build/machine.txt" 2>&1
    scripts/build-core.sh
    scripts/bundle-macos.sh
    codesign -dvvv target/Clept.app > "$out/package/codesign.txt" 2>&1
    grep -qx "Signature=adhoc" "$out/package/codesign.txt"
    (cd target && find Clept.app -type f -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256) > "$out/package/files.sha256"
    tar cf "$out/package/candidate.tar" -C target Clept.app
    [ "$(hash target/Clept.app/Contents/MacOS/clept)" != "$(hash "$RUNNER_TEMP/quit/old/Clept.app/Contents/MacOS/clept")" ] || { echo "The candidate is the old one"; exit 1; }
    is candidate_tree
    ;;
  clippy)
    cd "$tree"
    cargo clippy --release --locked --workspace --all-targets -- -D warnings
    is candidate_tree
    ;;
  tests)
    cd "$tree"
    # The same commands as build.yml, in parts so that judge.py reads only what the first one says.
    code=0
    cargo test --release --locked --workspace > "$out/build/units.log" 2> "$out/build/units.err" || code=$?
    echo "$code" > "$out/build/units.exit"
    tail -n 40 "$out/build/units.err"
    python3 -I -B "$kit/judge.py" units "$out/build"
    (cd core && blood test)
    cargo test --release --locked --test macos --no-run --message-format=json > "$RUNNER_TEMP/macos.json"
    built=$(python3 -I -B -c 'import json, sys
found = [row["executable"] for row in map(json.loads, open(sys.argv[1])) if row.get("executable") and row["target"]["name"] == "macos"]
assert len(found) == 1, found
print(found[0])' "$RUNNER_TEMP/macos.json")
    cp "$built" "$out/package/tests"
    # Only the names. No test runs.
    "$out/package/tests" --list > "$out/package/tests.list"
    "$out/package/tests" --list --ignored > "$out/package/tests.ignored"
    python3 -I -B "$kit/judge.py" list "$out/package"
    is candidate_tree
    ;;
  *) echo "Which stage?"; exit 1;;
esac
