# The benchmark

This measures Clept and five other clipboard tools in the same way, on the same kind of machine, with the same clips.

`windows/baseline.json.gz` holds the GitHub Windows Server 2025 trials for all five rivals with 500 and 9,000 clips. The processors covered at each length can differ. No laptop run (`windows/laptop.json.gz`) has been recorded yet.

## What these numbers do not say

The machines of GitHub have no graphics card, so Windows draws in software there. A tool that draws with a graphics card may look slower there than on a normal PC. Ropy and ClipboardX are such tools. **No claim that Clept is faster than one of them may rest on these times.** For that there is a second place, a laptop with a graphics card, which is only used by hand: [windows/laptop.md](windows/laptop.md).

## What is measured

| Metric | How |
|---|---|
| First press, ms | The tool was idle for 180 seconds. From pressing its shortcut until its list is drawn. |
| Later presses, ms | The same, the median of 20 more presses. |
| Search, ms | From the last key of a search until its result is drawn, the median of 11 searches. |
| Memory when idle, MiB | The private working set over all processes of the tool, the median of 12 samples. |
| Memory after use, MiB | The same 20 seconds after the searches, 6 samples. |
| Download, bytes | The file that a user downloads. |
| Installed, bytes | Every file in the program's folder after the installation, before the first start. |

**Drawn** means that a person can read it. The timer reads the frames that Windows shows. It takes the first frame that already has 90% of the finished picture and 90% of its detail, such as the edges of letters, and that keeps both. A window that exists, an empty panel or half a fade does not count. `timer/src/judge.rs` has the rule and its tests.

## How a run goes

One run is one tool with one number of clips. `windows/measure.ps1` does it:

1. The timer tests itself three times. It must see a list of its own at once, must not count a panel before its text, which comes 200 ms late on purpose, and must see nothing on a screen that stands still.
2. It measures the floor, the median time over 21 presses to show a plain window that is ready. Tools can be faster than this.
3. It installs the tool from its pinned file, writes the settings in `windows/tools.json` and starts it.
4. It copies the clips, one every 300 ms, through the real clipboard. Every tenth is a picture, the others are texts.
5. It restarts the tool and leaves it alone for 180 seconds. Then come the memory samples, the presses, the searches and the memory again. Windows records the program names in the installation folder as soon as the searches end, while a helper that draws the list may still be running. This check is part of the 20 seconds before the first memory sample.
6. It searches for ten clips from the oldest to the newest, picks each one and reads the clipboard. All ten have to come back, or the run does not count.
7. It stops the tool and checks that it is gone.

There are two lengths of history. 500 clips take 2.5 minutes to copy and are what every push measures. 9,000 take 45 minutes, so they are for a start by hand: `[500, 9000]` as `counts` of the `bench` workflow. A run without a length that the rivals have says so. Nothing is ever put into the history of a tool from a file.

## The tools

`windows/tools.json` pins the version, the official download and its SHA-256, and lists every setting that differs from the default and why. Each tool opens with its own default shortcut. Two rules apply to all:

- The limit of a history is only ever raised, and only as far as the clips need.
- On the disposable Windows machines each tool uses its main download, the installer where there is one. Clept runs its per-user Setup.exe and the installed size includes Uninstall.exe. The portable ZIP stays in the artifacts for the separate memory trace and laptop procedure.

CopyQ needs two changes that the others do not. It has no shortcut until its user picks one, and it hides its window from every screen recorder. Its times are therefore the times of a CopyQ that is set up for this.

