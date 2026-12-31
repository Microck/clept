# Clept build record

The decisions behind Clept, what was measured, and what is left. How to build it is in [building.md](building.md). Update this file when a step finishes.

## Assumptions

1. Apple Silicon only. Blood does not run on Intel Macs.
2. Order: Windows, macOS, then Linux, with GNOME on Wayland last.
3. History persists, encrypted, capped at 500 items, 200 MB and 30 days unless the user sets other limits. Copies marked as private are skipped unless the user switches that off.
4. Enter pastes into the window the user came from. A setting makes it only copy.
5. The hotkey a new user gets, decided 2026-12-23. Any other can be recorded in the settings.

| System | Default | State |
|---|---|---|
| Windows | Win+V | Built, see [Win+V](#winv) |
| Linux | Super+V | Built (X11, Sway, KWin, GNOME via bundled extension; compositors without app hotkeys bind `clept` in desktop settings) |
| macOS | Ctrl+Option+V | Built (changed from Option+V on 2026-12-25 because macOS blocks Option-only shortcuts in password fields and types `√` instead) |

## Tests that decide the design

| Test | State |
|---|---|
| Blood core on Windows, called from Rust | **Passed 2026-12-23.** `scripts/build-core.sh` archives the object files that Blood makes for a DLL, so the core links statically, with no DLL and a static C runtime. 10,000 clips on a Ryzen 5 5600X: list 8.7 ms, save 11.3 ms, search 1.0 to 1.3 ms |
| Rune window with 10,000 items: start time and memory on Windows and macOS | **Passed 2026-12-23, with a change of plan:** the window stays loaded and hidden, and the CPU draws it. Figures below |
| Password hint through XWayland on GNOME | **Passed 2026-12-25.** `x-kde-passwordManagerHint` is read over XWayland and private copies are skipped |

## Where the build stands

| Part | Windows | macOS | Linux |
|---|---|---|---|
| Blood core | Works | Works | Works |
| Window | Works | Works (uses `Hiragino Sans GB` for `Hani`, which is lighter than PingFang) | Works (Rune window on X11/GNOME; hosted input-method popup or layer-shell surface on Wayland) |
| Tray, hotkey, clipboard | Works | Works | Works |

Download-size improvements applied on 2026-12-25 (keeping `opt-level = "s"` because `opt-level = "z"` nearly doubled CPU time on Linux): custom subsetted Inter fonts (`assets/fonts/make-fonts.py`), Rune `png` and `x11` features scoped to platforms that need them, and dynamic `ucrt.lib` with static `libvcruntime`/`libcmt` on Windows.

Left on Windows: a signed build (below), Outlook, Edge, and screen readers.

## Features on Windows, 2026-12-23

| Feature | How it works |
|---|---|
| Paste on Enter | The window hides, the tray waits up to 500 ms for the window the user came from to be in front again, and sends it Ctrl+V. If another window is in front by then, the clip is only copied |
| Deleting | Del and Shift+Backspace delete the highlighted clip, but the selected search text first, if there is any |
| Several items | Tab or Ctrl+click marks rows and numbers them. Enter pastes them in that order. Texts are joined with line breaks, pictures go one by one, 500 ms apart. If the list opens over another window or from the tray menu meanwhile, or on macOS is still open, the next one is only copied, and the rest is left out |
| Pictures | The tray makes the previews and the window asks only for the rows in view |
| Row buttons | The row under a moving pointer shows plain text, pin and delete. They act on that row and leave the highlight alone |
| Delete | Asks first, with a 10 minute pause that ends when Clept restarts or the setting is switched. The setting "Ask before deleting" turns the question off |
| Settings | A window of its own in the same process. Every change is saved at once |
| Private copies | Skipped by default. Password managers mark them |
| Ignored programs | A switch and a checklist. Switched off, the choice stays in the file |
| Save nothing to disk | History lives in memory. What is on disk stays there, hidden, and the settings offer to delete it in two steps |
| Encryption | XChaCha20-Poly1305 (`chacha20poly1305`), a new nonce for each file. The key is in the Windows Credential Manager as "Clept history key" |
| Screen reader | Both windows, the question and every button have names and roles. Checked through UI Automation, not yet with Narrator or NVDA |

Files, in `%LOCALAPPDATA%\Clept` or `CLEPT_DIR`: `settings.txt`, and `history/` with `index`, `clips/` and `pins/`. File names give away only the time of the copy.

`settings.txt` has one line for each setting, and all of them are needed. Clept says which line is wrong and ends, as going on with other settings could save what the user wanted kept off the disk. It reads the file at its start only.

Choices and limits:

- **A lost key means a lost history.** Clept says so and asks before it deletes the files and starts a new one.
- **Clip files that cannot be decrypted stay on disk, and Clept tries them again at every start.** One of them makes each start read every clip file.
- **After a crash the next start may read every clip file too.** Until that is done the hotkey does nothing. With 9,128 clips it took 26 to 27 s on the virtual machine right after it started up, against 1.2 to 1.3 s with a good index. The default limit is 500 clips.
- **Memory-only history is gone** when the mode is switched off or Clept ends. The history on disk then shows again.
- **Joined texts lose their formatting.**
- **Clept cannot paste into a program that runs as administrator.** Windows blocks it.
- **Opened from the tray icon, the list only copies,** as no window was in front.
- **A hotkey that another program has never reaches Clept while recording,** so "Used by another program" shows mostly at the start. Win+V does reach it.
- **Programs show by the name in the file's description** ("Windows Explorer"), and by file name when there is none. The settings file keeps the file name.
- **Excel's picture of the copied cells is not kept.** Values, formulas and formatting are.
- **The two buttons beside the search field are not in the Tab order,** because Tab marks rows. Ctrl+comma opens the settings.
- **The trash icon leaves the highlight on its clip.** When the highlighted clip goes, the row that takes its place is highlighted.
- **The history of the first trial builds is not carried over,** as it was not encrypted.
- **Word drops the colour of a pasted text when its own setting says so.** With the setting "merge formatting" it does the same to any other program's text pasted with Ctrl+V, so Clept cannot change it. Bold, tables and pictures stay.

## Opening where the user types

The list opens just below the text cursor, with its left edge there, or above when there is no room below. It always stays inside the work area of that screen. When no place is found in 40 ms, the list opens at the mouse pointer by the same rules. The setting "Open where you type" turns this off. The list then opens near the top of the screen under the pointer.

Windows has no single way to ask, so Clept tries these in order, on a thread of its own, while the list is on its way to the window:

| | Way | For |
|---|---|---|
| 1 | The system caret (`GetGUIThreadInfo`) | Most programs, with Word, Excel, Notepad and consoles |
| 2 | The accessible caret (`OBJID_CARET`) | Browsers and programs built on them, such as VS Code |
| 3 | UI Automation | Only Explorer, Start, Settings and Windows Terminal, which answer nothing else |
| 4 | The mouse pointer | All others |

Checked on 2026-12-24 with made-up text, against the cursor that blinks in a screenshot. "Off by" is from the cursor to the left edge of the list.

| Program | Windows 11 Arm, 175% scaling | Windows 10, 100% scaling |
|---|---|---|
| Notepad: in the middle, near the bottom, near the right edge | Right | Right |
| Firefox 162: page and address bar, first press after each of five starts | Right, 5 of 5 | Without the early request (below), at the pointer in 3 of 3 starts. Right after that |
| Chrome or Helium, the same | Helium: right, 5 of 5, off by 0 to 1 pixel | Chrome 159: the same as Firefox |
| VS Code: text and search field, first press after each of three starts | Not installed | Right, 4 of 4 |
| Word 16: empty page, text | Right | No licence |
| Excel 16: a chosen cell, a cell being edited | Right, off by 0 to 1 pixel | No licence |
| Explorer: address bar, search | Address bar: right in 10 of 12 presses, the other two at the pointer. Search: right, 8 of 8 | Not tried |
| Windows Terminal, classic console | Right | Not tried |
| A window without a text cursor | At the pointer | At the pointer |
| A program that hangs | At the pointer, or at the cursor when Windows draws it | The same |
| A program that Windows enlarges | Right, off by 1 pixel | Not possible at 100% |

The Windows 10 column is from the build before the early request and before the list could be resized. That PC is no longer used for tests, so nothing was measured there with a later build.

**Not tested: several screens.** An earlier run on the Windows 10 PC with its three screens counted as passed by mistake, as all its windows had opened on the first one. Places on screens to the left of the main one or above it are covered by unit tests only.

**An early request to browsers.** Clept asks Firefox and programs built on Chromium for the text cursor 200 ms after their window comes forward, and drops the answer. The first answer after a browser starts is slow, and on the Windows 10 PC it came after 54 to 90 ms. So without the early request the first press missed the 40 ms in 6 of 6 starts. On the Arm laptop nothing was missed either way, but the first answer came sooner:

| First press after a start, two starts each | Without | With |
|---|---|---|
| Firefox 162 | 10, 24 ms | 6, 12 ms |
| Helium 148 | 19, 20 ms | 6, 10 ms |

It costs each browser about 78 ms of processor time. **Not proven:** that it cures the misses on the Windows 10 PC, where it was never tried.

Milliseconds from the key press until the list is drawn, on the Windows 11 Arm laptop, which has to translate this x64 program. The list was empty. Typical, 95th and worst of 60 presses, 30 for the program that hangs. These figures answer one question only: whether the search for the text cursor costs time. They cannot be compared with those of other PCs.

| | Has the keyboard | Drawn |
|---|---|---|
| Setting off | 7, 13, 22 | 94, 109, 110 |
| At a text cursor | 8, 12, 15 | 93, 108, 109 |
| No text cursor, so at the pointer | 9, 13, 18 | 93, 108, 121 |
| Program that hangs | 54, 63, 64 | 140, 154, 165 |

So the search costs nothing that can be seen, as it runs while the list is on its way, and a program that hangs costs about 50 ms. That laptop misses the target of 50 ms with the setting off too.

**On that laptop any window can take long to appear, with or without Clept.** Minutes before the presses above, a plain test window without any code of Clept took 162 to 222 ms in 24 of its 35 openings, and 3 to 5 ms in 8. In other tests, when the list had been closed a moment before, it often came after 300 to 450 ms, with the setting on or off. During that time every program waits for Windows: even asking where a window is took about 400 ms from another program. So Clept cannot shorten it.

Memory in MB on that laptop after use, translated, with an empty list:

| | Tray | Window |
|---|---|---|
| Setting off | 10.4 | 25.5 |
| Setting on | 10.2 | 25.7 |
| Setting on, no text cursor | 10.3 | 25.5 |
| Setting on, Explorer asked through UI Automation | 12.9 | 25.7 |

After 5 idle minutes Windows had taken all but 1.5 and 2.6 MB back, and neither had used any processor time. Both are far smaller where nothing has to be translated: on the Windows 10 PC they had 1.5 and 7.4 MB after use.

Limits:

- **The first press in Explorer or Windows Terminal can open the list at the pointer.** UI Automation took 39 to 54 ms the first time and about 9 to 18 ms after that, and Clept waits no longer than 40. In the last run two of six presses in the address bar were late.
- **Programs that tell nothing get the list at the pointer.** LibreOffice, Geany, Zed and PowerShell ISE did in earlier trials.
- **Start and Settings are on the list for UI Automation but were not tried with Clept itself.**
- **Screens with different scaling were only checked in unit tests,** as no computer here has them. When the list moves to a screen with more than twice the scaling, Windows may give it the wrong size.

## The size of the list

Any edge or corner of the list can be dragged. Nothing marks them, but the pointer changes on the outermost 4 units, and 12 along both sides of a corner. The scroll bar starts right beside them. Windows itself moves the edge.

- `size 560x420` in `settings.txt` is the width and height at 100% scaling. Less than 360 x 240 is refused: that still holds the search field, five rows and the list of shortcuts.
- **The size is saved when the list closes, and only the sides that the user dragged.** On a screen with less room the list opens smaller, and the saved size stays as it was.
- **A press on an edge is handled at once** (`PointerDispatch::Immediate`), not with the next frame. A tap could be over by then, and the edge would follow a pointer that no longer holds it.
- **The hotkey while the list is open only gives it the keyboard.** Rune's `open` would put it back to the size it opened with.
- **The window works out its own place.** The tray only sends where the user types, or the mouse pointer. Rune gives the screens with their scaling and work area, on macOS and on X11 too, so this is no Windows code.
- **Picture previews get wider in steps of 160 units**, one for each 560 of the list's width. Otherwise a drag would have the tray make each of them again hundreds of times.
- **The text of a row ends after 256 bytes,** as the history keeps no more ready for each clip. By estimate that fills a list of about 1,700 units, or 1,200 with Chinese or Japanese. In a wider one a long text ends before the row does.
- **A mouse press anywhere leaves the keyboard in the search field.** Rune takes it away at a press beside a control, so in earlier builds no key worked after one, not even Escape: after a drag, but also after a press beside the search field or below the last row.
- **The settings show the size** and put the first one back with "Reset".

Unit tests cover the setting, the places with other sizes, which sides are kept, that each edge and corner of the drawn list shows its pointer and starts the right drag, and that the keys work after a press anywhere.

Dragged with real mouse input on 2026-12-24, on the Windows 11 Arm laptop (175% scaling, the x64 programs translated, 500 made-up clips, other work running). All eight edges and corners move the list and leave it open. The size is kept, it stops at the smallest size and at the work area, dragging one side leaves the other alone, and Windows key + Up does not change the saved size. **Not tested:** the shape of the pointer on a real desktop, as Windows showed no pointer there, and a drag from one screen to another.

A plain test window, which only fills itself with one colour and a line, was dragged the same way on that laptop:

| | Clept | Plain window |
|---|---|---|
| From a mouse move until the window has the new size, typical and 95th | 46 to 59, 61 ms | 46 to 56, 48 to 62 ms |
| The same until the new edge is seen on the screen, typical | 144 to 157 ms | 144 to 333 ms |
| Sizes drawn in a second, 560 x 420 | 22 to 24, longest pause 62 to 95 ms | 20 to 21, longest pause 94 to 110 ms |
| Sizes drawn in a second, 1189 x 820 | 23 to 24, longest pause 96 to 111 ms | 14 to 15, longest pause 765 to 770 ms |

So Clept follows the mouse as well as a plain window does there. 22 to 24 sizes a second is not smooth, but that is this laptop: each size cost Clept 16 to 21 ms of processor time when small and 33 to 35 ms when large. How smooth it is on a PC that need not translate it was not measured.

Memory of the window in MB on that laptop, with 500 made-up clips:

| Size | Loaded | Open | Closed again |
|---|---|---|---|
| 560 x 420 | 23 | 38 | 36 to 37 |
| 1200 x 800 | 23 | 60 to 61 | 58 |
| 1682 x 1003, its whole work area | 23 | 69 | 63 to 67 |

At 560 x 420 it did not grow. With an empty list and in turns, the window had 21.4 to 25.5 MB in the build before and 19.7 to 25.6 MB in this one. **A large list costs about 20 to 30 MB more, and the window keeps that while it is closed.**

## Win+V

Windows keeps Win+V for its own history, and `RegisterHotKey` refuses it with error 1409 on Windows 10 (19045) and Windows 11 (26300). So when the chosen hotkey is Win+V, and only then:

1. A keyboard hook (`WH_KEYBOARD_LL`) on a thread of its own swallows V while the Windows key is the only one held, and sends key 0xE8 in its place, which no keyboard has.
2. Clept has registered Windows key + 0xE8 as an ordinary hotkey. So Windows itself wakes Clept and lets it take the keyboard.

The hook passes on every other key and keeps no note of any.

| Way tried | Result |
|---|---|
| Hook and stand-in key | Chosen. On both Windows versions 51 of 51 presses arrived and 51 of 51 times the window could take the keyboard. Windows' panel and the Start menu stay closed. The Windows key alone, Win+Shift+V and Win+Ctrl+V do what they did. A held key counts once |
| Hook alone, as the first draft | Rejected. The Start menu opens when the Windows key is let go, and Windows refuses to hand over the keyboard |
| `DisabledHotkeys` in the registry | Rejected. It works only after Explorer restarts, changes Windows for every program, and leaves Win+V dead when Clept is not running. Its one gain: it also works in front of programs that run as administrator. Someone who has set it already gets Win+V in Clept without the hook |

It costs 20 KB and one thread, and no delay per key that could be measured.

Limits:

- **In front of a program that runs as administrator, Windows' own panel opens.** Windows shows such keys to no ordinary program.
- **With the Start menu open, the list opens without the keyboard,** as with any hotkey.
- **Clept cannot see that another program has a hook for the same keys.** It does see a program that has registered Win+V the ordinary way, and says so.
- **If Clept hangs, Windows waits about 0.3 s for each key,** and may then drop the hook. That is why the hook has its own thread.
- **An unsigned program with a keyboard hook looks more suspicious to antivirus programs.** [AutoHotkey](https://www.autohotkey.com/docs/v2/misc/FalsePositives.htm) names both as reasons for false alarms. Defender found nothing in Clept on the test laptop, but signing matters more now. PowerToys uses the same kind of hook, signed.

## Tested on real PCs, 2026-12-24

Clept ran with its own folder and made-up clips. Win+V was the hotkey, with the hook in place.

| | Windows 10, Ryzen 5600X | Windows 11 laptop, i7-1355U | Windows 11 Arm, 175% scaling |
|---|---|---|---|
| `tests/windows.rs` | Not run, see below | 15 of 15 (five tests, three rounds) | 7 of 7, with the two tests added since |
| Win+V recorded, opens, types, pastes, ten in a row | 5 of 5 | In the tests above | Used by every test below |
| Word and Excel | Not possible, the Office licence has expired | Not installed | 6 of 7, the seventh is the colour in Word (above) |
| Chrome or Helium: text, table, picture, without formatting, several in order | Not run | Chrome, all | Helium, all |
| Firefox, the same | Not run | Not installed | All |
| VS Code, Obsidian | All | Not installed | Not run |
| Notepad, Terminal, Explorer with files | Not run | Explorer | All |
| KeePassXC: skipped, and kept when "Skip private copies" is off | Not run | Both | Not run |

On the Windows 10 PC with three screens, one of them upright, the list opened whole and pasted from each. That was before it could open at the text cursor.

Not tested: Outlook, which was not running and would have opened somebody's mail, Edge on a real PC, and screens with different scaling. Edge failed its one try, on a virtual machine that had almost no memory left, so it needs another.

On the Arm laptop all seven tests also ran in one go, as CI runs them: two of three runs passed. In the other, `a_picked_item_is_pasted` waited in vain for the second of its pastes. It then passed 19 of 19 times alone, and the cause is not known. It is not the wait for the user's window, which was back in front 31 ms after Enter at the latest in 60 tries, where Clept allows 500. The test now says what the field held, for the next time.

**Do not run `tests/windows.rs` on a PC in use.** It makes ordinary copies, and Windows' own history holds 25, so each one can push out one of yours. `cargo test` leaves these tests out.

Milliseconds from the key press until the list is drawn on the screen, over 120 presses. The target is 50 typical and 100 at the 95th percentile.

| Clips | Windows 10: typical, 95th, worst | Laptop: typical, 95th, worst |
|---|---|---|
| 0 | 33, 33, 50 | 34, 35, 38 |
| 500 | 33, 33 to 37, 491 | 31 to 33, 47, 50 |
| 9,128 | 41 to 46, 51 to 52, 271 | 47, 50, 65 |

The first press after a start took 32 to 65 ms. The processor was 14 to 74 percent busy with other work on the first PC and 1 to 40 percent on the laptop. Three of 360 presses on the first PC took over 200 ms, and none on the laptop did. Alt+V, which needs no hook, took as long as Win+V.

Memory in MB, tray and window together. The target is 15.

| | Windows 10 | Laptop |
|---|---|---|
| After start | 8 to 9 | 9 to 10 |
| After use, no clips | 9.1 | 6.4 |
| After use, 500 clips | 14.7 | 14.2 |
| After use, 9,128 clips | **16.7** | **15.2** |
| After 10 idle minutes | 7.8 | 1.3, as Windows took the rest back |

The window takes nearly all of it. Showing rows for the first time costs about 6 to 8 MB, and 9,128 clips cost 1 to 2 MB more than 500. The tray has 0.5 to 1.6 MB.

Ten idle minutes cost 47 ms of processor time on the laptop and none that could be measured on the Windows 10 PC.

Sizes: tray 0.9 MB, window 19.9 MB, packed together 8.1 MB with xz and 11.1 MB as a zip. The target is 10 MB, so the installer has to pack better than zip.

A virtual machine with Windows 11 on Arm showed the rest: the `DisabledHotkeys` way, the message when another program holds Win+V, and that no key counts as held after Win+L and unlocking. `tests/windows.rs` passed 13 of 15 times there with the build before the last. Both misses came at full processor load. One was a fixed wait of 300 ms in the test, which now waits for the event itself.

## No network connections, checked 2026-12-24

Clept opens none. Checked on the finished release programs of version 0.1.0:

| | `clept.exe` | `clept-window.exe` |
|---|---|---|
| Imports from ws2_32, winhttp, wininet | None | None |
| Imports from iphlpapi | None | 9 functions, below |
| Network libraries loaded while in use | None | iphlpapi |
| TCP and UDP endpoints, IPv4 and IPv6, in 1,359 looks | None | None |

The list of imports was read again from the last build of that day, and is the same. The endpoints were watched with an earlier build of 0.1.0.

On the Windows 11 Arm laptop a script looked every few milliseconds, from the start of Clept, while the list was opened four times and searched and the settings were used. The same script did find a socket of each kind that it had opened itself.

The nine functions come from Rune, which watches whether the computer is online: `GetBestInterfaceEx`, `GetBestRoute2`, `GetIfEntry2`, `GetUnicastIpAddressTable`, `NotifyIpInterfaceChange`, `NotifyRouteChange2`, `NotifyUnicastIpAddressChange`, `CancelMibChangeNotify2` and `FreeMibTable`. It also looks up `GetNetworkConnectivityHint` at run time. They read Windows' own tables. Rune asks which route would lead to 1.1.1.1, and sends nothing there.

Rune can also open a socket for its inspector, with its features `tooling`, `hot` or `devtools`. Clept leaves them off. Check this again when Rune's version or features change.

## Signed Windows builds, prices read 2026-12-23

Nothing was bought and no account was made.

| Way | Cost | Catch |
|---|---|---|
| [Microsoft Store](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options) with MSIX | Free | Needs a developer account and Store review. No SmartScreen warning |
| [SignPath Foundation](https://signpath.org/terms.html) | Free | Needs a public repository with an OSI licence and a release. The publisher shown is SignPath Foundation |
| [Azure Artifact Signing](https://azure.microsoft.com/en-us/pricing/details/artifact-signing/) | $9.99 a month | Organisations in the EU can use it, individuals only in the USA and Canada |
| [Certum Open Source](https://certum.store/open-source-code-signing-code.html) | $29 a year with their card and reader already owned, more without | Shows the person's own name |
| Ordinary (OV) certificate | $150 to 300 a year | The key must be on a token or in a cloud store |

Only the Store avoids the SmartScreen warning from the first day. With the others it goes away as the file gains downloads.

## The first Windows build, end to end, 2026-12-23

Tested on a Windows 11 virtual machine, driven by real key presses and clicks.

- `tests/windows.rs` passed 21 times in a row, and 5 more after the code was restructured the same day: text with HTML, three password markers, files, a picture, picking each one, and deleting.
- By hand-written script: Pause, Ignore next copy, Clear history (asks first, keeps pins), Start with Windows on and off, a second start, Quit, Shift+Enter without formatting, both clicks on the tray icon, and the menu from the keyboard.
- 120 copies from a .NET program with Clept running: none failed.

Choices and limits:

- **Clept waits 30 ms before it reads a new copy.** Reading at once made .NET programs fail to copy.
- **A picked clip goes on the clipboard first and moves up in the history a moment later.** A test that looks at the history has to wait for it.
- **With the Start menu open, the window opens without the keyboard.** Windows refuses to hand it over.
- **The first start of an unsigned build that Defender has not seen takes 6.5 to 7.6 s,** then about 0.1 s. Without Defender it takes 0.3 s. Not yet timed with a signed build.

## The end of Pause on macOS, 2026-12-31

macOS only counts copies, so Clept looks at them later. Until now a copy made during Pause was saved when Pause ended before that look.

- **What is on the clipboard when Pause ends stays out of the history,** also when its program has not finished writing it. The next copy goes in. This is for macOS only.
- **A copy made just before Pause is lost if Clept has not finished reading it by then.** Clept cannot tell it from a copy made during Pause.
- **Only one thread at a time uses the pasteboard,** from the start of Clept on. Apple does not say that two may. The menu never waits for a program that takes long to hand over what it promised.
- **If the pasteboard is in use when Pause ends, the menu says "Resuming…" with its tick on,** and copies stay out until Clept has counted. That is mostly over at once. During a stuck promise it can take as long as macOS waits for that program. Choosing "Resuming…" goes back to Pause.
- **Not covered:** a program that raises the count again while it finishes a copy begun in Pause. Clept takes that for a new copy and saves it.

Tried on one GitHub Mac with macOS 15 (run 52974311611, unranked). All tests and all nine scenarios passed, and every version broken on purpose failed as it should. In 200 rounds Clept put a clip back around the end of Pause, and in 178 the two met. It then read the next copy every time.

An earlier run (52967364550) was inconclusive and lost one such copy. The cause is not known, so a rare fault is not ruled out. Not tried: a real click on the menu item in the last run, real programs, and other versions of macOS.

## Putting pictures and long texts back on Windows, 2026-12-31

The clipboard takes each format as a block of memory. Clept now makes the bitmap and the text inside that block, without a copy of its own beside it, and has all blocks ready before it empties the clipboard.

- **When Windows has no memory for a picture or a text, Clept says so once, keeps running and leaves the clipboard as it was.** Before, the tray ended.
- **Only the highest use of memory falls.** One to two seconds later it is the same as before.
- **A picture of 100 million pixels takes longer:** 486 ms from Enter to the clipboard, against 249 ms before. The cause was not looked into.
- **For short texts nobody gains time.** The differences are within the noise.

| Highest memory of the tray, in MB | Before | Now |
|---|---|---|
| Picture 3840 x 2160, flat | 68.0 | 35.5 |
| The same, noise | 136.4 | 103.2 |
| The same, gray and alpha | 67.6 | 51.9 |
| Picture of 100 million pixels, gray | 805.3 | 605.1 |
| Text of 25 million ASCII letters | 146.7 | 79.8 |

For pictures this is the growth while one is put back, as the median of 8 pairs. For the text it is the whole tray, over 30 rounds. That text was on the clipboard 85.5 ms after Enter, against 158.9 ms before.

These are two unranked checks (runs 52966068510 and 52982550142), each on one GitHub machine with Windows Server 2025, of Clept against its own earlier build. Not tried: Windows 10 and 11, Arm, and a refusal for a list of files, for the PNG itself or by the clipboard. Only ASCII was timed on Windows. On Linux the new way took about 10 percent longer for dense Chinese and emoji, and up to 2.1 times as long for text that is cut inside a character.

## A replaced copy on Wayland, 2026-12-31

When another program copies something, the desktop cancels what Clept had put on the clipboard. The Wayland library kept those bytes until the desktop said that the number of that copy is free, which may wait for the desktop's next event. Clept now swaps them for empty data at the cancel.

- **The bytes go when the last program that reads them is done.** No answer of the desktop is needed.
- **A request that already waits is still answered,** also one behind the cancel that was read together with it. The library drops a later one, as before.

Tried on one GitHub machine with Sway 1.9 (run 52958256161, unranked), with three pictures of 44 MB. In all four rounds the memory of the third fell between the two samples around its cancel, 25 ms apart, and Sway had not freed its number by the end. Both builds in that run had this change, so it shows no before and after.

Not tried there: GNOME, KDE, desktops built on Smithay, the newer `ext-data-control` protocol, and a request behind a cancel. A unit test covers the last two, but was not part of that run.

## Where things live

- `src/picker.rs`: the lines the tray and the window send each other. Both programs use it. The tray has the history. The window only shows what the tray sends.
- `src/settings.rs`: the settings file. `src/files.rs` and `src/key.rs`: the encrypted files and their key. `src/preview.rs`: small pictures.
- `window/src/main.rs`: the list, its panel and its question. `window/src/settings.rs`: the settings window. The design is `docs/design/windows.html`.
- `examples/seed.rs`: fills a history with made-up clips, for measuring. The clips need the key of the same Windows user, or the list is empty and the figures mean nothing.
- `src/win.rs`: tray icon, menu, pasting. `src/win/hotkey.rs`: the hotkey, and the hook for Win+V. `src/win/caret.rs`: where the list opens. `src/win/clipboard.rs`: when to read and write the clipboard. `src/win/formats.rs`: what is read and written.
- `core/src/store.blood`: the clip files are the truth, so files change first and the index after. A file that cannot be deleted keeps its row: a clear removes the rest and reports the failure, and a save tries that file again next time.

## The window, measured 2026-12-23

10,000 clips, a 560 x 420 window. "Show" runs from the tray's `show` line until the system lists the window as visible. On the Windows PC the window ran on an invisible desktop, so that nobody was disturbed; the first frame reaching the screen was not timed there.

| | Windows, CPU | Windows, GPU | Mac M5, CPU | Mac M5, GPU |
|---|---|---|---|---|
| Show, first time | 23 ms | 25 ms | 90 ms | 78 ms |
| Show, after that | 10 to 18 ms | 10 to 27 ms | 20 to 26 ms | 18 to 28 ms |
| Memory hidden, after use | 14 MB | 61 MB | 24 MB | 38 MB |

Memory is the private working set on Windows and the footprint on macOS.

- **Why it stays loaded.** Starting a bare Rune window on the Mac takes 150 to 180 ms before anything shows, against a target of 50 ms.
- **Why the CPU draws it.** It shows as fast, and the graphics driver costs 14 to 47 MB for as long as the window is loaded.
- **Over the target:** the first show on the Mac (90 ms).
- **To run a measurement on Windows without disturbing anyone,** use a second desktop (`CreateDesktop`) for windows, and an SSH session for anything that touches the clipboard, since its clipboard is separate.
