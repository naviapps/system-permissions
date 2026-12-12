#!/usr/bin/env python3
"""Validate C ownership, .NET contracts and clean, private NuGet consumption."""

import argparse
import json
import subprocess
import sys
from pathlib import Path

from sdk_tooling.adapters import load
from sdk_tooling.artifacts import file_sha256
from sdk_tooling.c_headers import prepare_generated
from sdk_tooling.check_options import macos_dotnet_rid, select_dotnet_host
from sdk_tooling.distribution import load_plan, ordinary_file
from sdk_tooling.dotnet import subprocess_environment
from sdk_tooling.manifest import read_section
from sdk_tooling.native_plan import ffi_product, sdk_relative_path
from sdk_tooling.nuget import retained_notice_files
from sdk_tooling.workspaces import temporary_workspace
from sdk_tooling.xcframework import xcframework

ROOT = Path(__file__).resolve().parents[1]
DOTNET = ROOT / "bindings/dotnet"
PACKAGE_SETTINGS = load_plan(ROOT)["nuget"]
PACKAGE = PACKAGE_SETTINGS["package_id"]
CORE_PROJECT = ordinary_file(ROOT, PACKAGE_SETTINGS["project"])
NUGET_CONFIG = ordinary_file(ROOT, PACKAGE_SETTINGS["nuget_config"])
PACKAGE_DOCUMENTS = {
    "LICENSE": ordinary_file(ROOT, PACKAGE_SETTINGS["license"]),
    "README.md": ordinary_file(ROOT, PACKAGE_SETTINGS["readme"]),
}
WINDOWS_ADAPTER = PACKAGE + ".Windows"
MACOS_C_TARGETS = {"arm64": "aarch64-apple-darwin", "x86_64": "x86_64-apple-darwin"}


def framework_library():
    settings = read_section(ROOT, "checks")["rust_c"]["c"]
    framework = ROOT / sdk_relative_path(ROOT, settings["framework"], "C framework")
    if framework.suffix != ".framework":
        raise ValueError("Select a SystemPermissions framework bundle")
    return framework / framework.stem


def run_managed(dotnet, env, properties, *, verify_style=False):
    projects = read_section(ROOT, "checks")["windows_bindings"]["projects"]
    if not isinstance(projects, list) or len(projects) != 1:
        raise ValueError("Select one SystemPermissions managed acceptance project")
    load("dotnet").run_managed(
        dotnet,
        ordinary_file(ROOT, projects[0]),
        cwd=ROOT,
        env=env,
        properties=properties,
        nuget_config=NUGET_CONFIG if verify_style else None,
        verify_style=verify_style,
    )


def consume_pair(dotnet, packages, version, env, output, *, runtime=None, exclude_paths=()):
    fixtures = read_section(ROOT, "checks")["nuget"]["fixtures"]
    if not isinstance(fixtures, list) or not fixtures:
        raise ValueError("Select at least one SystemPermissions NuGet consumer fixture")
    sources = [ordinary_file(ROOT, fixture).read_text(encoding="utf-8") for fixture in fixtures]
    nuget = load("nuget")
    for source in sources:
        nuget.run_isolated_consumer(
            dotnet,
            packages=packages,
            references={WINDOWS_ADAPTER: version},
            source=source,
            work_parent=output,
            env=env,
            runtime=runtime,
            properties={
                "DefineConstants": "WINDOWS_ADAPTER",
                "Nullable": "enable",
                "TreatWarningsAsErrors": "true",
                "JsonSerializerIsReflectionEnabledByDefault": "false",
            },
            exclude_paths=exclude_paths,
        )


