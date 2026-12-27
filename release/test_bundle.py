"""Release checkout and source checks on a small disposable Git tree."""
import hashlib
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import bundle
import stage


class Source(unittest.TestCase):
    def setUp(self):
        root = TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.checkout = Path(root.name) / "checkout"
        self.checkout.mkdir()
        self.target = Path(root.name) / "staged"
        bundle.git(self.checkout, "init", "--quiet")
        for name in ["Cargo.toml", "Cargo.lock", "LICENSE", "LICENSE-EXCEPTION",
                     "rust-toolchain.toml", "build", "src/source.rs"]:
            path = self.checkout / name
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(name.encode())
        (self.checkout / "build").chmod(0o755)
        (self.checkout / ".gitignore").write_bytes(b"/target\n")
        (self.checkout / ".gitattributes").write_bytes(b"src export-ignore\n")
        self.commit = self.save()
        private = self.checkout / "target"
        private.mkdir()
        (private / "scratch").write_bytes(b"generated")
        override = patch.object(stage, "ROOT", self.checkout)
        override.start()
        self.addCleanup(override.stop)

    def save(self):
        bundle.git(self.checkout, "add", "--all")
        bundle.git(self.checkout, "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                   "-c", "core.hooksPath=/dev/null", "commit", "--no-gpg-sign", "-m", "fixture")
        return bundle.git(self.checkout, "rev-parse", "HEAD").decode().strip()

    def invoke(self, commit):
        def fake_stage(_binary, _tag, _arch, destination):
            stage.write_package(destination, "sample", {"pieria": b"binary"})

        with patch.object(stage, "stage", side_effect=fake_stage):
            bundle.bundle(None, "v1.0.0", "x86_64", commit, self.target)

    def test_source_is_complete_repeatable_and_private(self):
        self.invoke(self.commit)
        source = self.target / f"pieria-v1.0.0-source-{self.commit}.tar.gz"
        with tarfile.open(source) as archive:
            self.assertEqual(archive.getmember("pieria/build").mode, 0o755)
            self.assertTrue(all(m.isfile() and m.mtime == 0 for m in archive))
            self.assertEqual(archive.extractfile("pieria/src/source.rs").read(), b"src/source.rs")
            self.assertFalse(any("target" in m.name for m in archive))
        sums = (self.target / "SHA256SUMS").read_text().splitlines()
        self.assertEqual(len(sums), 3)
        self.assertEqual(sums[-1], hashlib.sha256(source.read_bytes()).hexdigest() + "  " + source.name)
        with self.assertRaises(FileExistsError):
            self.invoke(self.commit)
        self.target = self.target.with_name("again")
        self.invoke(self.commit)
        self.assertEqual(source.read_bytes(), (self.target / source.name).read_bytes())

    def test_wrong_or_dirty_checkout_before_binary(self):
        for wrong in ["HEAD", self.commit[:8], "0" * 40]:
            with self.assertRaises(ValueError):
                self.invoke(wrong)
        (self.checkout / "Cargo.toml").write_bytes(b"dirty")
        with self.assertRaises(ValueError):
            self.invoke(self.commit)
        self.assertFalse(self.target.exists())

    def test_links_and_incomplete_source_refused(self):
        link = self.checkout / "linked"
        link.symlink_to("LICENSE")
        with self.assertRaises(ValueError):
            self.invoke(self.save())
        link.unlink()
        (self.checkout / "Cargo.lock").unlink()
        with self.assertRaises(ValueError):
            self.invoke(self.save())
        self.assertFalse(self.target.exists())

    def test_no_finished_manifest_on_failure(self):
        with patch.object(bundle, "write_sources", side_effect=OSError), self.assertRaises(OSError):
            self.invoke(self.commit)
        self.assertEqual(list(self.target.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
