#!/bin/bash
# usage: build.sh control | control candidate. Adds the study and the receivers to these apps of an earlier run, which
# stay as they were built. The study is built from the shipped source, without any change to the product.
set -euo pipefail
kit=$PWD/.github/mac-paste base=fba321b38f83a5a73bf922c74fa329d39f6c7e5d
# From run 52813210005. Only exactly these.
for arm; do
  case $arm in
    control) made=ffa813ec1f5b864184d680fe0bab37d44450d234b402cd76e11a5eeded75021d ;;
    candidate) made=704e4419b72759bd5d751713faa6909a75ff76313c447c7863c1df9060ab7426 ;;
  esac
  echo "$made  package/$arm.tar" | shasum -a 256 -c
done
rm -f package/receivers.tar
git fetch --depth=1 origin "$base"
git worktree add --detach "$RUNNER_TEMP/tree" "$base"
cd "$RUNNER_TEMP/tree"
git apply "$kit/study.patch"
scripts/build-core.sh
cargo test --release --locked --test macos --no-run --message-format=json |
  python3 -c 'import json,sys
for line in sys.stdin:
    row = json.loads(line)
    if row.get("executable") and row["target"]["name"] == "macos": print(row["executable"])' > tests.txt
cp "$(cat tests.txt)" "$GITHUB_WORKSPACE/package/study-tests"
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
