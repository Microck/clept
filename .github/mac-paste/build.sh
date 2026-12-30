#!/bin/bash
# usage: build.sh control|candidate. Builds the exact commit, for the candidate with the product change, as it ships.
# The study is added to the tests only after the app is built.
set -euo pipefail
arm=$1 kit=$PWD/.github/mac-paste base=fba321b38f83a5a73bf922c74fa329d39f6c7e5d
git fetch --depth=1 origin "$base"
git worktree add --detach "$RUNNER_TEMP/tree" "$base"
mkdir package
cd "$RUNNER_TEMP/tree"
[ "$arm" = control ] || git apply "$kit/product.patch"
scripts/build-core.sh
scripts/bundle-macos.sh
tar cf "$GITHUB_WORKSPACE/package/$arm.tar" -C target Clept.app
shasum -a 256 target/Clept.app/Contents/MacOS/clept > "$GITHUB_WORKSPACE/package/$arm.sha256"
[ "$arm" = control ] || {
  cargo clippy --release --locked --workspace --all-targets -- -D warnings
  cargo test --release --locked --workspace
  git apply "$kit/study.patch"
}
# The control's are the tests of the commit, unchanged.
cargo test --release --locked --test macos --no-run --message-format=json |
  python3 -c 'import json,sys
for line in sys.stdin:
    row = json.loads(line)
    if row.get("executable") and row["target"]["name"] == "macos": print(row["executable"])' > tests.txt
cp "$(cat tests.txt)" "$GITHUB_WORKSPACE/package/$arm-tests"
[ "$arm" = control ] && exit
for name in a b; do
  app=$GITHUB_WORKSPACE/package/$name.app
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
tar cf "$GITHUB_WORKSPACE/package/receivers.tar" -C "$GITHUB_WORKSPACE/package" a.app b.app
rm -r "$GITHUB_WORKSPACE/package/"[ab].app
