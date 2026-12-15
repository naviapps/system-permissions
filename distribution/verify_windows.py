#!/usr/bin/env python3
"""Build and check the Windows x64 System Permissions SDK on an owned worker."""

import argparse
import os
import struct
import zlib
from functools import partial
from pathlib import Path

from sdk_tooling.manifest import read_section
from sdk_tooling.windows_delivery import accept_x64

PACKAGED_FIXTURE = "fixtures/acceptance/windows/verify-package.ps1"


def transparent_png(size):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    # Each scanline starts with filter 0, followed by transparent RGBA pixels.
    pixels = bytes((1 + 4 * size) * size)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(pixels))
        + chunk(b"IEND", b"")
    )


def check_packaged_desktop(root, candidate, run):
    env = os.environ
    if env.get("GITHUB_ACTIONS") != "true" or env.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise ValueError("The MSIX fixture requires a disposable GitHub-hosted Windows runner")
    powershell = Path(env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    work = candidate / "msix"
    work.mkdir()
    layout = work / "layout"
    layout.mkdir()
    for size in (44, 50, 150):
        (layout / f"Logo{size}.png").write_bytes(transparent_png(size))
    run(
        powershell,
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        root / PACKAGED_FIXTURE,
        "-Work",
        work,
        "-Fixture",
        candidate / "abi.exe",
        "-Library",
        candidate / "system_permissions.dll",
        cwd=work,
        timeout=180,
    )
    return {}


def main(root=None, argv=None):
    root = Path(root or Path(__file__).resolve().parents[1]).resolve()
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--packaged-desktop", action="store_true", help="Check an installed MSIX")
    args = parser.parse_args(argv)
    c_fixture = read_section(root, "checks")["bindings"]["abi_fixture"]
    host = accept_x64(
        root,
        c_fixture=c_fixture,
        c_flags=("/MT",),
        sdk_fixture=partial(check_packaged_desktop, root) if args.packaged_desktop else None,
    )
    print(f"Windows x64 nonprompting Rust and C acceptance passed on {host}.")


if __name__ == "__main__":
    main()
