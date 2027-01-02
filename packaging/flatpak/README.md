# Flatpak packaging

This folder contains the Flatpak manifest (`io.github.microck.clept.yml`) and AppStream metadata (`io.github.microck.clept.metainfo.xml`) for building Clept locally as a sandboxed Flatpak.

## Building locally

Install the Freedesktop 24.08 runtime, SDK, and Rust/LLVM extensions:

```bash
flatpak install -y flathub \
  org.freedesktop.Platform//24.08 \
  org.freedesktop.Sdk//24.08 \
  org.freedesktop.Sdk.Extension.rust-stable//24.08 \
  org.freedesktop.Sdk.Extension.llvm18//24.08
```

Vendor the locked Cargo dependencies once from the repository root so `flatpak-builder` can compile completely offline inside the build sandbox (the manifest omits `--share=network` at both build and runtime):

```bash
cargo vendor --locked vendor > .cargo/vendor-config.toml
flatpak-builder --user --install --force-clean build-dir packaging/flatpak/io.github.microck.clept.yml
rm -rf vendor .cargo/vendor-config.toml build-dir
```

Note: `org.freedesktop.Sdk.Extension.rust-stable//24.08` must provide Rust 1.99.1 or newer (the toolchain required by Rune in `rust-toolchain.toml`).

## Sandbox limits

Flatpak isolates desktop applications in ways that affect clipboard managers. Read these limits before choosing the Flatpak over the native `.tar.xz` or AUR package:

- **Wayland data-control protocols and XWayland:** Clept captures background copies through `ext-data-control-v1` or `wlr-data-control-v1`, or through XWayland on GNOME (which is why the manifest grants `--socket=x11` alongside `--socket=wayland`). Compositors that hide data-control from sandboxed Wayland clients prevent background clipboard capture.
- **Host application metadata:** The manifest grants read-only access to `host-os` (`/run/host/usr`) and host `xdg-data/applications` so Clept can read host `.desktop` files to detect terminals (for `Ctrl+Shift+V` pasting) and show program names in Settings without access to user files in `$HOME`.
- **Start at sign-in:** Inside Flatpak, Clept requests autostart through `org.freedesktop.portal.Background` instead of writing into the sandbox-private `XDG_CONFIG_HOME/autostart`.
- **KDE Plasma (KWin):** KWin grants `X-KDE-Wayland-Interfaces` (`org_kde_kwin_fake_input` and `org_kde_plasma_window_management`) only when the desktop entry's `Exec=` points to the exact host binary path. Flatpak exports the desktop entry as `flatpak run io.github.microck.clept`, so KWin refuses paste permissions to the sandboxed binary. On KDE Plasma, use the native `.tar.xz` (`install.sh`) or the AUR package instead.
- **GNOME Shell extension:** A Flatpak cannot install GNOME Shell extensions onto the host. Copy the bundled extension from `gnome/` (or `/app/share/gnome-shell/extensions/clept@microck.github.io` inside the Flatpak) to `~/.local/share/gnome-shell/extensions/clept@microck.github.io` on the host and enable it in the Extensions app.
- **Global shortcuts on compositors without global grabs:** On compositors such as niri or COSMIC, bind `Super+V` in desktop settings to `flatpak run io.github.microck.clept`.
- **No network access:** The manifest intentionally omits `--share=network`, enforcing at the sandbox boundary that Clept makes no network connections.
