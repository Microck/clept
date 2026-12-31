#!/bin/bash
# Makes target/Clept.app plus target/clept-<version>-macos-arm64.dmg (when dmgbuild is installed)
# or target/clept-<version>-macos-arm64.zip on a Mac with Apple silicon. Run scripts/build-core.sh first.
#
# Signing and notarisation:
# - In CI, set MACOS_CERTIFICATE (base64 Developer ID .p12) and MACOS_CERTIFICATE_PASSWORD; add
#   APPLE_API_KEY (.p8 contents), APPLE_API_KEY_ID and APPLE_API_ISSUER to notarise and staple the DMG.
# - Locally, set CLEPT_SIGN_AS to an identity in your keychain, or leave it unset for an ad-hoc
#   signature (each ad-hoc build has a new signature, so macOS asks again for Keychain and Accessibility).
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The oldest macOS that Clept is made for.
export MACOSX_DEPLOYMENT_TARGET=14.0
# Build the standard library for size, as in package-windows.ps1.
compiler=nightly-2026-12-26
target=aarch64-apple-darwin
rustup toolchain install "$compiler" --profile minimal -c rust-src --no-self-update
cargo "+$compiler" build --release --locked --target "$target" -p clept-window -p clept-palette \
    -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size \
    --config 'target.aarch64-apple-darwin.rustflags=["-Cpanic=immediate-abort","-Zunstable-options","-Zlocation-detail=none"]'

app=target/Clept.app
# macOS finds an input method only in a bundle of its own. Clept copies it to ~/Library/Input Methods.
palette="$app/Contents/Helpers/Clept Text Cursor.app"
rm -rf "$app"
mkdir -p "$app/Contents/"{MacOS,Resources} "$palette/Contents/"{MacOS,Resources}
cp "target/$target/release/clept-window" "$app/Contents/MacOS/clept"
cp assets/icon.icns LICENSE THIRD-PARTY-NOTICES.md "$app/Contents/Resources"
cp "target/$target/release/clept-palette" "$palette/Contents/MacOS"
sips -s format tiff -z 16 16 assets/icon-1024.png --out "$palette/Contents/Resources/icon.tiff" > /dev/null

# info <bundle> <program> <identifier> <name>, and the rest of the file on standard input.
info() {
  cat > "$1/Contents/Info.plist" <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>$2</string>
  <key>CFBundleIdentifier</key><string>$3</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$4</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
$(cat)
</dict>
</plist>
END
  plutil -lint -s "$1/Contents/Info.plist"
}

# LSUIElement: no icon in the Dock.
info "$app" clept dev.micr.clept Clept <<END
  <key>CFBundleIconFile</key><string>icon</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
END
# The names are those in src/palette.rs and palette/src/mac.rs. It stays out of the menu of keyboards.
info "$palette" clept-palette dev.micr.inputmethod.clept "Clept Text Cursor" <<END
  <key>ComponentInvisibleInSystemUI</key><true/>
  <key>InputMethodConnectionName</key><string>dev.micr.inputmethod.clept_Connection</string>
  <key>InputMethodServerControllerClass</key><string>CleptTextCursor</string>
  <key>InputMethodType</key><string>palette</string>
  <key>LSBackgroundOnly</key><true/>
  <key>TISInputSourceID</key><string>dev.micr.inputmethod.clept</string>
  <key>TISIntendedLanguage</key><string>en</string>
  <key>tsInputMethodIconFileKey</key><string>icon.tiff</string>
END

signing_dir=""
keychain=""
previous_keychains=()
cleanup() {
  if [[ -n "$keychain" ]]; then
    security delete-keychain "$keychain" 2>/dev/null || true
    security list-keychains -d user -s "${previous_keychains[@]}" 2>/dev/null || true
  fi
  if [[ -n "$signing_dir" ]]; then
    rm -rf "$signing_dir"
  fi
}
trap cleanup EXIT

sign_as=${CLEPT_SIGN_AS:--}
if [[ -n "${MACOS_CERTIFICATE:-}" ]]; then
  signing_dir=$(mktemp -d)
  keychain=$signing_dir/signing.keychain-db
  while IFS= read -r line; do
    line=${line#*\"}
    previous_keychains+=("${line%\"*}")
  done < <(security list-keychains -d user)
  password=$(openssl rand -hex 16)
  security create-keychain -p "$password" "$keychain"
  security set-keychain-settings -lut 3600 "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  echo "$MACOS_CERTIFICATE" | base64 --decode > "$signing_dir/certificate.p12"
  security import "$signing_dir/certificate.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
  security list-keychains -d user -s "$keychain" "${previous_keychains[@]}"
  sign_as=$(security find-identity -v -p codesigning "$keychain" | awk -F'"' '/Developer ID Application/ {print $2; exit}')
  if [[ -z "$sign_as" ]]; then
    echo "No Developer ID Application certificate found in MACOS_CERTIFICATE" >&2
    exit 1
  fi
fi

# From the inside out, as each signature covers what is in the bundle. Apple notarises only programs with
# the hardened runtime and a time stamp, and an ad-hoc signature can have no time stamp.
options=(--force --options runtime --sign "$sign_as")
[[ "$sign_as" == - ]] || options+=(--timestamp)
codesign "${options[@]}" "$palette"
codesign "${options[@]}" "$app"
codesign --verify --deep --strict "$app"

if command -v dmgbuild >/dev/null 2>&1; then
  dmg=target/clept-$version-macos-arm64.dmg
  rm -f "$dmg"
  dmgbuild -s packaging/macos/dmg-settings.py -D "app=$app" -D "art=assets/dmg" Clept "$dmg"
  if [[ "$sign_as" != - ]]; then
    codesign --force --timestamp --sign "$sign_as" "$dmg"
  fi
  if [[ "$sign_as" != - && -n "${APPLE_API_KEY:-}" ]]; then
    notary_dir=${signing_dir:-$(mktemp -d)}
    [[ -n "$signing_dir" ]] || signing_dir=$notary_dir
    key=$notary_dir/notary.p8
    (umask 077 && printf '%s' "$APPLE_API_KEY" > "$key")
    xcrun notarytool submit "$dmg" --key "$key" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER" --wait --timeout 30m
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
  fi
  echo "ok: $app, $dmg"
else
  archive=target/clept-$version-macos-arm64.zip
  rm -f "$archive"
  ditto -c -k --keepParent "$app" "$archive"
  echo "ok: $app, $archive"
fi