Win+V of Windows is left out. It keeps 25 clips, so it cannot hold either history. [Microsoft does not offer it on Windows Server](https://learn.microsoft.com/en-us/answers/questions/2188580/the-windows-key-v-functionality-to-show-clipboard) either, which is what the machines of GitHub run.

## The gate

`gate.py` works out every number from the stored trials and compares Clept with the best rival for each metric. A tie is not a win. When a trial is missing or the evidence is broken, the check fails.

GitHub has machines with different processors, and nobody can choose one. So the baseline holds the rivals once for each kind of machine, and the gate only compares runs from the same processor, memory, graphics, Windows, display and timer. GitHub updates its Windows every few weeks. The version has to be the same, such as 10.0.26100, while another revision is only named in the report.

If the baseline does not know the machine, the report starts with NOT COMPARED and says why. That never counts as a pass. There are two ways out:

- Run the job again (Re-run failed jobs, or the arrow next to the job). It gets another machine, often with another processor.
- Measure the rivals on more machines, as below.

`BLOCKING = False` at the top of `gate.py` is the one switch. While it is off, the check only reports, and names every metric that would have made it fail. When it is on, a metric that Clept loses fails the check, and so does a run that could not be compared. No metric gets a switch of its own.

```bash
python3 -m unittest discover -s bench                  # the tests of the gate
cargo test --manifest-path bench/timer/Cargo.toml      # the tests of the judgement, on any system
python3 bench/gate.py show <folder of a run>
```

## Where it runs

On `windows-2025`, the standard Windows machine of GitHub with [4 processors and 16 GB of memory](https://docs.github.com/en/actions/reference/runners/github-hosted-runners). It is free for a public repository, and each one is thrown away after its job. GitHub does not say which processor it has.

| Start of `bench` | Measures | Expected time, besides building Clept |
|---|---|---|
| A push or a pull request | Clept with 500 clips | 15 minutes |
| By hand, `counts` `[500, 9000]` | Clept with both lengths | 60 minutes, on two machines at once |
| By hand, `rivals` | The five rivals with 500 clips on each of four machines | 70 minutes, all at once |
| By hand, `rivals` and `counts` `[9000]` | The five rivals with 9,000 clips on each of four machines | 5 hours, all at once. GitHub stops a job after 6 |

The tools record everything that is copied, and the driver replaces their settings. So the driver and the timer refuse to run anywhere else, with the one exception of `laptop.md`. Its numbers are in a file of their own, `windows/laptop.json.gz`, and are never mixed with these.

## Making the baseline

1. Start the `bench` workflow with `rivals`. Each machine checks the baseline first. For a processor, Windows version, timer and length of history already covered by all five pinned rivals, it skips the run. Otherwise it measures all five, one after another, so that a set always comes from one processor.
2. Download the runs: `gh run download <run> -p 'rivals-*' -D runs`.
3. Look at `open.bmp` and `search.bmp` of each. They show what the timer saw.
4. Run `python3 bench/gate.py baseline runs/*/*`. If a tool failed on one machine, leave out that machine's folder.
5. Compare the tables that it prints. Two machines with the same processor should be close to each other. If they are not, the numbers are not steady enough for a gate.
6. Commit `windows/baseline.json.gz`.

New sets join the ones that are there. They replace an older set from the same kind of machine. Two machines of one kind in the same round both stay, and the gate takes the median of them. A set of an older timer, or with an older version of a rival, is removed.

## Windows memory diagnostics

Use `desktop_mode=profile` with the `desktop_build` ID of a Windows bench package from the same branch. The job starts the packaged Clept on a disposable desktop, then records each process's private working set and committed bytes at startup, after copying, after restarting, and after closing the list. Finally it stops just the picker and measures how long the tray takes to bring it back on the next shortcut. This short trace never enters the rankings or the baseline.

## Linux and macOS

Set `desktop_build` to an Actions build run ID to check its three native packages. A manual Windows run with `verify` also builds those packages. Every job uses a fresh GitHub machine. The archives in `desktop/tools.json` come from the same releases as the Windows baseline. The driver checks their SHA-256 before extraction.

The Linux jobs use the Ubuntu package of EcoPaste, the CopyQ AppImage, and the Linux archives of Ropy and ClipboardX. The x86_64 field runs on Ubuntu 26.04 because the CopyQ AppImage needs glibc 2.43. On macOS every tool uses its Apple Silicon disk image. The installed size counts the regular files in the extracted application, including helpers and bundled libraries. A symlink does not add another copy of its target.

Ditto has no Linux or macOS build. CopyQ and ClipboardX have no Linux ARM64 build in the pinned releases. A package size says nothing about opening, search, memory or clipboard recall. A machine without permission to observe the screen and post key events cannot supply those timings.

With `desktop_build`, `desktop_mode` selects a package inventory, a setup check or a measurement. The setup check verifies screen access, the timer, the shortcut, search and clipboard recall after a restart. It cannot produce rankings. For measurements use `counts` as on Windows. Set `rivals` for the first run on a new machine or after changing the desktop timer, driver or a pin. Each worker tests the entire native field on one machine. With a matching baseline it measures only Clept. The Windows baseline stays separate.

Linux runs Clept after the other tools. On macOS, Ropy runs last because its request to control System Events can stay on screen after it quits and cover the next tool. The driver leaves that request unanswered.

`desktop_targets` defaults to all three native packages. Pass a JSON list such as `["linux-x86_64","linux-aarch64"]` or `["macos-arm64"]` to run a platform independently. The workflow maps these names to standard hosted machines. The rival list for a platform stays the same.

The desktop timer reads the X11 root window on Ubuntu under Openbox and the main display on macOS. Times end when a screen capture returns. The same pixel judge, self-tests, trial counts, 300 ms copy intervals and recall checks apply. The artifacts include the last open and search frames as grayscale PGM files. Linux sums the private clean and dirty resident pages of the tool and its children. macOS sums their physical footprints. Compare memory only within a platform.

On both desktops the timer waits 300 ms from each successful clipboard write before starting the next one. A slow write never shortens the next interval. The trials include the shortest and longest measured gaps. After a shortcut, a still screen cannot end the observation early. The timer waits up to five seconds for a change and counts the whole delay.

On macOS the timer requests a fresh display frame from `SCScreenshotManager` for every sample. Reusing the last frame of an `SCStream` can miss a lone change after the display has gone quiet. The capture time counts for every application.

Before ranking a Linux or macOS run, the driver counts Clept's encrypted clip files in its disposable history. The ten recall checks can miss losses elsewhere in a long series of copies. A short count fails the job even if every requested clip came back. The artifact records only the count, never the history.

The settings come from `windows/tools.json` with these changes for the native releases.

| Tool | Linux | macOS |
|---|---|---|
| Clept | Super+V | Ctrl+Option+V |
| CopyQ | Ctrl+Shift+F10 | Cmd+Shift+E, since Qt maps Ctrl to Cmd |
| EcoPaste | Alt+C | Option+C |
| Ropy | Ctrl+Shift+D | Ctrl+Shift+D |
| ClipboardX | Alt+V | Cmd+Shift+V |

Each tool gets a temporary home and, on macOS, a fresh unlocked login keychain. The Mac stays awake for the run. The driver starts each Mac app through Launch Services with `open -n -W`, passing its temporary home and settings. Running a bundle’s executable directly from the Actions shell can delay background polling past the 300 ms between copies.

Clept reads its settings in `CLEPT_DIR` and encrypts the history. CopyQ reads its two files under `COPYQ_SETTINGS_PATH`. On macOS its usual 500 ms polling interval and 5,000 ms tolerance can skip several copies. The worker sets `COPYQ_CLIPBOARD_MONITOR_INTERVAL_MS=100` and `COPYQ_CLIPBOARD_MONITOR_TOLERANCE_MS=0` so it can observe copies 300 ms apart.

On macOS the driver sets EcoPaste’s Copy command to Ctrl+Shift+C in its temporary settings. [EcoPaste gives Cmd+C to the search field](https://github.com/ayangweb/EcoPaste/blob/v2.3.0/internal/native/macos/table.go#L310-L318) and its Paste command needs Accessibility approval. The driver reads the clipboard and checks the full text after each pick, as it does for every tool.

ClipboardX starts with `--silent`. On X11 it opens in the centre and hides on blur so that the docked strip does not take the next search out of the list. Its passive panel leaves keyboard focus in the previous app. Before typing the search prefix the timer clicks the search box at (740, 343) on the 1920 × 1080 desktop and clears it. After timing, Alt+V dismisses the panel. The timer checks that the original screen returns, just as it does with Escape for other tools.

In a macOS search field Cmd+A selects the text. The timer checks which window would receive a click at the centre of the change, without clicking it. Only processes traced to the installed application during a trial count, including helpers that exit when the window closes. No job changes screen recording or accessibility permissions.
