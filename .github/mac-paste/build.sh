#!/bin/bash
# The shipped app as it was built in run 52813210005, and the same commit with v-release.patch. The study goes into the
# tests only, after both apps are packed.
set -euo pipefail
kit=$PWD/.github/mac-paste package=$PWD/package base=fba321b38f83a5a73bf922c74fa329d39f6c7e5d
program=target/Clept.app/Contents/MacOS/clept
(cd "$kit" && shasum -a 256 -c kit.sha256)
echo "ffa813ec1f5b864184d680fe0bab37d44450d234b402cd76e11a5eeded75021d  package/control.tar" | shasum -a 256 -c
find "$package" -type f ! -name control.tar -delete
git fetch --depth=1 origin "$base"
git worktree add --detach "$RUNNER_TEMP/tree" "$base"
cd "$RUNNER_TEMP/tree"
scripts/build-core.sh
# Built again, only to tell whether this machine makes the same program from the same source.
scripts/bundle-macos.sh
again=$(shasum -a 256 $program | cut -d' ' -f1)
# All files that are not as in the commit, new ones too.
changed() { git status --porcelain --untracked-files=all | cut -c4- | LC_ALL=C sort | tr '\n' ' '; }
[ -z "$(changed)" ] || { echo "The build leaves files: $(changed)"; exit 1; }
git apply "$kit/v-release.patch"
candidate_files=$(changed)
scripts/bundle-macos.sh
tar cf "$package/candidate.tar" -C target Clept.app
candidate=$(shasum -a 256 $program | cut -d' ' -f1)
git apply "$kit/study.patch"
study_files=$(changed)
cargo test --release --locked --test macos --no-run --message-format=json |
  python3 -c 'import json,sys
for line in sys.stdin:
    row = json.loads(line)
    if row.get("executable") and row["target"]["name"] == "macos": print(row["executable"])' > tests.txt
cp "$(cat tests.txt)" "$package/tests"
for name in a b; do
  app=$package/$name.app
  mkdir -p "$app/Contents/MacOS"
  clang -O2 -fobjc-arc -Wall -Werror -framework Cocoa "$kit/receiver.m" -o "$app/Contents/MacOS/receiver"
  cat > "$app/Contents/Info.plist" <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>receiver</string>
<key>CFBundleIdentifier</key><string>test.clept.receiver.$name</string>
<key>CFBundleName</key><string>Receiver $name</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
END
  plutil -lint "$app/Contents/Info.plist"
  codesign --force --sign - "$app"
done
tar cf "$package/receivers.tar" -C "$package" a.app b.app
rm -r "$package/"[ab].app
hash() { shasum -a 256 "$1" | cut -d' ' -f1; }
python3 - "$package/build.json" "$base" "$(hash "$kit/v-release.patch")" "$candidate_files" "$(hash "$kit/study.patch")" "$study_files" "$again" "$candidate" "$(hash "$package/tests")" <<'PY'
import json, sys
json.dump(dict(zip(["base", "patch", "changed", "study_patch", "study", "control_again", "candidate", "tests"], sys.argv[2:])), open(sys.argv[1], "w"), indent=1)
PY
cat "$package/build.json"
