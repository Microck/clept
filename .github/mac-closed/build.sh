#!/bin/bash
# usage: build.sh source|app|clippy|tests|probe|resize. Each once and in this order. Builds the candidate and its tests, and starts no Clept.
# Every stage leaves its real output and exit in evidence/build.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-} ${GITHUB_REF:-}" = "true github-hosted 1 refs/heads/perf/desktop" ] \
  || { echo "Only for GitHub's own machines, on perf/desktop, and once"; exit 1; }
for name in GH_TOKEN GITHUB_TOKEN MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD CLEPT_SIGN_AS APPLE_API_KEY APPLE_API_KEY_ID APPLE_API_ISSUER; do
  [ -z "${!name:-}" ] || { echo "$name is set, and nothing here may have it"; exit 1; }
done
stage=$1 kit=$(cd "$(dirname "$0")" && pwd) out=$GITHUB_WORKSPACE/evidence tree=$RUNNER_TEMP/tree
stages="source app clippy tests probe resize"

if [ "${2:-}" != inner ]; then
  mkdir -p "$out/build" "$out/package"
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

pin() { python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$kit/inputs.json" "$1"; }
hash() { shasum -a 256 "$1" | cut -d' ' -f1; }
same() { [ "$2" = "$3" ] || { echo "$1 is $2 and has to be $3"; exit 1; }; echo "$1: $2"; }
# Of all files as they are in the folder now, also new ones.
is() { local want; want=$(pin "$1"); git add -A; same "$1" "$(git write-tree)" "$want"; }
# usage: test_program <name of the target> <new file>
test_program() {
  local rows; rows=$RUNNER_TEMP/$1.json
  cargo test --release --locked --test "$1" --no-run --message-format=json > "$rows"
  cp "$(python3 -I -c 'import json, sys
found = [row["executable"] for row in map(json.loads, open(sys.argv[1])) if row.get("executable") and row["target"]["name"] == sys.argv[2]]
assert len(found) == 1, found
print(found[0])' "$rows" "$1")" "$2"
  # Only the names. No test runs.
  "$2" --list > "$2.list"
  "$2" --list --ignored > "$2.ignored"
  hash "$2"
}

case $stage in
  source)
    (cd "$kit" && shasum -a 256 -c kit.sha256)
    cd "$GITHUB_WORKSPACE"
    same "this commit" "$(git rev-parse HEAD)" "$GITHUB_SHA"
    same "the tree before it" "$(git rev-parse 'HEAD^^{tree}')" "$(pin base_tree)"
    # Nothing but this kit and the one workflow came with it.
    git diff --name-only HEAD^ HEAD | LC_ALL=C sort > "$RUNNER_TEMP/came"
    { echo .github/workflows/bench.yml; echo .github/mac-closed/kit.sha256; sed 's#^.*  #.github/mac-closed/#' "$kit/kit.sha256"; } | LC_ALL=C sort | diff - "$RUNNER_TEMP/came"
    git worktree add --detach "$tree" HEAD^
    cd "$tree"
    is base_tree
    git apply "$kit/1-v.patch"
    git apply "$kit/2-origin.patch"; is origin_tree
    git apply "$kit/3-product.patch"; is product_tree
    git diff --cached --binary HEAD > "$out/package/source.patch"
    cp "$kit/probe.rs" tests/macos.rs; is probe_tree
    git show "$(pin product_tree):tests/macos.rs" > tests/macos.rs
    cat "$kit/probe.rs" "$kit/resize-part.rs" > tests/resize.rs; is resize_tree
    rm tests/resize.rs; is product_tree
    ;;
  app)
    cd "$tree"
    { sw_vers; echo "image ${ImageOS:-} ${ImageVersion:-}"; uname -mv; xcodebuild -version; xcrun --show-sdk-version; clang --version
      rustc -Vv; cargo -V; blood --version || true; python3 --version; } > "$out/build/machine.txt" 2>&1
    scripts/build-core.sh
    scripts/bundle-macos.sh
    rustc +nightly-2026-12-26 -Vv >> "$out/build/machine.txt"
    codesign -dvvv target/Clept.app > "$out/package/codesign.txt" 2>&1
    grep -qx "Signature=adhoc" "$out/package/codesign.txt"
    (cd target && find Clept.app -type f -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256) > "$out/package/files.sha256"
    tar cf "$out/package/candidate.tar" -C target Clept.app
    [ "$(hash target/Clept.app/Contents/MacOS/clept)" != "$(pin negative_program)" ] || { echo "The candidate is the negative"; exit 1; }
    is product_tree
    ;;
  clippy)
    cd "$tree"
    cargo clippy --release --locked --workspace --all-targets -- -D warnings
    is product_tree
    ;;
  tests)
    cd "$tree"
    # The same three commands as build.yml, in parts so that grade.py reads only what the first one says.
    code=0
    cargo test --release --locked --workspace > "$out/build/units.log" 2> "$out/build/units.err" || code=$?
    echo "$code" > "$out/build/units.exit"
    tail -n 40 "$out/build/units.err"
    python3 -I -B "$kit/grade.py" units "$out/build"
    (cd core && blood test)
    test_program macos "$out/package/permanent-tests"
    python3 -I -B "$kit/grade.py" list "$out/package" permanent
    is product_tree
    ;;
  probe)
    cd "$tree"
    cp "$kit/probe.rs" tests/macos.rs; is probe_tree
    test_program macos "$out/package/probe-tests"
    python3 -I -B "$kit/grade.py" list "$out/package" probe
    ! cmp -s "$out/package/probe-tests" "$out/package/permanent-tests" || { echo "The two test programs are the same"; exit 1; }
    git show "$(pin product_tree):tests/macos.rs" > tests/macos.rs; is product_tree
    ;;
  resize)
    cd "$tree"
    cat "$kit/probe.rs" "$kit/resize-part.rs" > tests/resize.rs; is resize_tree
    test_program resize "$out/package/resize-tests"
    python3 -I -B "$kit/grade.py" list "$out/package" resize
    rm tests/resize.rs; is product_tree
    ;;
  *) echo "Which stage?"; exit 1;;
esac
