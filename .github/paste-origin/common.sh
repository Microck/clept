#!/bin/bash
# Steps that both jobs share. The package comes from the parent of this commit, and only then come the tests.
#
#     common.sh check            the parent is the shipped code with the candidate, and this commit adds only the proof
#     common.sh ship FOLDER      notes the hashes of the two programs that the package installed
#     common.sh patch            adds the tests, after the package was built
#     common.sh same LOG         the programs in LOG are those of the package
set -euo pipefail
cd "$(dirname "$0")/../.."
kit=.github/paste-origin
shipped_tree=d59468f28efa171bc0bf4d862ddcb6b0bbe06f20
candidate_tree=e37825c310e02def856d78c3428398196b58d39d
shipped=$RUNNER_TEMP/shipped.txt

case $1 in
check)
  test "$(git rev-parse 'HEAD^^^{tree}')" = "$shipped_tree"
  test "$(git rev-parse 'HEAD^^{tree}')" = "$candidate_tree"
  test "$(git rev-parse HEAD)" = "$GITHUB_SHA"
  git diff --stat HEAD^ HEAD
  git diff --name-only HEAD^ HEAD | awk '!/^\.github\/(paste-origin\/|workflows\/bench\.yml$)/ { exit 1 }'
  (cd "$kit" && sha256sum -c SHA256SUMS)
  ;;
ship)
  for file in clept clept-window; do
    # Git Bash says that clept is there when only clept.exe is.
    if [ -f "$2/$file.exe" ]; then file=$file.exe; fi
    sha256sum < "$2/$file" | cut -c1-64
  done > "$shipped"
  test "$(wc -l < "$shipped")" -eq 2
  cat "$shipped"
  ;;
patch)
  # The tests are built from these too, so the build must have left them alone.
  git diff --exit-code HEAD -- src tests Cargo.toml Cargo.lock build.rs .cargo
  git status --short
  git apply "$kit/paste-origin-tests.patch"
  test "$(git diff --name-only -- src tests | sort | tr '\n' ' ')" = "tests/linux.rs tests/windows.rs "
  sha256sum tests/linux.rs tests/windows.rs
  ;;
same)
  grep -a -m1 -oE '"(clept|window)":"[0-9a-f]{64}"' "$2" | head -2 | cut -d'"' -f4 | diff "$shipped" -
  echo "the tested programs are those of the package"
  ;;
*) exit 2 ;;
esac
