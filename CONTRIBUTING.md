# Contributing

Clept is meant to stay small. Bug fixes, lower time or memory, and better platform support are welcome. Open an issue before you write a new feature. Accounts, sync, snippets and AI features will be declined.

## Where things are

| Folder | What | Written in |
|---|---|---|
| `src/` | The tray program: shared logic (`tray.rs`, `settings.rs`, `store.rs`, `picker.rs`) and system modules (`win/`, `mac/`, `linux/`) | Rust |
| `window/` | The list and the settings window | Rust with Rune |
| `core/` | The store: saving, duplicates, search, limits | Blood |
| `palette/` | The macOS palette input method that reports the text cursor | Rust |
| `gnome/` | The GNOME Shell extension for hotkey, cursor position and pasting | JavaScript |
| `packaging/` | Windows NSIS installer, macOS DMG layout, Scoop and Homebrew templates | NSIS, Python, templates |
| `tests/` | Integration tests against the real store and real system clipboards (`windows.rs`, `macos.rs`, `linux.rs`) | Rust |
| `website/` | The `clept.micr.dev` site and docs | Next.js, Fumadocs |

[docs/building.md](docs/building.md) has the tools, versions and commands. [docs/build-record.md](docs/build-record.md) explains why things are the way they are. [docs/design/windows.html](docs/design/windows.html) is the design of both windows, at real size.

## Tests

- **`tests/windows.rs`, `tests/macos.rs` and `tests/linux.rs` replace your clipboard, press keys and close test editors.** They are marked `#[ignore]` and only run when you ask for them. Use a machine or virtual machine nobody is working on.
- Test real behaviour. No mocks.
- A test for a fix should fail without the fix.
- Don't weaken or skip a failing test to get a change through.

## Pull requests

- One goal for each pull request.
- Say which tests you ran and what happened.
- For a change in speed or memory, give the figures before and after, from the same machine.
- After a change of dependencies, run `python3 scripts/third-party-notices.py`.
- No secrets, private clips or local paths, also not in screenshots.

You may use AI tools. Say which tool and model you used and for what. You answer for the whole change, so read and run it first.

## License

Your contribution is licensed under the [GNU Affero General Public License, version 3 only](LICENSE).
