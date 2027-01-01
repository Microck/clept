/*
 * Public copy for Clept's landing pages, written to enquadre's tone and clean-copy discipline.
 * In strings, `backticks` render as code and [text](/path/) renders as a link.
 */

import { version } from '@/lib/shared';
import { COMMIT, COMPARED, HEADLINE_STATS, outcomeSummaryText, SOURCES } from '@/lib/site/benchmarks';

const win9kSearch = COMPARED.find((s) => s.platform === 'windows-x64' && s.clips === 9000)
  ?.rows.find((r) => r.tool === 'Clept')
  ?.metrics.search_ms.toFixed(1);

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

export interface PageCopy {
  heading: string;
  tagline: string;
  title: string;
  description: string;
}

export const HOME = {
  heading: 'Clipboard history, without the bloat',
  tagline: HEADLINE_STATS['windows-x64'].tagline,
  title: 'Clipboard history for Windows, macOS, and Linux',
  description: `Free, offline clipboard history for Windows, macOS, and Linux. Opens in ${HEADLINE_STATS['windows-x64'].open}, idles at ${HEADLINE_STATS['windows-x64'].idle} on Windows, and encrypts history on disk.`,
  demoNote: 'Type to filter, arrow keys to move, `Tab` to mark, `Enter` to paste.',
  steps: [
    {
      title: 'Open',
      text: 'Press `Win+V` on Windows, `Ctrl+Option+V` on macOS, or `Super+V` on Linux to open the list below your text cursor with the latest copy selected.',
    },
    {
      title: 'Find',
      text: 'Type any words in any order to filter, or move with the arrow keys, `Page Up`, and `Page Down`.',
    },
    {
      title: 'Paste',
      text: 'Press `Enter` (`Return` on macOS) to paste into the window you came from, or `Shift+Enter` (`Shift+Return`) to paste plain text.',
    },
  ] as Point[],
  benchmarksNote:
    'Measured on GitHub Actions VMs without a graphics card. Ropy and ClipboardX draw with the GPU on a normal PC, so these times do not show that Clept is faster than either there.',
  features: [
    {
      title: 'Text, images, and files',
      text: 'Keeps plain text with HTML and RTF formatting, PNG images with transparency, and file paths. Re-copying an item moves it to the top instead of duplicating it.',
    },
    {
      title: 'Multi-item paste',
      text: 'Mark rows in order with `Tab` or `Ctrl`+click (`Cmd`+click on macOS). `Enter` joins marked text with line breaks or pastes marked images half a second apart.',
    },
    {
      title: 'Pinned items',
      text: 'Press `Ctrl+P` (`Cmd+P` on macOS) to pin a row. Pinned items skip expiry, ignore history limits, and survive `Clear history...`.',
    },
    {
      title: 'Encrypted local storage',
      text: 'Encrypts history files on disk with XChaCha20-Poly1305 and stores the key in your system keyring. Turn on `Save nothing to disk` for memory-only mode.',
    },
    {
      title: 'Private copy handling',
      text: 'Skips copies marked private by password managers on Windows, macOS, and Linux. Pause recording, skip one copy, or ignore specific apps from settings.',
    },
    {
      title: 'History limits',
      text: 'Keeps up to 500 items, 200 MB, or 30 days by default, dropping the oldest unpinned item first. Drag any edge or corner to resize the list.',
    },
  ] as Point[],
  light: [
    {
      title: 'Plain native tray',
      text: `Runs without a UI framework loaded so Windows idle memory stays at ${HEADLINE_STATS['windows-x64'].idle}.`,
    },
    {
      title: 'Separate CPU-drawn picker',
      text: 'The list runs in a separate Rune process that draws on the CPU, stays warm briefly between uses, and exits after 15 seconds idle so only the tray remains in RAM.',
    },
    {
      title: 'Blood store and search',
      text: win9kSearch
        ? `Storage and filtering run in Blood. With 9,000 saved clips on Windows, search finishes in ${win9kSearch} ms on the CI runner and opens in 46 to 47 ms on real hardware.`
        : 'Storage and filtering run in Blood. With 9,128 saved clips on Windows, the list opens in 46 to 47 ms on real hardware.',
    },
    {
      title: 'Offline and bounded',
      text: 'No accounts, no cloud sync, no snippets, no AI, and no telemetry. Updates fix bugs, cut latency or memory, and polish what exists.',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const SPEED = {
  heading: 'Speed and memory',
  tagline: 'Real-hardware Windows measurements on Windows 10 and Windows 11.',
  title: 'Speed and memory',
  description:
    'Measured open times and memory use of Clept on a Windows 10 desktop and a Windows 11 laptop.',
  times: 'Milliseconds from shortcut press until the list is drawn across 120 presses per row (`Open where you type` off).',
  timesNotes: [
    'On a Windows 11 Arm laptop translating the x64 build, `Open where you type` took 92 ms (median) on or off, or 140 ms when the foreground app was unresponsive.',
    'On the Windows 10 desktop, 3 of 360 presses exceeded 200 ms under 14 to 74% background CPU load. None exceeded 200 ms on the Windows 11 laptop.',
    'For automated cross-tool runs on Windows, macOS, and Linux VMs, see [Benchmarks](/benchmarks/).',
  ] as string[],
  memory: 'Combined memory in megabytes for both Windows processes (tray and picker window).',
  memoryNotes: [
    'Turning `Open where you type` on added 0.5 to 3.5 MB to the tray process on the Arm laptop.',
    'Ten idle minutes used 47 ms of CPU time on the Windows 11 laptop and none measurable on the Windows 10 desktop.',
  ] as string[],
  method: [
    {
      title: 'Hardware',
      text: 'Measured on 2026-12-24 on a Ryzen 5 5600X desktop (Windows 10) and a Core i7-1355U laptop (Windows 11).',
    },
    {
      title: 'First start vs. later starts',
      text: 'First start of an unsigned Windows build took 6.5 to 7.6 s while Microsoft Defender scanned it. Later starts took 0.1 s.',
    },
    {
      title: 'Architecture',
      text: 'The tray runs in native Rust with no UI framework, the picker runs in a separate CPU-rendered Rune process, and storage and search run in Blood.',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const BENCHMARKS = {
  heading: 'Benchmarks',
  tagline: 'Opening time, search time, memory, and package size for Clept and five clipboard tools on matching VMs.',
  title: 'Benchmarks: Clept vs. five clipboard tools',
  description:
    'Opening latency, search latency, idle memory, after-use memory, and install size for Clept, Ropy, Ditto, EcoPaste, CopyQ, and ClipboardX on Windows, macOS, and Linux.',
  intro: [
    `Measured on development commit [${COMMIT}](${SOURCES.clept}), not release v${version}. ${outcomeSummaryText()}`,
  ] as string[],
  race: [
    'GitHub Actions VMs have no graphics card. Ropy and ClipboardX draw with the GPU on a normal PC, so these VM times do not show that Clept is faster than either there.',
  ] as string[],
  tables: [
    'Later presses is the median of 20; search is the median of 11. Compare memory only within one OS because Windows, macOS, and Linux count resident memory differently.',
    'Ditto is Windows-only. CopyQ and ClipboardX have no Linux ARM64 release in the measured versions.',
  ] as string[],
  notCompared:
    'GitHub assigned a processor with no stored rival baseline for this timer. These numbers show Clept alone and are excluded from the comparison count.',
  limits: [
    {
      title: 'Software-rendered VMs',
      text: 'Windows and Linux ran on GitHub Actions VMs without a GPU. A desktop with a graphics card can change the ranking for GPU-rendered tools.',
    },
    {
      title: 'Stored rival baselines',
      text: 'Rivals ran once per machine profile and were stored. Clept ran on a matching processor, OS version, memory size, display, and timer source hash.',
    },
    {
      title: 'macOS first press',
      text: 'Clept ran first on a fresh VM while rivals ran sequentially with Ropy last, which penalizes the first open on a fresh macOS VM.',
    },
    {
      title: 'Idle window before press 1',
      text: 'Press 1 happens about 260 seconds after restart (20 s startup, 180 s idle, 60 s memory sampling).',
    },
    {
      title: 'Different CPUs across history sizes',
      text: '500-clip and 9,000-clip jobs can land on different runner CPUs, so compare across rows within one setup rather than subtracting 500 from 9,000.',
    },
    {
      title: 'Linux X11 only',
      text: 'Linux measurements ran on X11 with Openbox and do not measure Wayland, GNOME, or KDE.',
    },
  ] as Point[],
  method: [
    'Install the pinned release of one tool, raise its history cap only enough to hold the test clips, and record every changed setting.',
    'Copy 500 or 9,000 clips through the system clipboard, 300 ms apart (every tenth clip is an image).',
    'Restart the tool, wait 180 idle seconds, then take 12 memory samples 5 seconds apart.',
    'Trigger the shortcut 21 times. Stop the clock at the first frame reaching 90% of the final image and 90% of its text edge detail.',
    'Run 11 searches timed from the last keystroke to the drawn result, then take 6 memory samples 20 seconds later.',
    'Search and paste 10 clips from oldest to newest. All 10 must return intact or the run fails.',
  ] as string[],
  data: ' holds every trial, package checksum, machine spec, and setting override.',
  sources: [
    `Source harnesses and baselines: [bench/README.md](${SOURCES.method}), [windows/baseline.json.gz](${SOURCES.windows_rivals}), [desktop/baseline.json.gz](${SOURCES.desktop_rivals}), [windows/tools.json](${SOURCES.windows_tools}), and [desktop/tools.json](${SOURCES.desktop_tools}).`,
  ] as string[],
} satisfies PageCopy & Record<string, unknown>;

export const PRIVACY = {
  heading: 'Privacy and local data',
  tagline: 'No network connections, XChaCha20-Poly1305 encryption on disk, and minimal OS permissions.',
  title: 'Privacy',
  description:
    'How Clept stores encrypted clipboard history locally, skips private copies, and uses OS permissions on Windows, macOS, and Linux.',
  local: [
    'Clept makes no network connections: no accounts, no sync, no update checks, and no telemetry.',
    'Data stays in one folder (`%LOCALAPPDATA%\\Clept`, `~/Library/Application Support/Clept`, or `~/.local/share/Clept`). Set `CLEPT_DIR` to relocate it. File names contain only copy timestamps.',
  ] as string[],
  encryption: [
    'History files are encrypted on disk with XChaCha20-Poly1305. The key lives as `Clept history key` in Windows Credential Manager, macOS Login Keychain, or Linux Secret Service (GNOME Keyring, KWallet, or KeePassXC).',
    'Encryption protects against copied files or another user on the same machine. It cannot protect against a process running as your own user, which can already read the clipboard and keyring.',
    'On Linux without a Secret Service keyring, Clept refuses to write a plaintext key beside the history and offers memory-only mode instead. If the key is deleted, Clept asks before wiping the unreadable history.',
  ] as string[],
  privateCopies: [
    'Clept honors standard password-manager clipboard marks: `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`, and `CanIncludeInClipboardHistory` (other than 1) on Windows; `org.nspasteboard.ConcealedType`, `TransientType`, `AutoGeneratedType`, and legacy 1Password/KeeWeb marks on macOS; and `x-kde-passwordManagerHint` (other than `public`) on Linux.',
    'Passwords copied from a browser page or text file carry no mark and are stored as normal text. Add unmarked apps under `Ignore some programs` in settings.',
  ] as string[],
  permissions: [
    {
      title: 'Windows (`Win+V` hook)',
      text: 'Windows reserves `Win+V`, so Clept uses a low-level keyboard hook only for `Win+V` ([src/win/hotkey.rs](https://github.com/Microck/clept/blob/main/src/win/hotkey.rs)). Any other shortcut uses no hook.',
    },
    {
      title: 'macOS (input method and optional Accessibility)',
      text: 'macOS reports the text cursor position only to input methods, so Clept bundles a palette input method (`Clept Text Cursor.app`) that reads no keys. Single-line text pastes without extra permissions; Accessibility lets Clept send `Cmd+V` for multi-line text, images, and files.',
    },
    {
      title: 'Linux (desktop permissions)',
      text: 'Uses Wayland data-control protocols or X11. On KDE, `install.sh` writes the binary path into the desktop file so KWin permits paste keys. On GNOME, the bundled Shell extension handles shortcuts, cursor position, and pasting locally.',
    },
  ] as Point[],
  control: [
    {
      title: 'Save nothing to disk',
      text: 'Keeps history in RAM only and clears it on exit. Existing encrypted files on disk stay hidden until you turn the option off or delete them in settings.',
    },
    {
      title: 'Pause or skip one copy',
      text: 'Choose `Pause` in the tray menu to stop recording until resumed or restarted, or `Ignore next copy` to skip one item.',
    },
    {
      title: 'Delete or clear',
      text: 'Press `Del` or `Shift+Backspace` (`Shift+Delete` on macOS) to remove selected rows. `Clear history...` removes unpinned items.',
    },
    {
      title: 'Remove everything',
      text: 'Disable start-at-login, quit Clept, delete the binaries and data folder, and remove `Clept history key` from your keyring ([Your data](/docs/your-data/)).',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const PLATFORM_DOWNLOADS: PlatformDownload[] = [
  {
    id: 'windows',
    name: 'Windows',
    requirement: 'Windows 10 or 11 (x64; runs on Arm via emulation)',
    shortcut: 'Win+V',
    summary: 'Per-user installer (no admin rights) or portable zip. Data lives in `%LOCALAPPDATA%\\Clept`.',
    packages: [
      {
        label: 'x64 installer (.exe)',
        file: `clept-${version}-windows-x64-Setup.exe`,
        note: 'per-user NSIS',
      },
      {
        label: 'x64 portable (.zip)',
        file: `clept-${version}-windows-x64-portable.zip`,
      },
    ],
    notes: [
      'Unsigned binary: SmartScreen may warn once, and Microsoft Defender can take 6.5 to 7.6 s on first launch (0.1 s after).',
      'Windows gets `Win+V` back when Clept quits.',
    ],
  },
  {
    id: 'macos',
    name: 'macOS',
    requirement: 'macOS 14 Sonoma or newer (Apple silicon)',
    shortcut: 'Ctrl+Option+V',
    summary: 'Drag `Clept.app` to Applications before launching so macOS preserves permissions across updates.',
    packages: [
      {
        label: 'Apple silicon (.dmg)',
        file: `clept-${version}-macos-arm64.dmg`,
        note: 'signed and notarized',
      },
    ],
    notes: [
      'Apple silicon only because Blood does not target Intel Macs.',
      'Allow `Clept Text Cursor.app` to open at the text cursor (otherwise opens at the mouse pointer). Allow Accessibility to paste multi-line text, images, and files automatically.',
    ],
  },
  {
    id: 'linux',
    name: 'Linux',
    requirement: 'glibc 2.35+ (x86-64, arm64), X11 or Wayland',
    shortcut: 'Super+V',
    summary: 'Unpack the archive and run `./install.sh` (installs into `~/.local` by default, or pass a prefix like `/usr/local`).',
    packages: [
      {
        label: 'x86-64 archive (.tar.gz)',
        file: `clept-${version}-linux-x86_64.tar.gz`,
      },
      {
        label: 'arm64 archive (.tar.gz)',
        file: `clept-${version}-linux-aarch64.tar.gz`,
      },
    ],
    notes: [
      'KDE requires `./install.sh` so KWin grants paste permission to the full binary path.',
      'On GNOME, enable `Clept` in the Extensions app (sign out once if it is not listed). On compositors without global hotkeys (niri, COSMIC), bind `Super+V` to run `clept`.',
      'X11 needs `libxkbcommon-x11-0`. Wayland needs `ext-data-control` or `wlr-data-control` (GNOME uses XWayland via its extension).',
    ],
  },
];

export const INSTALL = {
  heading: 'Install',
  tagline: `Native offline builds for Windows, macOS, and Linux (v${version}).`,
  title: 'Install',
  description: `Download Clept ${version} for Windows, macOS (Apple silicon), and Linux, or build from source.`,
  source: [
    'Licensed under AGPL-3.0-only. Platform prerequisites are in the [build guide](/docs/building/).',
  ] as string[],
  remove: [
    {
      title: 'Windows',
      text: 'Turn off `Start with Windows`, quit Clept, run `Uninstall.exe` (or delete the portable folder), delete `%LOCALAPPDATA%\\Clept`, and remove `Clept history key` from Windows Credential Manager.',
    },
    {
      title: 'macOS',
      text: 'Turn off `Open at Login`, quit Clept, delete `Clept.app`, `~/Library/Application Support/Clept`, and `~/Library/Input Methods/Clept Text Cursor.app`, and remove `Clept history key` in Keychain Access.',
    },
    {
      title: 'Linux',
      text: 'Turn off `Start at sign-in`, quit Clept, remove the installed files under `~/.local`, delete `~/.local/share/Clept`, and remove `Clept history key` from your keyring.',
    },
  ] as Point[],
} satisfies PageCopy & Record<string, unknown>;

export const FAQ = {
  heading: 'FAQ',
  tagline: 'Common questions about Clept.',
  title: 'FAQ',
  description:
    'Answers about Clept on Windows, macOS, and Linux: platforms, shortcuts, limits, encryption, private copies, and troubleshooting.',
  categories: [
    {
      id: 'basics',
      title: 'Basics',
      items: [
        {
          question: 'Which systems does Clept run on?',
          answer: [
            'Windows 10 and 11 (x64, and Arm via emulation), macOS 14+ on Apple silicon (Blood does not support Intel Macs), and Linux x86-64/arm64 (glibc 2.35+, X11 and Wayland).',
            'Default shortcuts are `Win+V` (Windows), `Ctrl+Option+V` (macOS), and `Super+V` (Linux).',
          ],
        },
        {
          question: 'Does Clept replace Windows or KDE clipboard history permanently?',
          answer: [
            'No. Clept holds `Win+V` or `Super+V` only while running and returns it on exit.',
            'You can rebind to any modifier plus a letter, digit, or `F1` to `F24`, or a bare function key. `Ctrl+V` (`Cmd+V` on macOS) is reserved for pasting.',
          ],
        },
        {
          question: 'What does Clept store, and what are the limits?',
          answer: [
            'Plain text with HTML and RTF formatting, PNG images with transparency, and file paths (not file contents, so moved or deleted files cannot be pasted).',
            'Single items over 50 MB, images over 100 megapixels, and Excel cell preview images are skipped. Defaults keep 500 items, 200 MB, or 30 days, dropping the oldest unpinned row first.',
          ],
        },
        {
          question: 'Will Clept add sync, snippets, or AI?',
          answer: [
            'No. Updates stay limited to bug fixes, lower latency and memory, and small daily polish.',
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
            'No. Clept makes zero network connections and stores settings and encrypted history locally (or in `CLEPT_DIR`).',
          ],
        },
        {
          question: 'Why does Win+V use a keyboard hook on Windows?',
          answer: [
            'Windows reserves `Win+V`, so Clept uses a low-level hook that watches only for `V` while only `Win` is held and passes every other key untouched ([src/win/hotkey.rs](https://github.com/Microck/clept/blob/main/src/win/hotkey.rs)). Pick any other shortcut in settings to run with no hook.',
          ],
        },
        {
          question: 'Does Clept save passwords?',
          answer: [
            'Clept skips copies marked private by password managers on all three systems. Passwords copied from a browser page or text file carry no mark and are stored unless you add the app under `Ignore some programs`, pause Clept, or choose `Ignore next copy`.',
          ],
        },
        {
          question: 'How is history encrypted, and what happens if the key is lost?',
          answer: [
            'Files are encrypted with XChaCha20-Poly1305 using `Clept history key` in your system keyring. If the key is deleted, old files cannot be decrypted and Clept asks before wiping them and starting fresh.',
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
            'macOS reports the text cursor position only to input methods, so Clept bundles `Clept Text Cursor.app` (which reads no keys). Without it, the list opens at the mouse pointer.',
            'Single-line text pastes without Accessibility. Granting Accessibility lets Clept send `Cmd+V` for multi-line text, images, and files.',
          ],
        },
        {
          question: 'Why can Clept not bind a global shortcut on my Wayland desktop?',
          answer: [
            'Compositors like niri and COSMIC block global shortcut registration. Bind `Super+V` in desktop settings to run `clept`, which opens the running instance.',
            'On GNOME, enable the bundled `Clept` extension in the Extensions app after running `./install.sh`.',
          ],
        },
        {
          question: 'Why can Clept not paste into an administrator window on Windows?',
          answer: [
            'Windows blocks standard processes from sending input to elevated windows. While an administrator window has focus, `Win+V` falls through to Windows clipboard history.',
          ],
        },
        {
          question: 'Why did the first start on Windows warn or take several seconds?',
          answer: [
            'Windows builds are unsigned, so SmartScreen may prompt once and Microsoft Defender takes 6.5 to 7.6 s on first scan. Later starts take 0.1 s.',
          ],
        },
        {
          question: 'Why does the shortcut pause after a crash?',
          answer: [
            'After an unclean exit, Clept rebuilds its index from saved clip files before accepting the shortcut. With 9,128 items this took 26 to 27 s in a VM.',
          ],
        },
      ],
    },
  ] as FaqCategory[],
} satisfies PageCopy & Record<string, unknown>;
