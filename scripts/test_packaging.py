"""python3 -m unittest discover -s scripts -v"""

import json
import re
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RENDER = ROOT / "scripts/render-manifests.py"


class PackagingTest(unittest.TestCase):
    def sample_sums(self, version: str) -> dict[str, str]:
        return {
            f"clept-{version}-windows-x64-portable.zip": "a" * 64,
            f"clept-{version}-windows-arm64-portable.zip": "b" * 64,
            f"clept-{version}-windows-x64-Setup.exe": "c" * 63 + "1",
            f"clept-{version}-windows-arm64-Setup.exe": "d" * 63 + "2",
            f"clept-{version}-macos-arm64.dmg": "e" * 64,
            f"clept-{version}-linux-x86_64.tar.xz": "1" * 64,
            f"clept-{version}-linux-aarch64.tar.xz": "2" * 64,
            f"clept-{version}-source.tar.gz": "3" * 64,
        }

    def test_render_manifests_resolves_all_templates(self):
        version = "0.2.0"
        sums = self.sample_sums(version)
        with tempfile.TemporaryDirectory() as td:
            dist = Path(td)
            (dist / "SHA256SUMS.txt").write_text(
                "\n".join(f"{digest}  {name}" for name, digest in sums.items()) + "\n",
                encoding="utf-8",
            )
            subprocess.run([sys.executable, str(RENDER), version, str(dist)], check=True)

            outputs = [
                "clept.json",
                "clept.rb",
                "Microck.Clept.yaml",
                "Microck.Clept.installer.yaml",
                "Microck.Clept.locale.en-US.yaml",
                "PKGBUILD",
                "SRCINFO",
            ]
            for name in outputs:
                text = (dist / name).read_text(encoding="utf-8")
                self.assertEqual(re.findall(r"@[A-Z0-9_]+@", text), [], f"leftover token in {name}")

            scoop = json.loads((dist / "clept.json").read_text(encoding="utf-8"))
            self.assertEqual(scoop["version"], version)
            self.assertEqual(scoop["architecture"]["64bit"]["hash"], sums[f"clept-{version}-windows-x64-portable.zip"])
            self.assertEqual(scoop["architecture"]["arm64"]["hash"], sums[f"clept-{version}-windows-arm64-portable.zip"])
            self.assertIn("arm64", scoop["autoupdate"]["architecture"])

            installer = (dist / "Microck.Clept.installer.yaml").read_text(encoding="utf-8")
            self.assertIn(f"InstallerSha256: {sums[f'clept-{version}-windows-x64-Setup.exe'].upper()}", installer)
            self.assertIn(f"InstallerSha256: {sums[f'clept-{version}-windows-arm64-Setup.exe'].upper()}", installer)

            subprocess.run(["bash", "-n", str(dist / "PKGBUILD")], check=True)
            srcinfo = (dist / "SRCINFO").read_text(encoding="utf-8")
            self.assertIn(f"\tsha256sums_x86_64 = {sums[f'clept-{version}-linux-x86_64.tar.xz']}\n", srcinfo)
            self.assertIn(f"\tsha256sums_aarch64 = {sums[f'clept-{version}-linux-aarch64.tar.xz']}\n", srcinfo)

    def test_render_manifests_fails_on_missing_archive(self):
        with tempfile.TemporaryDirectory() as td:
            dist = Path(td)
            (dist / "SHA256SUMS.txt").write_text("a" * 64 + "  clept-0.2.0-source.tar.gz\n", encoding="utf-8")
            res = subprocess.run(
                [sys.executable, str(RENDER), "0.2.0", str(dist)],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("Missing", res.stderr)

    def test_flatpak_metainfo_and_manifest_invariants(self):
        root = ET.parse(ROOT / "packaging/flatpak/io.github.microck.clept.metainfo.xml").getroot()
        self.assertEqual(root.tag, "component")
        self.assertEqual(root.attrib.get("type"), "desktop-application")
        self.assertEqual(root.findtext("id"), "io.github.microck.clept")
        self.assertEqual(root.findtext("project_license"), "AGPL-3.0-only")
        self.assertEqual(root.find("content_rating").attrib.get("type"), "oars-1.1")
        self.assertEqual(root.findtext("launchable"), "io.github.microck.clept.desktop")

        manifest = (ROOT / "packaging/flatpak/io.github.microck.clept.yml").read_text(encoding="utf-8")
        self.assertNotIn("--share=network", manifest)
        self.assertNotIn("--socket=fallback-x11", manifest)
        for arg in [
            "--socket=wayland",
            "--socket=x11",
            "--share=ipc",
            "--filesystem=host-os:ro",
            "--filesystem=xdg-data/applications:ro",
            "--filesystem=xdg-data/flatpak/exports/share/applications:ro",
            "--talk-name=org.freedesktop.secrets",
            "--talk-name=org.kde.StatusNotifierWatcher",
            "--talk-name=org.freedesktop.portal.Desktop",
        ]:
            self.assertIn(arg, manifest)

    def test_windows_crt_config_covers_all_msvc_targets(self):
        cfg = (ROOT / ".cargo/config.toml").read_text(encoding="utf-8")
        self.assertNotIn("[target.x86_64-pc-windows-msvc]", cfg)
        self.assertIn('target_os = "windows"', cfg)
        self.assertIn('target_env = "msvc"', cfg)
        self.assertIn("target-feature=+crt-static", cfg)
        self.assertIn("/DEFAULTLIB:ucrt.lib", cfg)

    def test_desktop_entry_has_kde_interfaces_and_actions(self):
        desktop = (ROOT / "packaging/linux/io.github.microck.clept.desktop").read_text(encoding="utf-8")
        self.assertIn("Exec=clept\n", desktop)
        self.assertIn("Exec=clept settings\n", desktop)
        self.assertIn("Exec=clept quit\n", desktop)
        self.assertIn("X-KDE-Wayland-Interfaces=org_kde_kwin_fake_input,org_kde_plasma_window_management", desktop)


if __name__ == "__main__":
    unittest.main()
