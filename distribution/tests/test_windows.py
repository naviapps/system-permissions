"""Check the System Permissions Windows acceptance entry point and MSIX fixture."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import call, patch

from distribution import verify_windows as driver


class WindowsAcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()

    def test_cli_selects_optional_msix_acceptance(self):
        for arguments in ([], ["--packaged-desktop"]):
            with (
                self.subTest(arguments=arguments),
                patch.object(driver.sys, "platform", "win32"),
                patch.object(driver, "accept") as accept,
            ):
                driver.main(arguments)
                accept.assert_called_once_with(
                    driver.ROOT, os.environ, packaged_desktop=bool(arguments)
                )

    def test_msix_fixture_never_runs_on_a_shared_worker(self):
        environment = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "self-hosted"}
        with (
            patch.object(driver, "RustAcceptance") as acceptance,
            self.assertRaisesRegex(ValueError, "disposable GitHub-hosted"),
        ):
            driver.accept(self.root, environment, packaged_desktop=True)
        acceptance.assert_not_called()

    def test_acceptance_runs_the_same_x64_executable_in_both_modes(self):
        environment = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted"}
        built = self.root / "package_identity.exe"
        built.write_bytes(b"test fixture")
        with (
            patch.object(driver, "RustAcceptance") as session,
            patch.object(driver, "fixture_executable", return_value=built) as identify,
            patch.object(driver, "check_packaged_desktop") as packaged,
        ):
            acceptance = session.return_value
            acceptance.env = dict(environment)
            acceptance.output.return_value = self.root
            driver.accept(self.root, environment, packaged_desktop=True)

        session.assert_called_once_with(self.root, environment)
        acceptance.fetch.assert_called_once_with()
        acceptance.check.assert_called_once_with("--workspace")
        build_dir = acceptance.build.call_args.kwargs["target_dir"]
        acceptance.build.assert_called_once_with(
            "--release",
            "--package",
            "system-permissions-windows",
            "--example",
            "package_identity",
            target_dir=build_dir,
        )
        identify.assert_called_once_with(
            build_dir / driver.TARGET / "release/examples", "package_identity.exe"
        )
        executable = build_dir.parent / "consumer/package_identity.exe"
        acceptance.run.assert_called_once_with(executable, cwd=executable.parent)
        packaged.assert_called_once_with(
            self.root, executable, build_dir.parent / "msix", acceptance.env
        )
        source_error = "System Permissions sources or tools changed during Windows acceptance"
        self.assertEqual(acceptance.verify_source.call_args_list, [call(source_error)] * 2)
        receipt, metadata = acceptance.write_receipt.call_args.args
        self.assertEqual(receipt, self.root / "system-permissions-windows.json")
        self.assertEqual(
            metadata["fixtureExecutables"], {built.name: driver.artifacts.file_sha256(built)}
        )
        self.assertIs(metadata["packagedDesktop"], True)
        self.assertFalse(build_dir.parent.exists())

    def test_msix_uses_the_standalone_rust_executable(self):
        windows = self.root / "Windows"
        environment = {"SYSTEMROOT": str(windows)}
        executable = self.root / "package_identity.exe"
        work = self.root / "msix"
        with patch.object(driver.subprocess, "run") as run:
            driver.check_packaged_desktop(self.root, executable, work, environment)

        self.assertCountEqual(
            [file.name for file in (work / "layout").iterdir()],
            ["Logo44.png", "Logo50.png", "Logo150.png"],
        )
        run.assert_called_once_with(
            [
                windows / "System32/WindowsPowerShell/v1.0/powershell.exe",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                self.root / driver.PACKAGED_FIXTURE,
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
