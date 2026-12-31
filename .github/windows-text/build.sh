#!/bin/bash
# usage: build.sh <new folder>. Checks both arms, and makes their programs and the test programs. Starts no Clept:
# what presses keys or takes the clipboard is ignored by `cargo test`.
set -uo pipefail
stop() { echo "STOP: $*" | tee -a "${out:-.}/stopped.txt" >&2; exit 1; }
if [ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-}" != "true github-hosted 1" ]; then
  echo "Only for GitHub's own machines, and once" >&2; exit 1
fi
mkdir "$1" "$1/base" "$1/b" "$1/logs" || exit 1
out=$(cd "$1" && pwd)
kit=$(cd "$(dirname "$0")" && pwd) || stop kit
trees=$(cygpath -u "$RUNNER_TEMP")/text || stop "the folder for the trees"
target=x86_64-pc-windows-msvc nightly=nightly-2026-12-26
# The commit before the kit was added, the product under test, the old code with the new tests, and the new code.
start=d59468f28efa171bc0bf4d862ddcb6b0bbe06f20 product=c23e05f8d1b787077ec44460a036ceea0f6c6682
base=6f862a6a24735391dadfe72463e0127c1a8fc35a b=72482e5ece68f29116f0670f6d2f4d5af110fc1e
# The same with stage.rs, and base with native.rs too. No program is built from these.
base_stage=75aa54a0831e3be8acbcdf7bbc23951fa1256f34 b_stage=761b97f0199066fc62954212f735af40c013cd9d
base_native=4db517b4c9b7fa10047aeb06a869960ec6d44b1e

(cd "$kit" && sha256sum -c kit.sha256) || stop "the kit is not the reviewed one"
cp "$kit/kit.sha256" "$out/" || stop copy
git fetch --depth=2 origin "$GITHUB_SHA" || stop fetch
[ "$(git rev-parse "$GITHUB_SHA^^{tree}")" = $start ] || stop "the commit before the kit has another tree"
rustup toolchain install $nightly --profile minimal -c rust-src --no-self-update || stop nightly
mkdir "$trees" || stop "the folder for the trees is there already"

# Of all files as they are in the folder now, also new ones. What git ignores is only what the builds make.
is() {
  local others
  git add -A || stop "git add"
  git status --porcelain --ignored > "$out/status.txt" || stop "git status"
  others=$(grep '^!!' "$out/status.txt" | tr -d '\r' | grep -vxE '!! (target|core/out|core/\.blood)/')
  [ -z "$others" ] || stop "$1: files that git ignores: $others"
  [ "$(git write-tree)" = "$2" ] || stop "$1 has to be $2"
  echo "$2  $1" | tee -a "$out/trees.txt"
}
# check <arm> <name> <command>: the command's own exit code goes to checks.txt, and the first that is not 0 is the last.
check() {
  local code arm=$1 name=$2; shift 2
  "$@" > "$out/logs/$name-$arm.txt" 2>&1
  code=$?
  echo "$name $arm $code" | tee -a "$out/checks.txt"
  [ $code = 0 ] || { tail -n 60 "$out/logs/$name-$arm.txt"; stop "$name of $arm ended with $code"; }
}
# The one test program that cargo names for this target. Its folder has others beside it.
program() {
  python -c '
import json, sys
found = [m["executable"] for m in map(json.loads, open(sys.argv[1], encoding="utf-8"))
         if m["reason"] == "compiler-artifact" and m["profile"]["test"] and m["executable"] and m["target"]["kind"] == [sys.argv[2]] and m["target"]["name"] == sys.argv[3]]
assert len(found) == 1, found
print(found[0])' "$1" "$2" "$3" | tr -d '\r'
}
# As in scripts/package-windows.ps1.
# No argument here is a path, so Git Bash must leave them all as they are.
product() {
  MSYS2_ARG_CONV_EXCL='*' cargo +$nightly build --release --locked --target $target -p clept -p clept-window -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size \
    --config "target.$target.rustflags=[\"-Cpanic=immediate-abort\",\"-Zunstable-options\",\"-Zlocation-detail=none\"]"
}
stage() { cargo test --release --locked --bin clept --no-run --message-format=json > "$out/logs/stage-$1.json"; }
native() { cargo test --release --locked --test native --no-run --message-format=json > "$out/logs/native.json"; }

# arm <name> <its tree> <the same with the diagnostic>: in the folder of that name, with a target folder of its own.
arm() {
  local exe
  git worktree add --detach "$trees/$1" "$GITHUB_SHA^" || stop worktree
  cd "$trees/$1" || stop tree
  is "$1: start" $start
  git apply "$kit/product.patch" || stop "product.patch"; is "$1: product" $product
  git apply "$kit/tests.patch" || stop "tests.patch"; is "$1: with the new tests" $base
  if [ "$1" = b ]; then git apply "$kit/text.patch" || stop "text.patch"; is "b: with the new code" $b; fi
  rustup toolchain install --no-self-update || stop toolchain
  { echo "image ${ImageOS:-} ${ImageVersion:-}"; rustc -Vv; rustc +$nightly -Vv; cargo -V; } > "$out/machine.txt" 2>&1
  check "$1" core scripts/build-core.sh
  check "$1" clippy cargo clippy --release --locked --workspace --all-targets -- -D warnings
  check "$1" test cargo test --release --locked --workspace
  check "$1" product product
  cp target/$target/release/clept.exe "$out/$1/" || stop copy
  sha256sum target/$target/release/clept-window.exe | sed "s/ .*/  $1/" >> "$out/windows-of-each.txt" || stop hash
  is "$1: after the programs" "$2"
  # The diagnostic. No program is built after this.
  cat "$kit/stage.rs" >> src/win/formats.rs || stop "stage.rs"
  is "$1: with the diagnostic" "$3"
  check "$1" stage stage "$1"
  is "$1: after the diagnostic" "$3"
  exe=$(program "$out/logs/stage-$1.json" bin clept) || stop "the diagnostic program"
  cp "$(cygpath -u "$exe")" "$out/$1/stage.exe" || stop copy
}
arm base $base $base_stage
cat tests/windows.rs "$kit/native.rs" > tests/native.rs || stop test
is "base: with the test program" $base_native
check base native native
is "base: after the test program" $base_native
exe=$(program "$out/logs/native.json" test native) || stop "the test program"
cp "$(cygpath -u "$exe")" "$out/native.exe" || stop copy
# The patch does not touch the window, so both arms get the same file.
cp "$trees/base/target/$target/release/clept-window.exe" "$out/base/" || stop copy
arm b $b $b_stage
cp "$out/base/clept-window.exe" "$out/b/" || stop copy
cmp -s "$out/base/clept.exe" "$out/b/clept.exe" && stop "both programs are the same"
cmp -s "$out/base/stage.exe" "$out/b/stage.exe" && stop "both diagnostics are the same"
# In the order of run.sh, which compares the two lists.
(cd "$out" && sha256sum base/clept-window.exe base/clept.exe base/stage.exe b/clept-window.exe b/clept.exe b/stage.exe native.exe) > "$out/programs.sha256" || stop hash
cat "$out/programs.sha256"