def pack_and_consume(dotnet, library, rid, env, output, *, version, expected_native_sha256):
    if rid.startswith("osx-"):
        staged = output / "native" / rid / "libsystem_permissions.dylib"
        native_sha256 = load("artifacts").stage_file(
            library, staged, expected_sha256=expected_native_sha256
        )
    else:
        # The Windows driver has already staged the DLL beside the C fixture.
        staged = library
        native_sha256 = file_sha256(staged)
        if native_sha256 != expected_native_sha256:
            raise ValueError("Native library changed during binding acceptance")
    packages = output / "packages"
    managed = load("dotnet")
    core_properties = {
        "Version": version,
        "SystemPermissionsRuntimeIdentifier": rid,
        "SystemPermissionsNativeLibrary": str(staged),
    }
    core_env = dict(env, NUGET_PACKAGES=str(output / "core-restore"))
    run_managed(dotnet, core_env, core_properties, verify_style=True)
    # The source fixture builds the core with the same properties and native bytes.
    managed.pack_project(
        dotnet,
        CORE_PROJECT,
        output=packages,
        cwd=ROOT,
        env=core_env,
        properties=core_properties,
        no_build=True,
    )
    managed.pack_project(
        dotnet,
        DOTNET / "src" / WINDOWS_ADAPTER / (WINDOWS_ADAPTER + ".csproj"),
        output=packages,
        cwd=ROOT,
        env=env,
        properties={"Version": version, "SystemPermissionsPackAdapter": "true"},
        nuget_config=NUGET_CONFIG,
        sources=(packages,),
    )
    core, adapter = (packages / f"{name}.{version}.nupkg" for name in (PACKAGE, WINDOWS_ADAPTER))
    audit = load("nuget").audit_package
    runtime_member = f"runtimes/{rid}/native/{staged.name}"
    files = PACKAGE_DOCUMENTS | retained_notice_files(
        ROOT / "ThirdParty", PACKAGE_SETTINGS.get("notice_prefix", "licenses")
    )
    hashes = {
        core.name: audit(
            core,
            expected_files=files,
            expected_sha256={runtime_member: native_sha256},
            runtime_files={runtime_member: staged},
            expected_dependencies=[],
        ),
        adapter.name: audit(
            adapter,
            expected_files=PACKAGE_DOCUMENTS,
            runtime_files={},
            expected_dependencies=[(PACKAGE, f"[{version}]")],
        ),
    }
    consume_pair(
        dotnet,
        [core, adapter],
        version,
        env,
        output,
        runtime=rid,
        exclude_paths=(ROOT / "target", library.parent, staged.parent),
    )
    return hashes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    inputs = parser.add_mutually_exclusive_group()
    inputs.add_argument("--library", type=Path, help="Explicit already source-built test library")
    inputs.add_argument("--feed", type=Path, help="Verify the combined core and adapter packages")
    inputs.add_argument("--managed-only", action="store_true", help="Run the managed source tests")
    inputs.add_argument(
        "--verify-native", action="store_true", help="Verify the tracked framework first"
    )
    args = parser.parse_args()
    if args.feed is None and sys.platform != "darwin":
        raise SystemExit(
            "Use distribution/verify_windows.py to build x64 on an owned Windows worker"
        )
    env = subprocess_environment()
    windows_architecture = "x64" if sys.platform == "win32" else None
    try:
        dotnet, _, _ = select_dotnet_host(env, windows_architecture)
    except ValueError as error:
        raise SystemExit(str(error)) from None
    if args.managed_only:
        run_managed(
            dotnet,
            env,
            {
                "SystemPermissionsNativeLibrary": str(framework_library()),
                # Keep the compiler local, in addition to disabling MSBuild's servers.
                "UseSharedCompilation": "false",
            },
        )
        return
    if args.feed is not None:
        version = ffi_product(ROOT).version
        packages = [args.feed / f"{name}.{version}.nupkg" for name in (PACKAGE, WINDOWS_ADAPTER)]
        runtime = f"win-{windows_architecture}" if windows_architecture else None
        with temporary_workspace(None, prefix="system-permissions-feed-") as work:
            consume_pair(dotnet, packages, version, env, work, runtime=runtime)
        return
    env.update(
        DOTNET_CLI_UI_LANGUAGE="en",
        CARGO_TARGET_DIR=str(ROOT / "target"),
    )
    try:
        rid = macos_dotnet_rid(dotnet, cwd=ROOT, env=env)
    except ValueError as error:
        raise SystemExit(str(error)) from None
    library = args.library.resolve() if args.library else framework_library()
    if not library.is_file():
        raise SystemExit("Build the tracked framework with make native first")
    # Bind the C fixture and staged package to the verified or explicit library bytes.
    native_sha256 = None if args.verify_native else file_sha256(library)
    prepare_generated(ROOT, verify=args.verify_native)
    native = xcframework(ROOT) if args.verify_native else ffi_product(ROOT)
    if args.verify_native:
        expected = (
            native.artifact / "macos-arm64_x86_64" / (native.module + ".framework") / native.module
        )
        if expected != library:
            raise ValueError("Declared C framework differs from the verified native artifact")
        receipt = native.receipt.read_bytes()
        native.verify()
        if native.receipt.read_bytes() != receipt:
            raise ValueError("Native receipt changed during framework verification")
        binary = library.resolve(strict=True).relative_to(ROOT).as_posix()
        native_sha256 = json.loads(receipt)["outputs"][binary]
    output = ROOT / "build/bindings"
    output.mkdir(parents=True, exist_ok=True)
    with temporary_workspace(output, prefix="bindings-") as work:
        abi = work / "abi"
        load("c_compiler").compile_c(
            ROOT / "crates/ffi/tests/c/abi.c",
            output=abi,
            compiler=["xcrun", "clang"],
            include_dirs=[ROOT / "crates/ffi/include"],
            libraries=[library],
            standard="c17",
            flags=["-Xlinker", "-rpath", "-Xlinker", str(library.parent.parent)],
            cwd=ROOT,
            env=env,
        )
        c_arch = subprocess.check_output(
            ["xcrun", "lipo", "-archs", abi], cwd=ROOT, env=env, text=True
        ).strip()
        if c_arch not in MACOS_C_TARGETS:
            raise SystemExit(f"C fixture must be thin arm64 or x86_64 Mach-O, got {c_arch!r}")
        subprocess.run([abi], cwd=ROOT, env=env, check=True)
        packages = pack_and_consume(
            dotnet,
            library,
            rid,
            env,
            work,
            version=native.version,
            expected_native_sha256=native_sha256,
        )
    (output / "acceptance.json").write_text(
        json.dumps(
            {
                "target": MACOS_C_TARGETS[c_arch],
                "runtime": rid,
                "nativeSha256": native_sha256,
                "packages": packages,
                "coverage": [
                    "C ownership and buffers",
                    "managed deterministic contracts",
                    "clean local NuGet consumption",
                ],
                "notRun": [
                    "Windows runtime",
                    "packaged AppCapability fixture",
                    "OS permission prompts",
                    "Settings launch",
                ],
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    print("C ownership, .NET contracts and clean NuGet consumer passed; no OS requests were made.")


if __name__ == "__main__":
    main()
