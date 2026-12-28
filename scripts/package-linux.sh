#!/bin/bash
# Packs Clept for Linux: target/clept-<version>-linux-<processor>.tar.xz. Run scripts/build-core.sh first.
#
# The user unpacks it anywhere and runs install.sh, which is in it.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."

id=io.github.microck.clept
extension=clept@microck.github.io
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
name=clept-$version-linux-$arch

compiler=nightly-2026-12-26
target=$arch-unknown-linux-gnu
rustup toolchain install "$compiler" --profile minimal -c rust-src --no-self-update
cargo "+$compiler" build --config .cargo/linux.toml --release --locked --target "$target" -p clept -p clept-window \
    -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size \
    --config "target.$target.rustflags=[\"-Cpanic=immediate-abort\",\"-Zunstable-options\",\"-Zlocation-detail=none\",\"-Cforce-unwind-tables=no\"]"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/$name
install -Dm755 -t "$root/bin" "target/$target/release/clept" "target/$target/release/clept-window"
install -Dm644 assets/icon.svg "$root/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 -t "$root/share/gnome-shell/extensions/$extension" gnome/metadata.json gnome/extension.js
install -Dm644 -t "$root/share/doc/clept" LICENSE THIRD-PARTY-NOTICES.md

# KWin lets a program see the windows and press keys only when its desktop file asks for that. install.sh
# writes the full path of clept into it.
mkdir -p "$root/share/applications"
cat > "$root/share/applications/$id.desktop" <<END
[Desktop Entry]
Type=Application
Name=Clept
Comment=Clipboard history
Icon=$id
Exec=clept
Categories=Utility;
Keywords=clipboard;copy;paste;history;
StartupWMClass=$id
Actions=Settings;Quit;
X-KDE-Wayland-Interfaces=org_kde_kwin_fake_input,org_kde_plasma_window_management

[Desktop Action Settings]
Name=Settings
Exec=clept settings

[Desktop Action Quit]
Name=Quit
Exec=clept quit
END

cat > "$root/install.sh" <<'END'
#!/bin/sh
# Installs Clept for you. For everyone on this computer: sudo ./install.sh /usr/local
set -eu
umask 022
cd "$(dirname "$0")"
to=${1:-$HOME/.local}
mkdir -p "$to"
to=$(cd "$to" && pwd -P)
# A program that runs can only be replaced, not written to.
cp -R --remove-destination bin share "$to"
# KDE gives the permissions in this file only to the program whose full path it has.
desktop="$to/share/applications/io.github.microck.clept.desktop"
CLEPT_BIN="$to/bin/clept" awk '
BEGIN {
  bin = ENVIRON["CLEPT_BIN"]
  if (bin ~ /[ \t"'\''`\\$;&|<>()*?~#={}\[\]]/) {
    gsub(/\\/, "\\\\", bin)
    gsub(/"/, "\\\"", bin)
    gsub(/\$/, "\\$", bin)
    gsub(/`/, "\\`", bin)
    bin = "\"" bin "\""
  }
}
{
  if ($0 == "Exec=clept") print "Exec=" bin
  else if (index($0, "Exec=clept ") == 1) print "Exec=" bin substr($0, 11)
  else print
}' "$desktop" > "$desktop.tmp" && mv "$desktop.tmp" "$desktop"
echo "Installed. Start Clept from your list of programs, or with $to/bin/clept"
END
chmod 755 "$root/install.sh"

# Keep one stream so matching code in the two binaries compresses together.
# Ubuntu 22.04's xz knows the x86 branch filter, but not the newer ARM64 filter.
filters=()
if [[ $arch == x86_64 ]]; then filters+=(--x86); fi
tar -C "$work" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-0}" -cf - "$name" |
    xz -T1 "${filters[@]}" --lzma2=preset=9e,dict=32MiB > "target/$name.tar.xz"
echo "ok: target/$name.tar.xz"
