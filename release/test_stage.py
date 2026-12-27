"""The archive, independent of the builder's path and clock."""
import hashlib
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import stage


def header(machine):
    return b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\0" + machine.to_bytes(2, "little") + bytes(44)


class Package(unittest.TestCase):
    def test_linux_architecture(self):
        for arch, machine in stage.MACHINES.items():
            stage.check_header(header(machine), arch)
            for wrong in (b"", header(0), header(machine)[:63], b"MZ" + header(machine)):
                with self.assertRaises(ValueError):
                    stage.check_header(wrong, arch)
        with self.assertRaises(ValueError):
            stage.check_header(header(62), "aarch64")

    def test_against_the_workspace_version(self):
        stage.check_tag("v1.2.3", "1.2.3")
        for tag in ("v1.2.4", "v1.2.3/extra", "1.2.3", "main"):
            with self.assertRaises(ValueError):
                stage.check_tag(tag, "1.2.3")

    def test_reproducible_and_no_overwrite(self):
        with TemporaryDirectory() as root:
            first, second = Path(root) / "a", Path(root) / "b"
            entries = {"pieria": b"synthetic data", "LICENSE": b"notice"}
            for target in (first, second):
                stage.write_package(target, "build", entries)
            with self.assertRaises(FileExistsError):
                stage.write_package(first, "build", entries)
            for file in first.iterdir():
                self.assertEqual(file.read_bytes(), (second / file.name).read_bytes())
            archive = first / "build.tar.gz"
            checks = (first / "SHA256SUMS").read_text().splitlines()
            self.assertEqual(checks, [hashlib.sha256(content).hexdigest() + "  " + name
                                      for content, name in [(archive.read_bytes(), archive.name),
                                                            (entries["pieria"], "pieria")]])
            with tarfile.open(archive) as package:
                self.assertEqual(package.getnames(), list(entries))
                self.assertEqual([f.mode for f in package], [0o755, 0o644])
                self.assertTrue(all(m.mtime == 0 and not m.uname for m in package))

    def test_wrong_version_never_produces_an_archive(self):
        with TemporaryDirectory() as root:
            binary, target = Path(root) / "cli", Path(root) / "out"
            binary.write_bytes(header(62))
            with stage.ROOT.joinpath("Cargo.toml").open("rb") as manifest:
                version = stage.tomllib.load(manifest)["workspace"]["package"]["version"]
            with patch.object(stage.subprocess, "run") as call:
                call.return_value.stdout = b"unrelated"
                with self.assertRaises(ValueError):
                    stage.stage(binary, f"v{version}", "x86_64", target)
                self.assertFalse(target.exists())


if __name__ == "__main__":
    unittest.main()
