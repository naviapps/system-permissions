#!/usr/bin/env python3
"""Build and check the Windows x64 System Permissions SDK on an owned worker."""

import argparse
import subprocess
from pathlib import Path

from sdk_tooling import artifacts, c_compiler, windows
from sdk_tooling.adapters import support_inputs
from sdk_tooling.c_headers import prepare_generated
from sdk_tooling.native_plan import ffi_product
from sdk_tooling.windows_delivery import (
    TARGET,
    acceptance_source,
    locked_fetch_args,
    stage_verified_library,
)
from sdk_tooling.workspaces import temporary_workspace

ROOT = Path(__file__).resolve().parents[1]
PACKAGED_FIXTURE = "fixtures/acceptance/windows/verify-package.ps1"


def check_packaged_desktop(fixture, library, host, env):
    if env.get("GITHUB_ACTIONS") != "true" or env.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise ValueError("The MSIX fixture requires a disposable GitHub-hosted Windows runner")
    sdk = Path(env["WINDOWSSDKDIR"]) / "bin" / env["WINDOWSSDKVERSION"].rstrip("\\/") / host
    powershell = Path(env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    with temporary_workspace(env["RUNNER_TEMP"], prefix="permissions-msix-") as work:
        subprocess.run(
            [
                str(powershell),
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                str(ROOT / PACKAGED_FIXTURE),
                "-Work",
                work,
                "-SdkBin",
                str(sdk),
                "-Fixture",
                str(fixture),
                "-Library",
                str(library),
            ],
            cwd=work,
            env=env,
            check=True,
            timeout=180,
        )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--packaged-desktop", action="store_true", help="Check an installed MSIX")
    args = parser.parse_args(argv)
    host = windows.host_architecture()
    env, tools = windows.native_msvc_environment(host, target_architecture="x64")

    def inputs():
        values = support_inputs(ROOT)
        if args.packaged_desktop:
            values[PACKAGED_FIXTURE] = artifacts.file_sha256(ROOT / PACKAGED_FIXTURE)
        return acceptance_source(ROOT, match_actions=True, environment=env), values

    before = inputs()
    subprocess.run(locked_fetch_args(), cwd=ROOT, env=env, check=True)
    prepare_generated(ROOT, env=env)
    native = ffi_product(ROOT)
    built = windows.build_library(native, env, tools, "x64", native_host=host)
    workspace = ("--workspace", "--target", TARGET, "--locked", "--offline")
    subprocess.run(
        ("cargo", "clippy", *workspace, "--all-targets", "--", "-D", "warnings"),
        cwd=ROOT,
        env=env,
        check=True,
    )
    subprocess.run(("cargo", "test", *workspace), cwd=ROOT, env=env, check=True)
    native_root = ROOT / ".native-build"
    with (
        artifacts.build_lock(native_root),
        temporary_workspace(native_root, prefix="permissions-acceptance-") as candidate,
    ):
        verified, receipt = windows.verify_artifact(native, "x64", environment=env)
        toolchain = {"backend": "msvc", "host": windows.MSVC_TARGETS[host], "target": TARGET}
        if verified != built or receipt.get("toolchain") != toolchain:
            raise ValueError("Windows x64 library differs from the selected host build")
        library, import_library = stage_verified_library(native, built, candidate, receipt)
        fixture = candidate / "abi.exe"
        c_compiler.compile_c(
            native.ffi / "tests/c/abi.c",
            output=fixture,
            compiler=[tools / "cl.exe"],
            include_dirs=[native.ffi / "include"],
            libraries=[import_library],
            flags=("/MT",),
            style="msvc",
            cwd=candidate,
            env=env,
        )
        windows.require_pe_machine(fixture, "x64")
        subprocess.run((fixture,), cwd=candidate, env=env, check=True)
        if args.packaged_desktop:
            check_packaged_desktop(fixture, library, host, env)
        expected = {file.name: receipt["outputs"][file.name] for file in (library, import_library)}
        if artifacts.hashes((library, import_library), candidate) != expected:
            raise ValueError("Staged Windows files changed during acceptance")
        if before != inputs():
            raise ValueError("SDK inputs changed during Windows acceptance")
        if windows.verify_artifact(native, "x64", environment=env) != (built, receipt):
            raise ValueError("The Windows native build changed during acceptance")
    print(f"Windows x64 nonprompting Rust and C acceptance passed on {host}.")


if __name__ == "__main__":
    main()
