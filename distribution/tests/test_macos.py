"""Verify that macOS acceptance records native and managed architectures."""

import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from distribution import verify_bindings as bindings


class MacOSAcceptanceTests(unittest.TestCase):
    def test_receipt_target_follows_the_c_binary(self):
        for c_arch, target in (
            ("arm64", "aarch64-apple-darwin"),
            ("x86_64", "x86_64-apple-darwin"),
            ("arm64 x86_64", None),
            ("arm64e", None),
        ):
            with (
                self.subTest(c_arch=c_arch),
                tempfile.TemporaryDirectory() as directory,
            ):
                self.check_receipt_target(Path(directory).resolve(), c_arch, target)

    def test_verified_framework_reuses_the_accepted_receipt_digest(self):
        for replace in (False, True):
            with self.subTest(replace=replace), tempfile.TemporaryDirectory() as directory:
                self.check_receipt_target(
                    Path(directory).resolve(),
                    "arm64",
                    "aarch64-apple-darwin",
                    verify_native=True,
                    replace_receipt=replace,
                )

    def check_receipt_target(
        self, root, c_arch, target, *, verify_native=False, replace_receipt=False
    ):
        library = root / "accepted.dylib"
        receipt_path = root / "build/bindings/acceptance.json"
        dotnet = str(root / "dotnet-x64" / "dotnet")
        argv = ["verify_bindings.py", "--library", str(library)]
        native = SimpleNamespace(version="0.1.0")
        if verify_native:
            argv = ["verify_bindings.py", "--verify-native"]
            native.artifact = root / "Artifacts/CFixture.xcframework"
            native.module = "CFixture"
            native.receipt = root / "Artifacts/native-build.json"
            native.verify = Mock()
            library = native.artifact / "macos-arm64_x86_64/CFixture.framework/CFixture"
            library.parent.mkdir(parents=True)
            if replace_receipt:
                native.verify.side_effect = lambda: native.receipt.write_text(
                    "{}", encoding="utf-8"
                )
        material = b"accepted native fixture"
        library.write_bytes(material)
        digest = hashlib.sha256(material).hexdigest()
        if verify_native:
            native.receipt.write_text(
                json.dumps({"outputs": {library.relative_to(root).as_posix(): digest}}),
                encoding="utf-8",
            )
        with (
            patch("builtins.print"),
            patch("platform.machine", return_value="x86_64"),
            patch.object(bindings, "ROOT", root),
            patch.object(bindings.sys, "argv", argv),
            patch.object(bindings.sys, "platform", "darwin"),
            patch.object(bindings, "select_dotnet_host", return_value=(dotnet, None, False)),
            patch.object(bindings, "macos_dotnet_rid", return_value="osx-x64") as query,
            patch.object(
                bindings.subprocess, "check_output", return_value=c_arch + "\n"
            ) as inspect,
            patch.object(bindings, "prepare_generated"),
            patch.object(bindings, "ffi_product", return_value=native),
            patch.object(bindings, "xcframework", return_value=native),
            patch.object(bindings, "framework_library", return_value=library),
            patch.object(bindings, "file_sha256", wraps=bindings.file_sha256) as hash_library,
            patch.object(bindings, "load") as load,
            patch.object(bindings.subprocess, "run") as run,
            patch.object(bindings, "pack_and_consume", return_value={}) as consume,
        ):
            if replace_receipt:
                with self.assertRaisesRegex(ValueError, "Native receipt changed"):
                    bindings.main()
                native.verify.assert_called_once_with()
                hash_library.assert_not_called()
                run.assert_not_called()
                consume.assert_not_called()
                self.assertFalse(receipt_path.exists())
                return
            if target is None:
                with self.assertRaisesRegex(SystemExit, "C fixture must be thin"):
                    bindings.main()
                run.assert_not_called()
                consume.assert_not_called()
                self.assertFalse(receipt_path.exists())
                return
            bindings.main()

        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        self.assertEqual(receipt["target"], target)
        self.assertEqual(receipt["runtime"], "osx-x64")
        self.assertEqual(receipt["nativeSha256"], digest)
        self.assertEqual(hash_library.call_count, 0 if verify_native else 1)
        compile_arguments = load.return_value.compile_c.call_args.kwargs
        self.assertEqual(compile_arguments["libraries"], [library])
        self.assertEqual(
            inspect.call_args.args[0], ["xcrun", "lipo", "-archs", compile_arguments["output"]]
        )
        self.assertEqual(run.call_args.args[0], [compile_arguments["output"]])
        query.assert_called_once_with(dotnet, cwd=root, env=consume.call_args.args[3])
        self.assertEqual(consume.call_args.args[:3], (dotnet, library, "osx-x64"))
