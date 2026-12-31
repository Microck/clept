#!/bin/bash
# usage: build.sh <new folder>. Checks the candidate, and makes the two programs and the one test program. Starts no Clept.
set -uo pipefail
stop() { echo "STOP: $*" >&2; exit 1; }
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-}" = "true github-hosted 1" ] || stop "only for GitHub's own machines, and once"
kit=$(cd "$(dirname "$0")" && pwd) || stop kit
tree=$(cygpath -u "$RUNNER_TEMP")/tree
shipped_tree=d59468f28efa171bc0bf4d862ddcb6b0bbe06f20 old_tree=18053e82965e96465aa4086b712fc348eaf4ea87 new_tree=c23e05f8d1b787077ec44460a036ceea0f6c6682
old_test=a37517c84f30b08e2f05ff588d08e1c91c5707f1 new_test=9d36b7865b9c07ad4cb85796ca208c929d9db187
target=x86_64-pc-windows-msvc nightly=nightly-2026-12-26
mkdir "$1" "$1/old" "$1/new" "$1/same" || stop "the folder is there already"
out=$(cd "$1" && pwd)
(cd "$kit" && sha256sum -c kit.sha256) || stop "the kit is not the reviewed one"
cp "$kit/kit.sha256" "$out/" || stop copy
# The commit before the kit was added. Its tree is what counts.
git fetch --depth=2 origin "$GITHUB_SHA" || stop fetch
[ "$(git rev-parse "$GITHUB_SHA^^{tree}")" = $shipped_tree ] || stop "the commit before the kit has another tree"
git worktree add --detach "$tree" "$GITHUB_SHA^" || stop worktree
cd "$tree" || stop tree
# Of all files as they are in the folder now, also new ones.
is() {
  git add -A || stop "git add"
  [ "$(git write-tree)" = "$2" ] || stop "$1 has to be $2"
  echo "$2  $1" | tee -a "$out/trees.txt"
}
patch() { git apply "$@" || stop "git apply $*"; }
# ran <name> <command...>: keeps what it says and how it really ended.
ran() {
  local name=$1 code; shift
  "$@" > "$out/$name.txt" 2>&1; code=$?
  echo "$name $code" >> "$out/exits.txt"
  tail -n 40 "$out/$name.txt"
  [ $code = 0 ] || stop "$name ended with $code"
}
is shipped $shipped_tree
patch "$kit/to-old.patch"; is old $old_tree
patch "$kit/2-product.patch"; is new $new_tree
patch -R "$kit/2-product.patch"; is "old again" $old_tree

rustup toolchain install --no-self-update || stop toolchain
rustup toolchain install $nightly --profile minimal -c rust-src --no-self-update || stop nightly
{ echo "image ${ImageOS:-} ${ImageVersion:-}"; rustc -Vv; rustc +$nightly -Vv; cargo -V; } > "$out/machine.txt" 2>&1
# As in scripts/package-windows.ps1.
# No argument here is a path, so Git Bash must leave them all as they are.
product() {
  MSYS2_ARG_CONV_EXCL='*' cargo +$nightly build --release --locked --target $target -p clept -p clept-window -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size \
    --config "target.$target.rustflags=[\"-Cpanic=immediate-abort\",\"-Zunstable-options\",\"-Zlocation-detail=none\"]"
}
scripts/build-core.sh || stop core
ran product-old product
cp target/$target/release/{clept,clept-window}.exe "$out/old/" || stop copy
is "old after the build" $old_tree
patch "$kit/2-product.patch"; is "new to build" $new_tree
ran product-new product
cp target/$target/release/clept.exe "$out/new/" || stop copy
# The candidate does not touch the window, so all get the same file.
cp "$out/old/clept-window.exe" "$out/new/" || stop copy
cp "$out/old/"*.exe "$out/same/" || stop copy
cmp -s "$out/old/clept.exe" "$out/new/clept.exe" && stop "both programs are the same"

# The project's own checks, on the candidate as it would be taken.
ran clippy-new cargo clippy --release --locked --workspace --all-targets -- -D warnings
ran tests-new cargo test --release --locked --workspace
for name in a_picture_becomes_a_bitmap_of_every_byte a_picture_that_is_cut_has_no_bitmap_or_the_whole_one a_block_that_windows_refuses_is_an_error text_and_files_keep_their_formats; do
  [ "$(grep -cE "^test win::formats::tests::$name \.\.\. ok" "$out/tests-new.txt")" = 1 ] || stop "$name did not pass once"
done
is "new after the build" $new_tree
patch "$kit/3-desktop-test.patch"; is "new, test" $new_test
ran clippy-new-test cargo clippy --release --locked --workspace --all-targets -- -D warnings
patch -R "$kit/3-desktop-test.patch"; patch -R "$kit/2-product.patch"; patch "$kit/3-desktop-test.patch"; is "old, test" $old_test

cat tests/windows.rs "$kit/native.rs" > tests/native.rs || stop test
only_the_test() { [ "$(git ls-files --others --exclude-standard)" = tests/native.rs ] || stop "more than the test is new in the tree"; }
only_the_test
ran test-program cargo test --release --locked --test native --no-run
only_the_test
# The name is new, so there is one.
exes=(target/release/deps/native-*.exe)
[ ${#exes[@]} = 1 ] || stop "one test program, not ${#exes[@]}"
cp "${exes[0]}" "$out/native.exe" || stop copy
rm tests/native.rs || stop "taking the test out"
is "old, test, after the build" $old_test
# In the order of run.sh, which compares the two lists.
(cd "$out" && sha256sum {old,new,same}/clept-window.exe {old,new,same}/clept.exe native.exe) > "$out/programs.sha256" || stop hash
cat "$out/programs.sha256"
