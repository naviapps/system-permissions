"""Exercise native Windows acceptance using owned fixtures and mocked OS effects."""

import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from distribution import verify_windows as driver


def write_pe(path, machine):
    header = b"MZ" + bytes(58) + (64).to_bytes(4, "little")
    path.write_bytes(header + b"PE\0\0" + machine.to_bytes(2, "little"))


class WindowsAcceptanceTests(unittest.TestCase):
    def test_msix_fixture_never_runs_on_a_shared_worker(self):
        with (
            patch.object(driver.subprocess, "run") as run,
            self.assertRaisesRegex(ValueError, "disposable GitHub-hosted"),
        ):
            driver.check_packaged_desktop(
                Path("abi.exe"),
                Path("system_permissions.dll"),
                "x64",
                {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "self-hosted"},
            )
        run.assert_not_called()

    def test_checks_the_same_native_fixture_before_local_and_msix_execution(self):
        for host in ("x64", "arm64"):
            with self.subTest(host=host):
                self.check_route(host, packaged=host == "x64")

    def test_rejects_non_x64_fixture_before_execution(self):
        self.check_route("arm64", fixture_machine=0xAA64, error="target-native x64 PE image")

    def test_detects_changed_staged_library(self):
        self.check_route("x64", change="staged", error="Staged Windows files changed")

    def test_detects_changed_build_receipt(self):
        self.check_route("x64", change="native", error="Windows native build changed")

    def test_detects_changed_source_inputs(self):
        self.check_route("x64", change="source", error="SDK inputs changed")

    def check_route(self, host, *, packaged=False, fixture_machine=0x8664, change=None, error=None):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            if packaged:
                fixture_script = root / driver.PACKAGED_FIXTURE
                fixture_script.parent.mkdir(parents=True)
                fixture_script.touch()
            built = root / ".native-build/windows/win-x64"
            built.mkdir(parents=True)
            dll = built / "system_permissions.dll"
            import_library = built / (dll.name + ".lib")
            dll.write_bytes(b"accepted library")
            import_library.write_bytes(b"accepted import library")
            native = SimpleNamespace(ffi=root / "crates/ffi", library="system_permissions")
            receipt = {
                "toolchain": {
                    "backend": "msvc",
                    "host": driver.windows.MSVC_TARGETS[host],
                    "target": driver.TARGET,
                },
                "outputs": driver.artifacts.hashes((dll, import_library), built),
            }
            tools = root / "msvc"
            env = {}
            first_inputs = {"distribution/verify_windows.py": "a" * 64}
            last_inputs = (
                {"distribution/verify_windows.py": "b" * 64}
                if change == "source"
                else dict(first_inputs)
            )
            executed = []

            def run(command, *, cwd, env, check):
                if isinstance(command[0], Path):
                    fixture = command[0]
                    self.assertEqual(cwd, fixture.parent)
                    staged = cwd / dll.name
                    self.assertEqual(staged.read_bytes(), dll.read_bytes())
                    executed.append(fixture)
                    if change == "staged":
                        staged.write_bytes(b"replacement")

            with (
                patch.object(driver, "ROOT", root),
                patch.object(driver.windows, "host_architecture", return_value=host),
                patch.object(
                    driver.windows, "native_msvc_environment", return_value=(env, tools)
                ) as configure,
                patch.object(driver.windows, "build_library", return_value=built) as build,
                patch.object(
                    driver.windows,
                    "verify_artifact",
                    side_effect=((built, receipt), (built, {} if change == "native" else receipt)),
                ),
                patch.object(driver, "ffi_product", return_value=native),
                patch.object(driver, "prepare_generated"),
                patch.object(driver, "acceptance_source", return_value=("a" * 40, None)),
                patch.object(driver, "support_inputs", side_effect=(first_inputs, last_inputs)),
                patch.object(
                    driver.c_compiler,
                    "compile_c",
                    side_effect=lambda *args, output, **kwargs: write_pe(output, fixture_machine),
                ) as compile_c,
                patch.object(driver.subprocess, "run", side_effect=run),
                patch.object(driver, "check_packaged_desktop") as msix,
            ):
                arguments = ["--packaged-desktop"] if packaged else []
                if error:
                    with self.assertRaisesRegex(ValueError, error):
                        driver.main(arguments)
                else:
                    driver.main(arguments)
                configure.assert_called_once_with(host, target_architecture="x64")
                build.assert_called_once_with(native, env, tools, "x64", native_host=host)
                self.assertEqual(compile_c.call_args.kwargs["flags"], ("/MT",))
                if fixture_machine != 0x8664:
                    self.assertEqual(executed, [])
                else:
                    self.assertEqual(len(executed), 1)
                if packaged:
                    fixture = executed[0]
                    msix.assert_called_once_with(fixture, fixture.parent / dll.name, host, env)
                else:
                    msix.assert_not_called()
