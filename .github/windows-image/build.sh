#!/bin/bash
# usage: build.sh <new folder>. Makes the two programs and the one test program. Starts no Clept.
set -uo pipefail
stop() { echo "STOP: $*" >&2; exit 1; }
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-}" = "true github-hosted 1" ] || stop "only for GitHub's own machines, and once"
kit=$(cd "$(dirname "$0")" && pwd) || stop kit
tree=$(cygpath -u "$RUNNER_TEMP")/tree
base_tree=d59468f28efa171bc0bf4d862ddcb6b0bbe06f20 b_tree=6d6a7913e92bce15cf369bafdc989203c48030be
target=x86_64-pc-windows-msvc nightly=nightly-2026-12-26
mkdir "$1" "$1/base" "$1/b" || stop "the folder is there already"
out=$(cd "$1" && pwd)
(cd "$kit" && sha256sum -c kit.sha256) || stop "the kit is not the reviewed one"
cp "$kit/kit.sha256" "$out/" || stop copy
# The commit before the kit was added. Its tree is what counts.
git fetch --depth=2 origin "$GITHUB_SHA" || stop fetch
[ "$(git rev-parse "$GITHUB_SHA^^{tree}")" = $base_tree ] || stop "the commit before the kit has another tree"
git worktree add --detach "$tree" "$GITHUB_SHA^" || stop worktree
cd "$tree" || stop tree
# Of all files as they are in the folder now, also new ones.
is() {
  git add -A || stop "git add"
  [ "$(git write-tree)" = "$2" ] || stop "$1 has to be $2"
  echo "$2  $1" | tee -a "$out/trees.txt"
}
is base $base_tree
git apply "$kit/b.patch" || stop patch; is b $b_tree
git apply -R "$kit/b.patch" || stop unpatch; is "base again" $base_tree

rustup toolchain install --no-self-update || stop toolchain
rustup toolchain install $nightly --profile minimal -c rust-src --no-self-update || stop nightly
{ echo "image ${ImageOS:-} ${ImageVersion:-}"; rustc -Vv; rustc +$nightly -Vv; cargo -V; } > "$out/machine.txt" 2>&1
# As in scripts/package-windows.ps1.
# No argument here is a path, so Git Bash must leave them all as they are.
product() {
  MSYS2_ARG_CONV_EXCL='*' cargo +$nightly build --release --locked --target $target -p clept -p clept-window -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size \
    --config "target.$target.rustflags=[\"-Cpanic=immediate-abort\",\"-Zunstable-options\",\"-Zlocation-detail=none\"]" || stop "building the product"
}
scripts/build-core.sh || stop core
product
cp target/$target/release/{clept,clept-window}.exe "$out/base/" || stop copy
is "base after the build" $base_tree
git apply "$kit/b.patch" || stop patch; is "b to build" $b_tree
product
cp target/$target/release/clept.exe "$out/b/" || stop copy
# B does not touch the window, so both get the same file.
cp "$out/base/clept-window.exe" "$out/b/" || stop copy
is "b after the build" $b_tree
cmp -s "$out/base/clept.exe" "$out/b/clept.exe" && stop "both programs are the same"

git apply -R "$kit/b.patch" || stop unpatch; is "base for the test" $base_tree
cat tests/windows.rs "$kit/native.rs" > tests/native.rs || stop test
only_the_test() { [ "$(git status --porcelain)" = "?? tests/native.rs" ] || stop "more than the test is new in the tree"; }
only_the_test
cargo test --release --locked --test native --no-run || stop "building the test"
only_the_test
# The folder is new, so there is one.
exes=(target/release/deps/native-*.exe)
[ ${#exes[@]} = 1 ] || stop "one test program, not ${#exes[@]}"
cp "${exes[0]}" "$out/native.exe" || stop copy
# In the order of run.sh, which compares the two lists.
(cd "$out" && sha256sum base/clept-window.exe base/clept.exe b/clept-window.exe b/clept.exe native.exe) > "$out/programs.sha256" || stop hash
cat "$out/programs.sha256"
