#!/usr/bin/env python3
"""Build and check the Windows x64 System Permissions SDK on an owned worker."""

import argparse
import os
import struct
import subprocess
import sys
import zlib
from pathlib import Path

from sdk_tooling import artifacts
from sdk_tooling.cargo_build import rustflags
from sdk_tooling.windows_delivery import TARGET
from sdk_tooling.windows_rust_acceptance import FixtureInventory, RustAcceptance, fixture_executable
from sdk_tooling.workspaces import temporary_workspace

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = "package_identity"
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


def check_packaged_desktop(root, executable, work, environment):
    powershell = Path(environment["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    layout = work / "layout"
    layout.mkdir(parents=True)
    for size in (44, 50, 150):
        (layout / f"Logo{size}.png").write_bytes(transparent_png(size))
    subprocess.run(
        [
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
            executable,
        ],
        cwd=work,
        env=environment,
        check=True,
        timeout=180,
    )


def accept(root, environment, *, packaged_desktop=False):
    if packaged_desktop and (
        environment.get("GITHUB_ACTIONS") != "true"
        or environment.get("RUNNER_ENVIRONMENT") != "github-hosted"
    ):
        raise ValueError("The MSIX fixture requires a disposable GitHub-hosted Windows runner")

    acceptance = RustAcceptance(root, environment)
    acceptance.fetch()
    acceptance.check("--workspace")

    with temporary_workspace(None, prefix="system-permissions-x64-") as work:
        build_dir = work / "build"
        candidate = work / "consumer"
        candidate.mkdir()
        flags = rustflags(acceptance.env)
        acceptance.env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
            [*flags, "-Ctarget-feature=+crt-static"]
        )
        acceptance.build(
            "--release",
            "--package",
            "system-permissions-windows",
            "--example",
            EXAMPLE,
            target_dir=build_dir,
        )
        filename = EXAMPLE + ".exe"
        built = fixture_executable(build_dir / TARGET / "release/examples", filename)
        executable = artifacts.stage_native(built, candidate / filename)
        inventory = FixtureInventory(candidate, (executable,))
        source_error = "System Permissions sources or tools changed during Windows acceptance"
        acceptance.verify_source(source_error)
        acceptance.run(executable, cwd=candidate)
        if packaged_desktop:
            check_packaged_desktop(root, executable, work / "msix", acceptance.env)
        inventory.verify_unchanged("The Rust executable changed during acceptance")

    acceptance.verify_source(source_error)
    output = acceptance.output("system-permissions-windows-")
    receipt = output / "system-permissions-windows.json"
    acceptance.write_receipt(
        receipt,
        {"fixtureExecutables": inventory.hashes, "packagedDesktop": packaged_desktop},
    )
    print(f"Windows x64 nonprompting Rust acceptance passed on {acceptance.host}.")
    print(f"Accepted Windows evidence: {receipt}")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--packaged-desktop", action="store_true", help="Check an installed MSIX")
    args = parser.parse_args(argv)
    if sys.platform != "win32":
        raise SystemExit("Use an owned Windows worker for runtime acceptance")
    accept(ROOT, os.environ, packaged_desktop=args.packaged_desktop)


if __name__ == "__main__":
    main()
