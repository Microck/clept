#!/bin/bash
# usage: build.sh <folder for the result>. Builds only the study program, from the source of the control. No app and no candidate.
set -euo pipefail
kit=$(cd "$(dirname "$0")" && pwd) result=$1 base=fba321b38f83a5a73bf922c74fa329d39f6c7e5d
echo "e53cd145b29dfc4655eab602f4ef4553f86f0619e657fe1f81cd3ce9fc43288b  $kit/study.patch" | shasum -a 256 -c
git fetch --depth=1 origin "$base"
git worktree add --detach "$RUNNER_TEMP/tree" "$base"
cd "$RUNNER_TEMP/tree"
# v-only.patch is in it, so that the tests of the repository in this program are those of the control.
git apply "$kit/study.patch"
scripts/build-core.sh
cargo test --release --locked --test macos --no-run --message-format=json |
  python3 -c 'import json,sys
for line in sys.stdin:
    row = json.loads(line)
    if row.get("executable") and row["target"]["name"] == "macos": print(row["executable"])' > "$RUNNER_TEMP/tests.txt"
mkdir -p "$result"
cp "$(cat "$RUNNER_TEMP/tests.txt")" "$result/tests"
echo "sha256=$(shasum -a 256 "$result/tests" | cut -d' ' -f1)" | tee -a "$GITHUB_OUTPUT"
