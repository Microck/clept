#!/bin/bash
# usage: build.sh source|base|new|driver|bundle. The first four once each and in this order, bundle after a PASS.
# Builds both programs at the same path, one after the other and each from nothing, and then the test program.
# It starts no Clept. Every stage leaves its real output and exit in evidence.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-} ${GITHUB_REF:-}" = "true github-hosted 1 refs/heads/perf/desktop" ] \
  || { echo "Only for GitHub's own machines, on perf/desktop, and once"; exit 1; }
for name in GH_TOKEN GITHUB_TOKEN; do
  [ -z "${!name:-}" ] || { echo "$name is set, and nothing here may have it"; exit 1; }
done
stage=$1 kit=$(cd "$(dirname "$0")" && pwd) out=$GITHUB_WORKSPACE/evidence tree=$RUNNER_TEMP/tree
stages="source base new driver bundle"

if [ "${2:-}" != inner ]; then
  mkdir -p "$out"
  for one in $stages; do
    [ "$one" != "$stage" ] || break
    [ "$(cat "$out/$one.exit" 2>/dev/null)" = 0 ] || { echo "$one has to end well first"; exit 1; }
  done
  [ ! -e "$out/$stage.log" ] || { echo "$stage was started before"; exit 1; }
  code=0
  bash "$0" "$stage" inner > "$out/$stage.log" 2> "$out/$stage.err" || code=$?
  echo "$code" > "$out/$stage.exit"
  tail -n 60 "$out/$stage.err" "$out/$stage.log"
  exit "$code"
fi

pin() { python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$kit/inputs.json" "$1"; }
hash() { sha256sum "$1" | cut -d' ' -f1; }
same() { [ "$2" = "$3" ] || { echo "$1 is $2 and has to be $3"; exit 1; }; echo "$1: $2"; }
# Of all files as they are in the folder now, also new ones.
is() { local want; want=$(pin "$1"); git add -A; same "$1" "$(git write-tree)" "$want"; }

# The source of one build, at the only path where anything is built. usage: make_tree base|new
make_tree() {
  [ ! -e "$tree" ] || { echo "$tree is still there"; exit 1; }
  git -C "$GITHUB_WORKSPACE" worktree add --detach "$tree" HEAD^
  cd "$tree"
  is base_tree
  git apply "$kit/1-v.patch"
  git apply "$kit/2-origin.patch"; is origin_tree
  git apply "$kit/3-product.patch"; is product_tree
  if [ "$1" = new ]; then git apply "$kit/4-restore.patch"; is new_tree; fi
}

# usage: package base|new <name of its tree>
package() {
  local to=$out/package/$1 name
  # The same time for both, and nothing that was built before.
  SOURCE_DATE_EPOCH=$(pin epoch); export SOURCE_DATE_EPOCH
  for name in target core/out core/.blood; do [ ! -e "$name" ] || { echo "$name was built before"; exit 1; }; done
  # Only the hash of it, as a variable such as CARGO_REGISTRY_TOKEN is a secret.
  env | grep -E '^(CARGO|RUST|BLOOD|CC|CXX|CFLAGS|LDFLAGS|LD_|LANG|LC_|MALLOC_|GLIBC_|PATH|HOME|SOURCE_DATE_EPOCH|TMPDIR)' | LC_ALL=C sort | sha256sum > "$out/$1.env.sha256"
  { pwd; rustc -Vv; cargo -V; blood --version || true; "$BLOOD_CC" --version; ld --version | sed -n 1p; } > "$out/$1.tools" 2>&1
  scripts/build-core.sh
  scripts/package-linux.sh
  rustc +nightly-2026-12-26 -Vv >> "$out/$1.tools"
  is "$2"
  mkdir -p "$to"
  cp target/x86_64-unknown-linux-gnu/release/clept target/x86_64-unknown-linux-gnu/release/clept-window "$to"
  # What a user would get has to be the same two files.
  mkdir "$RUNNER_TEMP/unpacked-$1"
  tar xf target/clept-*-linux-x86_64.tar.xz --strip-components=1 -C "$RUNNER_TEMP/unpacked-$1"
  for name in clept clept-window; do cmp "$to/$name" "$RUNNER_TEMP/unpacked-$1/bin/$name"; hash "$to/$name"; done
}

case $stage in
  source)
    (cd "$kit" && sha256sum -c kit.sha256)
    cd "$GITHUB_WORKSPACE"
    same "this commit" "$(git rev-parse HEAD)" "$GITHUB_SHA"
    same "the tree before it" "$(git rev-parse 'HEAD^^{tree}')" "$(pin base_tree)"
    # Nothing but this kit and the one workflow came with it.
    git diff --name-only HEAD^ HEAD | LC_ALL=C sort > "$RUNNER_TEMP/came"
    { echo .github/workflows/bench.yml; echo .github/restore-proof/kit.sha256; sed 's#^.*  #.github/restore-proof/#' "$kit/kit.sha256"; } | LC_ALL=C sort | diff - "$RUNNER_TEMP/came"
    ;;
  base)
    make_tree base
    package base product_tree
    # The next build needs the same path, and must find nothing there.
    cd "$GITHUB_WORKSPACE"
    git worktree move "$tree" "$RUNNER_TEMP/tree-of-base"
    ;;
  new)
    make_tree new
    package new new_tree
    cmp "$out/base.env.sha256" "$out/new.env.sha256"
    cmp "$out/base.tools" "$out/new.tools"
    # Written down before the two are compared, which judge.py does.
    python3 -I - "$kit/inputs.json" "$out" "$(git -C "$RUNNER_TEMP/tree-of-base" write-tree)" "$(git write-tree)" <<'END'
