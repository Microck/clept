/*
 * Every sentence of the landing pages. The components only lay it out.
 * In a string, `backticks` become code and [text](/path/) becomes a link.
 */

import { version } from '@/lib/shared';
import { COMMIT, SOURCES, SUMMARY } from '@/lib/site/benchmarks';

/** A bold lead and the text after it. */
export interface Point {
  title: string;
  text: string;
}

export interface Question {
  question: string;
  answer: string[];
}

export interface FaqCategory {
  id: string;
  title: string;
  items: Question[];
}

export interface DownloadPackage {
  label: string;
  file: string;
  note?: string;
}

export interface PlatformDownload {
  id: 'windows' | 'macos' | 'linux';
  name: string;
  requirement: string;
  shortcut: string;
  summary: string;
  packages: DownloadPackage[];
  notes: string[];
}

/** Search engines and shared links show these. */
export interface PageCopy {
  /** The page's h1. */
  heading: string;
  /** One sentence under the h1. */
  tagline: string;
  /** For <title>, without the name Clept: the layout adds it. */
  title: string;
  description: string;
}

export const HOME = {
  heading: 'Clipboard history, without the bloat',
  tagline:
    'Keep what you copy, search it from one shortcut, and paste it back without accounts, sync, or network access.',
  status:
    `Version ${version} runs on Windows, macOS (Apple silicon), and Linux. See [Install](/install/) for downloads.`,
  title: 'Clipboard history for Windows, macOS, and Linux',
  description:
    'A free, open-source clipboard history for Windows, macOS, and Linux. Search text, pictures, and files, stored encrypted on your computer.',
  /** Under the interactive list. One line that says it can be tried with the keyboard. */
  demoNote:
    'Try the list above with your keyboard: type to search, move with the arrow keys, mark with `Tab`, and paste with `Enter`. The items are made up.',
  /** Three steps: open, find, paste. */
  steps: [
    {
      title: 'Open',
      text: 'Press `Win+V` on Windows, `Ctrl+Option+V` on macOS, or `Super+V` on Linux to open the list right below your text cursor, with your newest copy already highlighted.',
    },
    {
      title: 'Find',
      text: 'Type to filter by every word in any order, or move through the list with the arrow keys, `Page Up`, and `Page Down`.',
    },
    {
      title: 'Paste',
      text: 'Press `Enter` (`Return` on macOS) to paste into the window you came from, or `Shift+Enter` (`Shift+Return`) to paste plain text without formatting.',
    },
  ] as Point[],
  /** What it does, six points. */
  features: [
    {
      title: 'Text, pictures, and files',
      text: 'Clept keeps plain text with its HTML and RTF formatting, PNG pictures with transparency, and file paths. Copying something already in the list moves it to the top instead of storing it twice.',
    },
    {
      title: 'Paste several items at once',
      text: 'Press `Tab` or `Ctrl`+click (`Cmd`+click on macOS) to mark and number multiple rows. Pressing `Enter` joins marked text with line breaks without formatting, or pastes marked pictures half a second apart.',
    },
    {
      title: 'Pin what you reuse',
      text: 'Press `Ctrl+P` (`Cmd+P` on macOS) to pin or unpin a row. Pinned items never expire, count against no limit, and stay when you clear your history, while keeping their original place in time.',
    },
    {
      title: 'Encrypted on disk',
      text: 'History files are encrypted on disk with XChaCha20-Poly1305 and stay on your computer. You can also turn on `Save nothing to disk` to keep your history in memory only.',
    },
    {
      title: 'Respects private copies',
      text: 'Clept skips copies marked private by password managers on Windows, macOS, and Linux. You can also pause recording, skip one copy, or ignore specific programs.',
    },
    {
      title: 'Built-in limits and resizable list',
      text: 'By default Clept keeps up to 500 items, 200 MB, or 30 days, dropping the oldest unpinned row first. Drag any edge or corner of the list to resize it.',
    },
  ] as Point[],
  /** One sentence above the small speed table. */
  speed:
    'In measurements of the Windows version on real hardware with the list opening at the mouse pointer, Clept typically draws a list of 500 items in 33 ms and uses under 17 MB of memory across both processes. See the [full measurements](/speed/).',
  /** Why it stays light, four points. */
  light: [
    {
      title: 'No UI framework in the tray',
      text: 'The tray program loads no UI framework. On Windows it takes 0.5 to 1.6 MB of memory and stays under 1 MB on disk.',
    },
    {
      title: 'Preloaded window drawn on the processor',
      text: 'The list runs in a separate Rune process that starts once, stays hidden between uses, and draws on the processor instead of the graphics card.',
    },
    {
      title: 'Store and search in Blood',
      text: 'The store and search are written in Blood. With 9,128 saved items on Windows, the list still typically opens in 46 to 47 ms.',
    },
    {
      title: 'Quiet while idle',
      text: 'Ten idle minutes used 47 ms of processor time on a Windows 11 laptop and none that could be measured on a Windows 10 desktop.',
    },
  ] as Point[],
  /** One or two sentences: what Clept will not become. */
  scope:
    'Clept has no accounts, no cloud sync, no snippets, no AI, and no telemetry, and it makes no network connections. Updates fix bugs, cut time or memory, or finish what is already there.',
} satisfies PageCopy & Record<string, unknown>;

