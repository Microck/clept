<div align="center">
  <img src="assets/icon.svg" width="96" height="96" alt="clept logo">
  <h1>clept</h1>
  <p>a small, fast clipboard history for windows, macos and linux that keeps everything on your computer.</p>
  <p>
    <a href="https://clept.micr.dev/">website</a> ·
    <a href="https://clept.micr.dev/docs/">docs</a> ·
    <a href="https://clept.micr.dev/speed/">speed</a> ·
    <a href="https://github.com/Microck/clept/releases/latest">releases</a>
  </p>
</div>

<div align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/list-dark.png"><img src=".github/assets/list-light.png" width="560" alt="The list of copied items, with a search field above it"></picture>
</div>

press `Win+V` (`Ctrl+Option+V` on macos, `Super+V` on linux), type a few letters, press `Enter`. clept pastes the item into the window you came from and gets out of the way.

## install

download from [releases](https://github.com/Microck/clept/releases/latest) (verified by `SHA256SUMS.txt`), install via a package manager, or [build it yourself](docs/building.md).

```sh
# windows (scoop)
scoop bucket add microck https://github.com/Microck/scoop-bucket
scoop install microck/clept

# macos (homebrew)
brew install --cask Microck/tap/clept
```

| system | packages | default shortcut |
| --- | --- | --- |
| windows 10 and 11 (x64 and arm64) | per-user installer (`-Setup.exe`) or portable `.zip` | `Win+V` |
| macos 14+ (apple silicon) | `.dmg` (drag `Clept.app` to Applications) | `Ctrl+Option+V` |
| linux (x86-64 and arm64) | `.tar.xz` with `install.sh` (glibc 2.35+) | `Super+V` |

release builds also generate WinGet (`packaging/winget/`) and AUR `clept-bin` (`packaging/aur/`) manifests alongside Scoop and Homebrew; a local Flatpak manifest lives in [packaging/flatpak/](packaging/flatpak/README.md).

- **macos.** on first start, clept asks you to allow its small input method so the list can open where you type. single-line text pastes without extra permissions; allow clept in Accessibility to paste multi-line text, pictures and files.
- **linux.** unpack the archive and run `./install.sh` (installs into `~/.local`, or a folder you pass). on GNOME, turn on the bundled Clept extension in the Extensions app. on compositors that let no program take a global shortcut (such as niri and COSMIC), bind `Super+V` to run `clept` in desktop settings.

## what it does

- **opens where you type.** the list appears under the text cursor, or at the mouse pointer when a program doesn't say where its cursor is.
- **keeps text, formatting, pictures and files.** `Shift+Enter` (`⇧↩` on macos) pastes without the formatting.
- **searches as you type**, and pins what you need every week.
- **pastes several items at once**, in the order you mark them.
- **forgets on its own.** it keeps 500 items, 200 MB or 30 days, whichever limit comes first. all three are settings.
- **resizes to fit.** drag any edge or corner of the list, and clept remembers the size.

no accounts, sync, snippets or ai. updates fix bugs, cut time or memory, or finish what is already there.

## your data

- **nothing leaves your computer.** clept makes no network connections.
- **the history on disk is encrypted** with XChaCha20-Poly1305. the key sits in your system's own store: Windows Credential Manager, macOS Login Keychain, or Linux Secret Service (GNOME Keyring, KWallet or KeePassXC). a copy of the files is useless without the key, though another program running as you can still read both.
- **private copies are skipped.** password managers can mark a copy as private, and clept honours the mark on all three systems. a manager that doesn't mark its copies can go on the list of ignored programs.
- **you can save nothing to disk at all.** the history then lives in memory and ends with clept. on Linux without a keyring, clept offers this mode instead of writing an unencrypted key.

on windows, clept uses a low-level keyboard hook only for `Win+V`, because windows reserves that shortcut. it reacts to `V` while only the windows key is held, passes on everything else and writes none of it down. the code is one short file, [src/win/hotkey.rs](src/win/hotkey.rs). any other shortcut works without a hook.

## how fast

from the key press until the list is drawn, half of the presses were faster than this. only the windows version has been measured on real desktop and laptop hardware so far.

| computer | 500 items | about 9,100 items | memory, 500 items |
| --- | --- | --- | --- |
| ryzen 5 5600x, windows 10 | 33 ms | 46 ms | 14.7 MB |
| core i7-1355u laptop, windows 11 | 33 ms | 47 ms | 14.2 MB |

a second process draws the windows on the cpu. it stays ready for 15 seconds after startup or after both windows close, then exits to free memory. if you snoozed delete prompts it stays until the snooze ends. on wayland it stays connected between uses. on macos, clept prepares the hidden list at startup only if you have saved clips. with an empty history, the process starts when a window opens.

on X11, clept lets Xlib reuse the system's Compose key table between opens in your session's runtime directory. custom Compose files and cache settings keep working as configured.

## keys

| windows / linux | macos | what it does |
| --- | --- | --- |
| `Enter` | `↩` | paste |
| `Shift+Enter` | `⇧↩` | paste without formatting |
| `Tab` / `Ctrl`+click | `⇥` / `⌘`+click | mark several, then paste them in that order |
| `Ctrl+P` | `⌘P` | pin |
| `Del` / `Shift+Backspace` | `⇧⌫` | delete |
| `Ctrl+,` | `⌘,` | settings |

## what doesn't work

- **windows:** clept can't paste into a program running as administrator (in front of one, `Win+V` opens windows' own history). the windows build is unsigned, so windows may warn on first start.
- **macos:** apple silicon only (blood doesn't run on intel macs). pasting multi-line text, pictures or files needs Accessibility permission; without it, clept copies them so you can press `⌘V`.
- **linux:** Wayland compositors must expose `ext-data-control` or `wlr-data-control`, or run XWayland (used on GNOME with the bundled extension). on KDE, `install.sh` is required so KWin grants paste permission to the full binary path.
- **lost key:** if you remove `Clept history key` from your credential store or reset your account, the saved history can't be read anymore.

## contributing

read [CONTRIBUTING.md](CONTRIBUTING.md) first. report security problems [in private](SECURITY.md).

## credits and license

the window is made with [rune](https://github.com/anomalyco/rune) and the store is written in [blood](https://github.com/anomalyco/blood). icons are from [hugeicons](https://hugeicons.com), and the font is [inter](https://rsms.me/inter/). their licenses are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

copyright (c) 2026 Microck. licensed under the [GNU Affero General Public License, version 3 only](LICENSE).