import hashlib, json, os, sys
from pathlib import Path
pins, out = json.loads(Path(sys.argv[1]).read_text()), Path(sys.argv[2])
sha = lambda file: hashlib.sha256(file.read_bytes()).hexdigest()
facts = {
    "commit": os.environ["GITHUB_SHA"], "run": os.environ["GITHUB_RUN_ID"], "attempt": os.environ["GITHUB_RUN_ATTEMPT"],
    "base_tree": pins["base_tree"], "product_tree": sys.argv[3], "new_tree": sys.argv[4],
    "programs": {f"{arm}/{name}": sha(out / "package" / arm / name) for arm in ("base", "new") for name in ("clept", "clept-window")},
}
(out / "bound.json").write_text(json.dumps(facts, indent=1) + "\n")
END
    ;;
  driver)
    cd "$tree"
    cat tests/linux.rs "$kit/proof.rs" > tests/restore_proof.rs; is driver_tree
    rows=$RUNNER_TEMP/tests.json
    cargo test --config .cargo/linux.toml --release --locked --test linux --test restore_proof --no-run --message-format=json > "$rows"
    for name in linux restore_proof; do
      cp "$(python3 -I -c 'import json, sys
found = [row["executable"] for row in map(json.loads, open(sys.argv[1])) if row.get("executable") and row["target"]["name"] == sys.argv[2]]
assert len(found) == 1, found
print(found[0])' "$rows" "$name")" "$RUNNER_TEMP/$name-tests"
      hash "$RUNNER_TEMP/$name-tests"
    done
    # Only the names. No test runs.
    "$RUNNER_TEMP/linux-tests" --list --ignored > "$out/tests.list"
    "$RUNNER_TEMP/restore_proof-tests" --list --ignored | grep -x 'restore_proof: test' > /dev/null
    mv tests/restore_proof.rs "$RUNNER_TEMP"; is new_tree
    ;;
  bundle)
    # For the second job, which gets the hash of this file from the first job itself.
    cd "$out"
    tar cf "$RUNNER_TEMP/bundle.tar" bound.json package
    echo "sha256=$(hash "$RUNNER_TEMP/bundle.tar")" >> "$GITHUB_OUTPUT"
    ;;
  *) echo "Which stage?"; exit 1;;
esac