export const SPEED = {
  heading: 'Speed and memory',
  tagline:
    'Real-hardware measurements of the Windows version on Windows 10 and Windows 11, plus a separate software-rendered comparison against five Windows clipboard tools on GitHub runners.',
  title: 'Speed and memory',
  description:
    'Measured open times and memory use of Clept on Windows 10 and Windows 11, plus a separate 500-item Windows Server 2025 comparison against Ropy, Ditto, EcoPaste, CopyQ, and ClipboardX.',
  /** Above the table of times. */
  times:
    'Time in milliseconds for the Windows version from the key press until the list is drawn, across 120 presses per row with made-up clips. Typical is the median.',
  /** Below it: the slow presses, and the time the text cursor may add. */
  timesNotes: [
    'These times were measured on Windows with the list opening at the mouse pointer (`Open where you type` off). macOS and Linux have been checked in virtual and headless setups, and real-hardware numbers for both will be added here once measured.',
    '`Open where you type` is on by default and has been timed on a third computer, a Windows 11 laptop with an Arm processor where Windows translates the x64 build. The list typically took 92 ms there with the setting on or off, or 140 ms when the program in front had stopped responding.',
    'On the Windows 10 desktop, 3 of 360 presses took over 200 ms while the computer was busy with other work using 14 to 74 percent of the processor. None took over 200 ms on the Windows 11 laptop.',
  ] as string[],
  /** Above the table of memory. */
  memory:
    'Memory in megabytes for both processes of the Windows version together: the tray program and the list window.',
  memoryNotes: [
    'These figures were measured with `Open where you type` off. On the Arm laptop, turning it on added 0.5 to 3.5 MB to the tray program.',
    'On the Windows 11 laptop, Windows reclaimed most of the idle memory after 10 minutes, leaving 1.3 MB.',
    'Ten idle minutes used 47 ms of processor time on the Windows 11 laptop, and none that could be measured on the Windows 10 desktop.',
  ] as string[],
  /** Above the GitHub Actions software-rendered rival comparison table. */
  rivals:
    'Automated 500-item comparison on GitHub Actions `windows-2025` runners (AMD EPYC 9V45, 4 logical cores, 16 GiB RAM, Windows Server 2025 Datacenter `10.0.26100.34034`, `Microsoft Basic Render Driver` with no graphics card), measured on 2026-12-26 after 180 idle seconds. These numbers are never mixed with the real-hardware tables above.',
  rivalsNotes: [
    'This run is from an older commit that is part of version 0.1.1. Newer results of a development build on Windows, macOS, and Linux are on the [benchmark page](/benchmarks/).',
    'GitHub runners have no graphics card, so Windows draws everything in software. Ropy and ClipboardX draw with a graphics card on a normal PC, so no claim that Clept is faster than a GPU-drawn tool rests on these numbers. Real-hardware comparisons wait for a manual run on a GPU laptop ([bench/windows/laptop.md](https://github.com/Microck/clept/blob/main/bench/windows/laptop.md)).',
    'On this software-rendered runner, Clept has the fastest search (`20.7 ms`), while Ropy opens faster (`37.9 ms` first press, `19.4 ms` later presses) and Ditto uses less memory (`1.8 MiB` idle, `3.6 MiB` after use) and has a smaller download (`5.77 MB`).',
    'Rival numbers are medians across two machines of this processor stored in [bench/windows/baseline.json.gz](https://github.com/Microck/clept/blob/main/bench/windows/baseline.json.gz); Clept is from one matching machine. `bench` measures Clept from its portable zip (`10.12 MB`); the NSIS installer is smaller. CopyQ had a global shortcut assigned and screen-capture hiding turned off so the timer could read its window; all pinned versions and setting overrides are in [bench/windows/tools.json](https://github.com/Microck/clept/blob/main/bench/windows/tools.json).',
  ] as string[],
  /** How it was measured, four points. */
  method: [
    {
      title: 'Two Windows machines',
      text: 'The real-hardware tables above ran on 2026-12-24 on a Ryzen 5 5600X desktop running Windows 10 and a Core i7-1355U laptop running Windows 11.',
    },
    {
      title: 'First start and later starts',
      text: 'The first start of an unsigned Windows build took 6.5 to 7.6 s while Microsoft Defender checked it. Later starts took about 0.1 s.',
    },
    {
      title: 'Two-process design',
      text: 'The tray program uses no UI framework and takes 0.5 to 1.6 MB on Windows. The window is a second program that starts once, stays loaded and hidden, and draws on the processor instead of the graphics card. The store and search are written in Blood, the window in Rune, and the rest in Rust.',
    },
    {
      title: 'Automated rival harness',
      text: 'The GitHub runner comparison uses [bench/README.md](https://github.com/Microck/clept/blob/main/bench/README.md): a screen-reading timer measures when the real list or search result reaches 90% of its finished pixels and letter detail, after copying 500 items (1 in 10 a picture) through the real Windows clipboard and waiting 180 seconds.',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const BENCHMARKS = {
  heading: 'Benchmarks',
  tagline:
    'Clept and five other clipboard tools, measured with the same clips on the same kinds of virtual machine.',
  title: 'Benchmarks against five clipboard tools',
  description:
    'Opening time, search time, memory, and size of a Clept development build next to Ropy, Ditto, EcoPaste, CopyQ, and ClipboardX on Windows, macOS, and Linux.',
  /** Which build this is, and the result with its losses. */
  intro: [
    `These are the results of a development build, commit [${COMMIT}](${SOURCES.clept}). It is not a release, and the published version ${version} was not part of these runs.`,
    `Clept has the lowest value in ${SUMMARY.clept_is_lower} of ${SUMMARY.comparisons} comparisons across ${SUMMARY.setups_compared} setups. Ropy is lower in the other ${SUMMARY.comparisons - SUMMARY.clept_is_lower}.`,
  ] as string[],
  /** Under the race, so nobody sees the times without it. */
  race: [
    'The virtual machines have no graphics card of their own. Ropy and ClipboardX draw with the graphics card on a normal PC, so these times do not show that Clept is faster than either of them there.',
  ] as string[],
  tables: [
    'Later presses are the median of 20, and search is the median of 11. Lower is better in every column, and the lowest value is highlighted. Compare memory only within one system, as each system counts it in its own way.',
    'Ditto runs only on Windows. CopyQ and ClipboardX have no Linux ARM64 build in the measured releases.',
  ] as string[],
  notCompared:
    'GitHub assigned this run a processor for which no rivals were stored with the same timer. It is a result of Clept alone and counts in none of the comparisons above.',
  limits: [
    {
      title: 'Virtual machines',
      text: 'All runs used the standard machines of GitHub Actions. Windows and Linux drew in software there. A PC with a graphics card can give another order.',
    },
    {
      title: 'Separate runs',
      text: 'Each tool ran once per setup. The rivals ran earlier and their trials were stored. Clept ran later on a machine with the same processor, memory, system version, display, and timer.',
    },
    {
      title: 'First press on macOS',
      text: 'Clept ran alone on a new virtual machine, while the stored rivals ran one after another on theirs, with Ropy last. In separate diagnostic runs the first opening on a new virtual machine was slower than later ones, so the conditions were not equal. The results above still count these as losses for Clept.',
    },
    {
      title: 'Time after the start',
      text: 'The first press comes about 260 seconds after the tool restarts: 20 seconds to start, 180 idle, and 60 of memory samples. It says nothing about a press right after signing in.',
    },
    {
      title: 'Two lengths, different processors',
      text: 'On Windows x64 and Linux x64 the runs with 500 and 9,000 clips had different processors, so the difference between them is not the cost of a longer history.',
    },
    {
      title: 'Linux desktop',
      text: 'Linux was measured on X11 with Openbox. These runs say nothing about Wayland, GNOME, or KDE.',
    },
  ] as Point[],
  method: [
    'Install the pinned version of one tool. Raise its history limit only as far as the clips need, and write down every other changed setting.',
    'Copy 500 or 9,000 clips through the real clipboard, 300 ms apart. Every tenth is a picture.',
    'Restart the tool, leave it idle for 180 seconds, then take 12 memory samples, 5 seconds apart.',
    'Press its shortcut 21 times. The clock stops at the first frame with 90% of the finished picture and 90% of its detail, such as the edges of letters. An empty window does not count.',
    'Search 11 times, timed from the last key until the result is drawn. Take 6 more memory samples 20 seconds later.',
    'Search for ten clips from the oldest to the newest and pick each one. All ten have to come back, or the run does not count.',
  ] as string[],
  /** Follows the download link. */
  data: '. It has every timed press, search, and memory sample behind this page, the package checksums, the machines, and the changed settings.',
  sources: [
    `The repository has the [method](${SOURCES.method}), the [stored Windows rivals](${SOURCES.windows_rivals}), the [stored macOS and Linux rivals](${SOURCES.desktop_rivals}), and the pinned downloads in [windows/tools.json](${SOURCES.windows_tools}) and [desktop/tools.json](${SOURCES.desktop_tools}). Each Clept run named above links to its job on GitHub Actions.`,
  ] as string[],
} satisfies PageCopy & Record<string, unknown>;

export const PRIVACY = {
  heading: 'Privacy and local data',
  tagline:
    'Clept makes no network connections, encrypts your history on disk, and states its limits openly.',
  title: 'Privacy',
  description:
    'How Clept stores clipboard history locally, encrypts files with XChaCha20-Poly1305, skips private copies, and handles system permissions on Windows, macOS, and Linux.',
  /** What stays on the computer, and that there are no connections. */
  local: [
    'Clept makes no network connections. There are no accounts, no sync, no automatic update checks, and no telemetry.',
    'Everything lives in one folder: `%LOCALAPPDATA%\\Clept` on Windows, `~/Library/Application Support/Clept` on macOS, or `~/.local/share/Clept` (`$XDG_DATA_HOME/Clept`) on Linux. Inside are `settings.txt` and `history/` (`index`, `clips/`, and `pins/`). File names reveal only the time each item was copied. Set `CLEPT_DIR` before starting Clept to use another folder.',
  ] as string[],
  /** Encryption: what it protects against and what it cannot. */
  encryption: [
    'History files are encrypted on disk with XChaCha20-Poly1305 and never leave your computer.',
    'The key is stored as `Clept history key` in your system credential store: Windows Credential Manager, macOS Login Keychain, or Linux Secret Service (GNOME Keyring, KWallet, or KeePassXC). Encryption protects your history against someone with a copy of the files or against another ordinary user on the same computer. It does not protect against a program running as the same user, which can already read the clipboard and the key.',
    'On Linux without a Secret Service keyring, Clept refuses to store an unencrypted key beside the history and asks whether to run in memory-only mode instead. If the key is removed on any system, nobody can read the old history; Clept tells you and asks before deleting the unreadable files and starting a new history.',
  ] as string[],
  /** Private copies and ignored programs. */
  privateCopies: [
    'Clept does not guess what a password is. Instead it honours the private-copy marks that password managers set: `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`, and `CanIncludeInClipboardHistory` (other than 1) on Windows; `org.nspasteboard.ConcealedType`, `TransientType`, `AutoGeneratedType`, and legacy 1Password/KeeWeb marks on macOS; and `x-kde-passwordManagerHint` (anything other than `public`) on Linux.',
    'You can switch this off with `Skip private copies`. A password copied from a web page or a plain text file has no mark, so Clept keeps it like any text. For programs that set no mark, add them under `Ignore some programs`.',
  ] as string[],
  /** Platform permissions and why each exists. */
  permissions: [
    {
      title: 'Windows (`Win+V` hook)',
      text: 'Windows reserves `Win+V` for itself, so for that shortcut Clept installs a low-level keyboard hook that reacts only to `V` while only the Windows key is held, passes on every other key, and records none. Read the full file in [src/win/hotkey.rs](https://github.com/Microck/clept/blob/main/src/win/hotkey.rs). Any other shortcut uses no keyboard hook.',
    },
    {
      title: 'macOS (input method and optional Accessibility)',
      text: 'macOS exposes the text cursor position only to input methods, so Clept bundles a tiny palette input method (`Clept Text Cursor.app`) that reads no keys and lets the list open where you type. Single-line text pastes without extra permissions. Turning on Clept in Accessibility is optional and lets Clept send `Cmd+V` for multi-line text, pictures, and files.',
    },
    {
      title: 'Linux (desktop permissions)',
      text: 'Clept uses Wayland data-control protocols (or X11) to watch the clipboard. On KDE, `install.sh` writes the full binary path into the desktop file so KWin permits window inspection and paste keys. On GNOME, the bundled Shell extension handles the shortcut, cursor position, and paste keys without leaving your computer.',
    },
  ] as Point[],
  /** Saving nothing to disk, deleting, pausing. */
  control: [
    {
      title: 'Save nothing to disk',
      text: 'Turn on `Save nothing to disk` in settings to keep your history in memory only. Everything is cleared when Clept ends or when the setting is turned off. Items already on disk stay hidden there until the setting is off again, or you can delete them with the button in the settings window.',
    },
    {
      title: 'Pause or skip one copy',
      text: 'Open the tray or menu bar menu and choose `Pause` to stop recording until you switch it off or restart Clept, or choose `Ignore next copy` to skip one copy.',
    },
    {
      title: 'Delete rows or clear history',
      text: 'Press `Del` or `Shift+Backspace` (`Shift+Delete` on macOS) to delete a row, or mark several rows with `Tab` and delete them together. `Clear history...` deletes unpinned items after asking.',
    },
    {
      title: 'Remove everything',
      text: 'Turn off start-at-login, quit Clept, remove the program files and data folder, and delete `Clept history key` from your system credential store. See [Your data](/docs/your-data/) for step-by-step instructions on each system.',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const PLATFORM_DOWNLOADS: PlatformDownload[] = [
  {
    id: 'windows',
    name: 'Windows',
    requirement: 'Windows 10 or 11 (x64; runs on Arm via emulation)',
    shortcut: 'Win+V',
    summary:
      'Per-user installer (no administrator rights) or portable zip. Both keep settings and encrypted history in `%LOCALAPPDATA%\\Clept`.',
    packages: [
      {
        label: 'Installer (recommended)',
        file: `clept-${version}-windows-x64-Setup.exe`,
        note: 'per-user NSIS, Start Menu + uninstaller',
      },
      {
        label: 'Portable zip',
        file: `clept-${version}-windows-x64-portable.zip`,
        note: 'unpack and run clept.exe',
      },
    ],
    notes: [
      'Or install with Scoop: `scoop bucket add microck https://github.com/Microck/scoop-bucket` then `scoop install microck/clept`.',
      'Windows builds are not signed yet, so SmartScreen may warn on the first start and Defender can take 6.5 to 7.6 s the first time (about 0.1 s after that).',
      '`Start with Windows` stays off until you turn it on in the tray menu. Windows gets `Win+V` back when Clept quits.',
    ],
  },
  {
    id: 'macos',
    name: 'macOS',
    requirement: 'macOS 14 Sonoma or newer, Apple silicon only',
    shortcut: 'Ctrl+Option+V',
    summary:
      'Open the disk image and drag `Clept.app` to `Applications` before starting it, so macOS keeps your permissions across runs.',
    packages: [
      {
        label: 'Apple silicon disk image',
        file: `clept-${version}-macos-arm64.dmg`,
        note: 'signed and notarised on tagged releases',
      },
    ],
    notes: [
      'Or install with Homebrew: `brew install --cask Microck/tap/clept`.',
      'Apple silicon only because Blood does not run on Intel Macs.',
      'On first start, Clept asks to enable its small input method so the list opens where you type (without it, the list opens at the mouse pointer).',
      'Single-line text pastes without extra permissions. Turn on Clept in System Settings under Accessibility to paste multi-line text, pictures, and files automatically.',
    ],
  },
  {
    id: 'linux',
    name: 'Linux',
    requirement: 'glibc 2.35+ (Ubuntu 22.04, Debian 12, Fedora 36+), X11 or Wayland',
    shortcut: 'Super+V',
    summary:
      'Unpack the archive and run `./install.sh` (installs into `~/.local` by default, or pass a target directory such as `/usr/local`).',
    packages: [
      {
        label: 'Linux x86-64 archive',
        file: `clept-${version}-linux-x86_64.tar.gz`,
        note: 'binaries, desktop file, GNOME extension, install.sh',
      },
      {
        label: 'Linux arm64 archive',
        file: `clept-${version}-linux-aarch64.tar.gz`,
        note: 'binaries, desktop file, GNOME extension, install.sh',
      },
    ],
    notes: [
      'Run `install.sh` so KDE KWin grants paste permission to the full path in the desktop file and GNOME finds the bundled extension.',
      'On GNOME, enable `Clept` in the Extensions app (sign out and back in once if it does not appear yet). On compositors that let no program take global hotkeys (such as niri and COSMIC), bind `Super+V` to run `clept` in desktop settings.',
      'On X11, ensure `libxkbcommon-x11-0` is installed. Wayland compositors need `ext-data-control` or `wlr-data-control` (GNOME uses XWayland with its extension).',
    ],
  },
];

export const INSTALL = {
  heading: 'Install Clept',
  tagline: `Free, open-source downloads for Windows, macOS, and Linux (v${version}), or build from source.`,
  title: 'Install',
  description: `Download Clept ${version} for Windows, macOS (Apple silicon), and Linux, or build from source.`,
  packageManagers:
    'Install with Scoop (`scoop bucket add microck https://github.com/Microck/scoop-bucket` then `scoop install microck/clept`), Homebrew (`brew install --cask Microck/tap/clept`), or download directly below.',
  source: [
    'Clept is free, open-source software under the AGPL-3.0-only licence, made by one person.',
    'Follow [the build guide](/docs/building/) or [docs/building.md on GitHub](https://github.com/Microck/clept/blob/main/docs/building.md) to build Windows, macOS, or Linux from [Microck/clept](https://github.com/Microck/clept).',
  ] as string[],
  remove: [
    {
      title: 'Windows',
      text: 'Turn off `Start with Windows` and quit Clept. Run `Uninstall.exe` (or delete the portable folder), delete `%LOCALAPPDATA%\\Clept`, and remove `Clept history key` in Windows Credential Manager.',
    },
    {
      title: 'macOS',
      text: 'Turn off `Open at Login` and quit Clept. Delete `Clept.app`, `~/Library/Application Support/Clept`, and `~/Library/Input Methods/Clept Text Cursor.app`, then remove `Clept history key` in Keychain Access.',
    },
    {
      title: 'Linux',
      text: 'Turn off `Start at sign-in` and quit Clept. Remove the files installed under `~/.local` (binaries, desktop file, icon, and GNOME extension), delete `~/.local/share/Clept`, and remove `Clept history key` in Seahorse or KWalletManager.',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const FAQ = {
  heading: 'Frequently asked questions',
  tagline:
    'Short answers about how Clept works, how it protects local data, and known limits.',
  title: 'FAQ',
  description:
    'Answers to common questions about Clept on Windows, macOS, and Linux: platforms, shortcuts, limits, encryption, private copies, and troubleshooting.',
  /** Three categories with the ids basics, privacy and problems. */
  categories: [
    {
      id: 'basics',
      title: 'Basics',
      items: [
        {
          question: 'Which systems does Clept run on?',
          answer: [
            'Windows 10 and 11 (x64, and Arm through Windows emulation), macOS 14 or newer on Apple silicon (Intel Macs are not supported because Blood does not run on them), and Linux on x86-64 and arm64 (glibc 2.35+ on X11 and Wayland).',
            'Default shortcuts are `Win+V` on Windows, `Ctrl+Option+V` on macOS, and `Super+V` on Linux. You can change the shortcut in settings.',
          ],
        },
        {
          question: 'Does Clept replace my system clipboard history permanently?',
          answer: [
            'No. On Windows and KDE, Clept takes over `Win+V` or `Super+V` only while it runs, and hands it back when Clept quits (on KDE, even after a crash).',
            'You can record another shortcut in settings using modifier keys with a letter, digit, or `F1` to `F24`, or an `F` key alone. `Ctrl+V` (`Cmd+V` on macOS) cannot be chosen because Clept uses it to paste.',
          ],
        },
        {
          question: 'What does Clept keep, and what are the limits?',
          answer: [
            'Clept keeps text with its HTML and RTF formatting, PNG pictures with transparency, and file paths. File contents are not stored, so a file that is moved or deleted later cannot be pasted.',
            'Clept skips copies over 50 MB, pictures over 100 million pixels, and the picture Excel adds of copied cells while keeping values, formulas, and formatting. Default limits are 500 items, 200 MB, or 30 days, and the oldest unpinned item goes first.',
          ],
        },
        {
          question: 'Will Clept add sync, snippets, or AI?',
          answer: [
            'No. Clept has no accounts, no sync, no snippets, no AI, and no telemetry. Updates fix bugs, cut time or memory, or finish what is there.',
          ],
        },
      ],
    },
    {
      id: 'privacy',
      title: 'Privacy',
      items: [
        {
          question: 'Does Clept connect to the internet?',
          answer: [
            'No. Clept makes no network connections. Your settings and history stay on your computer in `%LOCALAPPDATA%\\Clept` (Windows), `~/Library/Application Support/Clept` (macOS), or `~/.local/share/Clept` (Linux), or in the folder set by `CLEPT_DIR`.',
          ],
        },
        {
          question: 'Why does Win+V need a keyboard hook on Windows?',
          answer: [
            'Windows reserves `Win+V` for itself, so the Windows version uses a low-level keyboard hook to catch `V` while only the Windows key is held. It passes on every other key and records none.',
            'You can inspect the hook in [src/win/hotkey.rs](https://github.com/Microck/clept/blob/main/src/win/hotkey.rs). If you choose any other shortcut in settings, Clept uses no keyboard hook.',
          ],
        },
        {
          question: 'Does Clept save passwords?',
          answer: [
            'Clept skips copies marked private by password managers on Windows, macOS, and Linux. It does not guess what a password is, so a password copied from a web page or a text file is kept like any text.',
            'For programs that set no mark, add them under `Ignore some programs` in settings, or use `Pause` or `Ignore next copy` in the tray menu.',
          ],
        },
        {
          question: 'How is the history encrypted, and what if the key is lost?',
          answer: [
            'History files are encrypted with XChaCha20-Poly1305. The key lives as `Clept history key` in Windows Credential Manager, macOS Login Keychain, or Linux Secret Service. This protects against copied files or another ordinary user of the computer, though not against another program running as your own user.',
            'If the key is gone, nobody can read the old history. Clept says so and asks before deleting the files and starting a new history.',
          ],
        },
      ],
    },
    {
      id: 'problems',
      title: 'Common problems',
      items: [
        {
          question: 'Why does macOS ask for an input method or Accessibility?',
          answer: [
            'macOS only reports the text cursor position to input methods, so Clept includes a small palette input method that reads no keys. If you decline it, the list opens at the mouse pointer instead.',
            'Single-line text pastes without Accessibility. Turning on Clept in Accessibility lets it press `Cmd+V` for multi-line text, pictures, and files.',
          ],
        },
        {
          question: 'Why can Clept not set a shortcut on my Linux Wayland desktop?',
          answer: [
            'Some Wayland compositors (such as niri and COSMIC) do not allow programs to register global shortcuts. Bind `Super+V` in your desktop settings to run `clept`, which opens the list of the running instance.',
            'On GNOME, enable the bundled `Clept` extension in the Extensions app (sign out and back in once after running `install.sh` if it is not listed yet).',
          ],
        },
        {
          question: 'Why can Clept not paste into an administrator window on Windows?',
          answer: [
            'Windows does not let Clept paste into a program that runs as administrator. When an administrator window is in front, `Win+V` opens Windows clipboard history instead.',
          ],
        },
        {
          question: 'Why did the first start on Windows show a warning or take several seconds?',
          answer: [
            'The Windows build is not signed yet, so Windows may warn on the first start and Microsoft Defender can take 6.5 to 7.6 s to check it. Later starts take about 0.1 s.',
          ],
        },
        {
          question: 'Why does Win+V do nothing for a while after a crash?',
          answer: [
            'After a crash, the next start may read every saved item again, and the shortcut does nothing until that finishes. With 9,128 items this took 26 to 27 s in a virtual machine.',
          ],
        },
      ],
    },
  ] as FaqCategory[],
} satisfies PageCopy & Record<string, unknown>;
