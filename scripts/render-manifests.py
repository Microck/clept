#!/usr/bin/env python3
"""Renders release package manifests from packaging/ templates and dist/SHA256SUMS.txt.

    python3 scripts/render-manifests.py <version> <dist-dir>
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFESTS = [
    ("packaging/scoop/clept.json.template", "clept.json"),
    ("packaging/homebrew/clept.rb.template", "clept.rb"),
    ("packaging/winget/Microck.Clept.yaml.template", "Microck.Clept.yaml"),
    ("packaging/winget/Microck.Clept.installer.yaml.template", "Microck.Clept.installer.yaml"),
    ("packaging/winget/Microck.Clept.locale.en-US.yaml.template", "Microck.Clept.locale.en-US.yaml"),
    ("packaging/aur/PKGBUILD.template", "PKGBUILD"),
    ("packaging/aur/.SRCINFO.template", "SRCINFO"),
]
SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
TOKEN_RE = re.compile(r"@[A-Z0-9_]+@")


def parse_sums(sums_path: Path) -> dict[str, str]:
    sums: dict[str, str] = {}
    for raw in sums_path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line:
            continue
        parts = line.split(None, 1)
        if len(parts) != 2 or not SHA256_RE.match(parts[0]):
            raise SystemExit(f"Malformed checksum line in {sums_path}: {raw!r}")
        digest, name = parts[0].lower(), parts[1].lstrip("*")
        sums[name] = digest
    return sums


def require_sum(sums: dict[str, str], filename: str, sums_path: Path) -> str:
    digest = sums.get(filename)
    if not digest:
        raise SystemExit(f"Missing {filename} in {sums_path}")
    return digest


def render(version: str, dist_dir: Path) -> list[Path]:
    sums_path = dist_dir / "SHA256SUMS.txt"
    sums = parse_sums(sums_path)
    tokens = {
        "@VERSION@": version,
        "@SHA256_WINDOWS_X64@": require_sum(sums, f"clept-{version}-windows-x64-portable.zip", sums_path),
        "@SHA256_WINDOWS_ARM64@": require_sum(sums, f"clept-{version}-windows-arm64-portable.zip", sums_path),
        # WinGet manifests require uppercase hex SHA-256 digests.
        "@SHA256_WINDOWS_X64_SETUP@": require_sum(sums, f"clept-{version}-windows-x64-Setup.exe", sums_path).upper(),
        "@SHA256_WINDOWS_ARM64_SETUP@": require_sum(sums, f"clept-{version}-windows-arm64-Setup.exe", sums_path).upper(),
        "@SHA256_MACOS_ARM64@": require_sum(sums, f"clept-{version}-macos-arm64.dmg", sums_path),
        "@SHA256_LINUX_X64@": require_sum(sums, f"clept-{version}-linux-x86_64.tar.xz", sums_path),
        "@SHA256_LINUX_ARM64@": require_sum(sums, f"clept-{version}-linux-aarch64.tar.xz", sums_path),
    }

    written: list[Path] = []
    for template_rel, out_name in MANIFESTS:
        text = (ROOT / template_rel).read_text(encoding="utf-8")
        for token, value in tokens.items():
            text = text.replace(token, value)
        leftover = sorted(set(TOKEN_RE.findall(text)))
        if leftover:
            raise SystemExit(f"Unresolved placeholders in {template_rel}: {', '.join(leftover)}")
        if out_name.endswith(".json"):
            json.loads(text)
        out_path = dist_dir / out_name
        out_path.write_text(text, encoding="utf-8")
        written.append(out_path)
    return written


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit("Usage: render-manifests.py <version> <dist-dir>")
    version, dist_dir = sys.argv[1], Path(sys.argv[2])
    written = render(version, dist_dir)
    print(f"Rendered {len(written)} manifests in {dist_dir}")


if __name__ == "__main__":
    main()
