"""Check the System Permissions Windows acceptance entry point and MSIX fixture."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from distribution import verify_windows as driver

C_FIXTURE = "crates/ffi/tests/c/abi.c"


class WindowsAcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        (self.root / "sdk-tooling.toml").write_text(
            f'[checks.bindings]\nabi_fixture = "{C_FIXTURE}"\n',
            encoding="utf-8",
        )
        self.candidate = self.root / "candidate"
        self.candidate.mkdir()

    def test_cli_selects_static_crt_and_optional_msix_acceptance(self):
        for arguments in ([], ["--packaged-desktop"]):
            with (
                self.subTest(arguments=arguments),
                patch.object(driver, "accept_x64", return_value="x64") as accept,
                patch.object(driver, "check_packaged_desktop", return_value={}) as packaged,
            ):
                driver.main(self.root, arguments)
                self.assertEqual(accept.call_args.args, (self.root,))
                options = accept.call_args.kwargs
                self.assertEqual(options["c_fixture"], C_FIXTURE)
                self.assertEqual(options["c_flags"], ("/MT",))
                if arguments:
                    run = Mock()
                    self.assertEqual(options["sdk_fixture"](self.candidate, run), {})
                    packaged.assert_called_once_with(self.root, self.candidate, run)
                else:
                    self.assertIsNone(options["sdk_fixture"])
                    packaged.assert_not_called()

    def test_msix_fixture_never_runs_on_a_shared_worker(self):
        run = Mock()
        with (
            patch.dict(os.environ, {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "self-hosted"}),
            self.assertRaisesRegex(ValueError, "disposable GitHub-hosted"),
        ):
            driver.check_packaged_desktop(self.root, self.candidate, run)
        run.assert_not_called()
        self.assertEqual(list(self.candidate.iterdir()), [])

    def test_msix_uses_the_verified_candidate_and_hosted_runner(self):
        run = Mock()
        windows = self.root / "Windows"
        with patch.dict(
            os.environ,
            {
                "GITHUB_ACTIONS": "true",
                "RUNNER_ENVIRONMENT": "github-hosted",
                "SYSTEMROOT": str(windows),
            },
        ):
            result = driver.check_packaged_desktop(self.root, self.candidate, run)
        work = self.candidate / "msix"
        self.assertEqual(result, {})
        self.assertCountEqual(
            [file.name for file in (work / "layout").iterdir()],
            ["Logo44.png", "Logo50.png", "Logo150.png"],
        )
        run.assert_called_once_with(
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
            self.candidate / "abi.exe",
            "-Library",
            self.candidate / "system_permissions.dll",
            cwd=work,
            timeout=180,
        )
