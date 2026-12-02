import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from package_reference import package
from setup_backend import digest
from setup_reference import install


class ReferenceBundleTests(unittest.TestCase):
    def test_packages_and_installs_only_verified_reference_bytes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            backend = root / "backend.lock.json"
            backend.write_text(json.dumps({"commit": "b" * 40}))
            export = root / "export.json"
            identity = {"source_commit": "a" * 40, "backend_lock_sha256": digest(backend)}
            export.write_text(json.dumps(identity))
            rust = root / "third_party/rust"
            rust.mkdir(parents=True)
            for folder, names in ((root, ("LICENSE", "NOTICE")),
                                  (rust, ("COPYRIGHT", "LICENSE-APACHE", "LICENSE-MIT"))):
                for name in names:
                    (folder / name).write_text(name + "\n")
            binary = root / "release"
            binary.write_bytes(b"reference bytes")
            bundle = package(binary, root, root / "artifacts", "owner/rustgm")
            self.assertEqual(package(binary, root, root / "artifacts", "owner/rustgm"), bundle)
            lock_path = root / "reference.lock.json"
            lock = json.loads(lock_path.read_text())
            with patch("setup_reference.platform.system", return_value="Linux"), \
                 patch("setup_reference.platform.machine", return_value="x86_64"):
                installed = install(root, bundle)
                self.assertEqual(installed.read_bytes(), binary.read_bytes())
                self.assertTrue(installed.stat().st_mode & 0o111)
                with patch("setup_reference.download") as download:
                    self.assertEqual(install(root), installed)
                    download.assert_not_called()
                lock_path.write_text(json.dumps(lock | {"binary_sha256": "0" * 64}))
                with self.assertRaisesRegex(ValueError, "executable SHA-256"):
                    install(root, bundle)
                self.assertEqual(installed.read_bytes(), binary.read_bytes())
                lock_path.write_text(json.dumps(lock))
                export.write_text(json.dumps(identity | {"source_commit": "c" * 40}))
                with self.assertRaisesRegex(ValueError, "does not match this student export"):
                    install(root, bundle)
