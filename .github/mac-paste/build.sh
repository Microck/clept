#!/bin/bash
# usage: build.sh <new folder for the package>. Builds the candidate V+A+B and the repository's tests of its source, and starts no Clept.
# The control was made in run 52834730291: the same folder, the same scripts, after another build in the same target. So V is built first here too,
# only to tell whether this machine still makes the control's bytes. That program is not kept.
set -euo pipefail
[ "${GITHUB_ACTIONS:-} ${RUNNER_ENVIRONMENT:-} ${GITHUB_RUN_ATTEMPT:-}" = "true github-hosted 1" ] || { echo "Only for GitHub's own machines, and once"; exit 1; }
for name in MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD CLEPT_SIGN_AS APPLE_API_KEY APPLE_API_KEY_ID APPLE_API_ISSUER; do
  [ -z "${!name:-}" ] || { echo "$name is set, and this may only be signed ad hoc"; exit 1; }
done
kit=$(cd "$(dirname "$0")" && pwd) package=$1 tree=$RUNNER_TEMP/tree
base=b8cc5509054ea72e4e0208276860839f4d8cdd64
base_tree=d59468f28efa171bc0bf4d862ddcb6b0bbe06f20 v_tree=f45550413be0ad2080364ac588ea717f12f7140a
origin_tree=ae67df3ef6f9b5d3749366f41381adf84c838d0b candidate_tree=8498f0355ee389fac158a220958a1f6d264ce1d9
control=7870987c66e4dd7a0dff14e4155fd4130ba4e631313d8b45ffe729d826d6cd60
program=target/Clept.app/Contents/MacOS/clept
mkdir "$package"
(cd "$kit" && shasum -a 256 -c kit.sha256)
cp "$kit/kit.sha256" "$package/kit.sha256"
git fetch --depth=1 origin "$base"
git worktree add --detach "$tree" "$base"
cd "$tree"
# Of all files as they are in the folder now, also new ones.
is() { git add -A; local now; now=$(git write-tree); echo "$now  $1" | tee -a "$package/trees.txt"; [ "$now" = "$2" ] || { echo "$1 has to be $2"; exit 1; }; }
hash() { shasum -a 256 "$1" | cut -d' ' -f1; }

# The whole source is proven before anything is compiled.
is base $base_tree
git apply "$kit/1-v.patch"; is v $v_tree
git apply "$kit/2-origin.patch"; is origin $origin_tree
git apply "$kit/3-overlap.patch"; is candidate $candidate_tree
git diff --cached --binary "$base" > "$package/source.patch"
{
  sw_vers; echo "image ${ImageOS:-} ${ImageVersion:-}"; uname -mv; xcodebuild -version; xcrun --show-sdk-version; clang --version
  rustc -Vv; cargo -V; blood --version || true; command -v dmgbuild || echo "no dmgbuild"
} > "$package/machine.txt" 2>&1

git apply -R "$kit/3-overlap.patch"; git apply -R "$kit/2-origin.patch"; is "v again" $v_tree
scripts/build-core.sh
scripts/bundle-macos.sh
again=$(hash $program)
codesign -dvvv target/Clept.app > "$package/control-again.codesign.txt" 2>&1

git apply "$kit/2-origin.patch"; git apply "$kit/3-overlap.patch"; is "candidate again" $candidate_tree
scripts/build-core.sh
scripts/bundle-macos.sh
rustc +nightly-2026-12-26 -Vv >> "$package/machine.txt"
codesign -dvvv target/Clept.app > "$package/candidate.codesign.txt" 2>&1
grep -qx "Signature=adhoc" "$package/candidate.codesign.txt"
xcrun vtool -show-build $program > "$package/candidate.build.txt"
(cd target && find Clept.app -type f -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256) > "$package/candidate.files.sha256"
tar cf "$package/candidate.tar" -C target Clept.app

cargo test --release --locked --test macos --no-run --message-format=json > "$RUNNER_TEMP/tests.json"
python3 -I - "$RUNNER_TEMP/tests.json" > "$RUNNER_TEMP/tests.txt" <<'PY'
import json, sys
found = [row["executable"] for row in map(json.loads, open(sys.argv[1])) if row.get("executable") and row["target"]["name"] == "macos"]
assert len(found) == 1, found
print(found[0])
PY
cp "$(cat "$RUNNER_TEMP/tests.txt")" "$package/tests"
# Only the names. No test runs.
"$package/tests" --list --ignored > "$package/tests.list"
is "candidate after the build" $candidate_tree

candidate=$(hash $program)
[ "$candidate" != "$again" ] || { echo "The candidate is the control"; exit 1; }
python3 -I - "$package/build.json" "$base" "$candidate_tree" "$control" "$again" "$candidate" "$(hash "$package/candidate.tar")" "$(hash "$package/tests")" <<'PY'
import json, os, sys
names = ["base", "tree", "control", "control_again", "candidate", "candidate_tar", "tests"]
about = dict(zip(names, sys.argv[2:])) | {name: os.environ["GITHUB_" + name.upper()] for name in ("run_id", "run_attempt", "sha")}
about["control_is_the_same"] = about["control"] == about["control_again"]
json.dump(about, open(sys.argv[1], "w"), indent=1)
PY
cat "$package/build.json"
(cd "$package" && find . -type f ! -name package.sha256 -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256) > "$RUNNER_TEMP/package.sha256"
mv "$RUNNER_TEMP/package.sha256" "$package/package.sha256"
cat "$package/package.sha256"
