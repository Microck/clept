# Building Clept

Clept runs on Windows 10 and 11 (x64 and ARM64), on macOS 14 or newer with Apple silicon, and on Linux, x86-64 and Arm. Each version is built on its own system. For the other two, go to [macOS](#macos) or [Linux](#linux). The steps before them are for Windows, and none of them needs an account or administrator rights, except the installer of the Visual Studio Build Tools.

## What you need

| Tool | Version | Where from |
|---|---|---|
| Git for Windows, with Git Bash | Any recent one | <https://git-scm.com/download/win> |
| Visual Studio Build Tools, with "Desktop development with C++" | 2022 or newer | <https://visualstudio.microsoft.com/downloads/> |
| LLVM, for `clang.exe` and `lld-link.exe` | 16 or newer | <https://github.com/llvm/llvm-project/releases> |
| rustup | Any | <https://rustup.rs> |
| Rust | **1.99.1** | rustup installs it by itself, as `rust-toolchain.toml` names it |
| Blood | **0.0.22** | <https://github.com/anomalyco/blood/releases/tag/v0.0.22> |

[Blood](https://github.com/anomalyco/blood) is the language of the core, and it changes with every release, so use exactly this one. It needs a processor with AVX2. Its Windows version is experimental.

To install Blood without changing anything else on the PC, unpack it into a folder of its own. In Git Bash:

```bash
mkdir ~/blood && cd ~/blood
curl -LO https://github.com/anomalyco/blood/releases/download/v0.0.22/blood-0.0.22-windows-x86_64.zip
curl -LO https://github.com/anomalyco/blood/releases/download/v0.0.22/SHA256SUMS.txt
sha256sum --ignore-missing -c SHA256SUMS.txt
unzip -q blood-0.0.22-windows-x86_64.zip
export PATH=~/blood/bin:$PATH
```

The last line lasts as long as the window.

## Build

In the same Git Bash window, in the folder of this repository:

```bash
scripts/build-core.sh
cargo build --release -p clept-window
cargo build --release
```

1. The first command builds the Blood core into `core/out/x86_64-pc-windows-msvc/clept_core.lib`. The other two need it.
2. The second builds the window, which takes the longest, as it compiles the [Rune](https://github.com/anomalyco/rune) toolkit. Clept draws both windows with the CPU, so the Windows build leaves out Rune's DirectX 12 backend and shaders.
3. The third builds the tray program.

Clept is the two files `clept.exe` and `clept-window.exe` in `target/release`. Keep them in one folder and start `clept.exe`. They need no other file.

## Test

```bash
cargo clippy --release --workspace --all-targets
cargo test --release --workspace
(cd core && blood test)
```

These touch neither the clipboard nor your own history.

`tests/windows.rs` has the tests that do, and `cargo test` leaves them out. They replace the clipboard, press keys, move the mouse, and can push your items out of Windows' own history. Run them only on a computer that nobody uses, with a desktop that is unlocked:

```bash
cargo test --release --test windows -- --ignored
```

They keep Clept's files in the temporary folder. They do add the key "Clept history key" to the Windows Credential Manager, or use the one that is there.

To try Clept on a long history without your own one, name a folder for it first:

```bash
export CLEPT_DIR=$(cygpath -w ~/clept-try)
cargo run --release --example seed -- 5000
target/release/clept.exe
```

## The core from another system

`scripts/build-core.sh x86_64-pc-windows-msvc` and `scripts/build-core.sh aarch64-pc-windows-msvc` build the Windows cores on a Mac with Apple Silicon, on Linux, or on Windows x64, with that system's Blood. Blood 0.0.22 has no native Windows ARM64 executable and needs AVX2 on x86-64, so Windows ARM64 builds compile `core/out/aarch64-pc-windows-msvc/clept_core.lib` on another host first and compile and link the Rust half natively on Windows ARM64, as CI does. A cross build with `lld-link` and the libraries of Microsoft's SDK worked on a Mac, but nothing here sets it up.

## Packaging

After building the Blood core, run `pwsh -File scripts/package-windows.ps1` (default `x64`) or `pwsh -File scripts/package-windows.ps1 -Arch arm64` from the project root with PowerShell 7.4 or newer, 7-Zip and NSIS on your path. It writes the per-user installer and portable ZIP to `dist`. Both packages contain the same programs, licence and notices. Windows may warn about these unsigned programs on first use.

The script installs a pinned Rust nightly with `rust-src` to compile the Windows standard library for size. A panic ends a packaged program immediately, without formatting a panic report. The regular development build still uses the stable compiler above. Setup uses the [7-Zip SDK](https://github.com/ip7z/7zip/releases/tag/26.06) to unpack its contents, so users do not need to install 7-Zip.

## macOS

These steps build Clept on a Mac with Apple silicon. They need no Apple account.

| Tool | Version | Where from |
|---|---|---|
| Apple's Command Line Tools | Any recent ones | `xcode-select --install` |
| rustup | Any | <https://rustup.rs> |
| Rust | **1.99.1** | rustup installs it by itself, as `rust-toolchain.toml` names it |
| Blood | **0.0.22** | <https://github.com/anomalyco/blood/releases/tag/v0.0.22> |

Blood goes into a folder of its own:

```bash
mkdir ~/blood && cd ~/blood
curl -LO https://github.com/anomalyco/blood/releases/download/v0.0.22/blood-0.0.22-macos-arm64.tar.gz
curl -LO https://github.com/anomalyco/blood/releases/download/v0.0.22/SHA256SUMS.txt
shasum -a 256 --ignore-missing -c SHA256SUMS.txt
tar xzf blood-0.0.22-macos-arm64.tar.gz
export PATH=~/blood:$PATH
```

Then, in the folder of this repository:

```bash
scripts/build-core.sh
scripts/bundle-macos.sh
```

The bundle script installs the same pinned Rust nightly and `rust-src` as the Windows package script. It builds the standard library for size and stops immediately on panic. Development and tests still use stable Rust.

The second command makes `target/Clept.app`, plus `target/clept-<version>-macos-arm64.dmg` if `dmgbuild` is installed (or a `.zip` otherwise). Move `Clept.app` to Applications before you start it, as macOS remembers what you allowed by where the program is.

The bundle is signed ad hoc, which is enough for the Mac that built it. Every build then has another signature, so macOS asks for your password before the new one may read the key to the history, and forgets that you allowed Clept in Accessibility. With a certificate of your own in the keychain, name it in `CLEPT_SIGN_AS` and neither happens.

The tests are the same as on Windows, except that `tests/macos.rs` takes the place of `tests/windows.rs`. It replaces the clipboard, presses keys and ends TextEdit without saving, so run it only on a Mac that nobody uses. The top of the file says what to allow first.

## Linux

These steps build Clept on a computer with Linux. On a Debian or an Ubuntu, `sudo apt install build-essential curl git xz-utils` installs the build and packaging tools. The build needs no other library and no `-dev` package.

| Tool | Version | Where from |
|---|---|---|
| A C compiler | Any recent one | Your distribution |
| rustup | Any | <https://rustup.rs> |
| Rust | **1.99.1** | rustup installs it by itself, as `rust-toolchain.toml` names it |
| Blood | **0.0.22** | <https://github.com/anomalyco/blood/releases/tag/v0.0.22> |

Blood goes into a folder of its own. On an x86-64 processor, write `x86_64` instead of `arm64`:

```bash
mkdir ~/blood && cd ~/blood
curl -LO https://github.com/anomalyco/blood/releases/download/v0.0.22/blood-0.0.22-linux-arm64.tar.gz
curl -LO https://github.com/anomalyco/blood/releases/download/v0.0.22/SHA256SUMS.txt
sha256sum --ignore-missing -c SHA256SUMS.txt
tar xzf blood-0.0.22-linux-arm64.tar.gz
export PATH=~/blood:$PATH
```

Then, in the folder of this repository:

```bash
scripts/build-core.sh
scripts/package-linux.sh
```

The second command makes `target/clept-<version>-linux-<processor>.tar.xz`. As on Windows and macOS, the packaging script installs a pinned Rust nightly and `rust-src` to build a smaller standard library. The packaged programs exit immediately on panic, so the Linux build omits Rust’s unwind tables. This can shorten stack traces in a debugger. Development and tests use stable Rust with its usual unwind settings.

The last step of the window takes up to 6 GB of memory. With less, put `CARGO_PROFILE_RELEASE_LTO=thin` before the command. The program is then a little larger.

Unpack the Linux archive with `tar xf` and run `./install.sh` in the extracted folder. It copies Clept into `~/.local`, or into the folder you name. On KDE, Clept cannot paste without it, as KDE goes by the full path in the desktop file.

What you build runs on distributions whose glibc is as new as yours, or newer. The window also loads `libxkbcommon`, which every desktop has, and on X11 `libxkbcommon-x11` (`sudo apt install libxkbcommon-x11-0`).

The tests are the same as on Windows, except that `tests/linux.rs` takes the place of `tests/windows.rs`. It replaces the clipboard, presses keys and ends Mousepad without saving, so run it only on a computer that nobody uses. The top of the file says what it needs.

Package templates for WinGet (`packaging/winget/`), Arch AUR `clept-bin` (`packaging/aur/`), and Flatpak (`packaging/flatpak/`, see [packaging/flatpak/README.md](../packaging/flatpak/README.md)) live under `packaging/`. Release tags render the Scoop, Homebrew, WinGet, and AUR manifests with `scripts/render-manifests.py`.
