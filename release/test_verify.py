"""Exercise the release policy without credentials, a signing service or a network."""
import hashlib
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import stage
import verify


class Verification(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name) / "package"
        self.commit = "a" * 40
        self.tag = "v1.2.3"
        name = "pieria-v1.2.3-linux-x86_64"
        self.package = self.folder / (name + ".tar.gz")
        self.cli = b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\0\x3e\0" + bytes(44)
        stage.write_package(self.folder, name, {
            "pieria": self.cli, "LICENSE": b"license", "LICENSE-EXCEPTION": b"text",
            "NOTICES": b"notices",
        })
        self.source = self.folder / f"pieria-{self.tag}-source-{self.commit}.tar.gz"
        self.source.write_bytes(b"source fixture")
        self.sums = self.folder / "SHA256SUMS"
        with self.sums.open("a") as stream:
            stream.write(f"{verify.digest(self.source)}  {self.source.name}\n")

    def run_check(self):
        return verify.verify(self.folder, self.tag, self.commit)

    def test_require_all_subjects_and_the_exact_workflow(self):
        with patch.object(subprocess, "run") as gh:
            self.assertEqual(self.run_check(), hashlib.sha256(self.cli).hexdigest())
        self.assertEqual(gh.call_count, 3)
        for call, item in zip(gh.call_args_list, (self.sums, self.package, self.source), strict=True):
            args = call.args[0]
            self.assertEqual(args[:4], ["gh", "attestation", "verify", str(item.resolve())])
            for flag, value in {
                "--hostname": "github.com", "--repo": "Virel0/Pieria",
                "--signer-workflow": "Virel0/Pieria/.github/workflows/attest-linux.yml",
                "--source-ref": "refs/tags/v1.2.3", "--source-digest": self.commit,
                "--signer-digest": self.commit,
                "--predicate-type": "https://slsa.dev/provenance/v1",
            }.items():
                self.assertEqual(args[args.index(flag) + 1], value)
            self.assertIn("--deny-self-hosted-runners", args)
            self.assertTrue(call.kwargs["check"])

    def test_same_bundle_and_public_service_must_both_cover_each_file(self):
        proof = self.folder.parent / "proof"
        proof.mkdir()
        bundle = proof / "attestation.json"
        bundle.write_bytes(b"local fixture")
        with patch.object(subprocess, "run") as gh:
            digest = verify.verify(self.folder, self.tag, self.commit, proof=proof)
            self.assertEqual(digest, hashlib.sha256(self.cli).hexdigest())
        self.assertEqual(gh.call_count, 6)
        for i in range(3):
            local, public = (c.args[0] for c in gh.call_args_list[2*i:2*i+2])
            self.assertEqual(local, public + ["--bundle", str(bundle.resolve())])
            self.assertNotIn("--bundle", public)
        for failure in range(6):
            with patch.object(subprocess, "run", side_effect=[
                *([None] * failure), subprocess.CalledProcessError(1, "gh")
            ]), patch.object(verify, "binary_digest") as read:
                with self.assertRaises(subprocess.CalledProcessError):
                    verify.verify(self.folder, self.tag, self.commit, proof=proof)
                read.assert_not_called()

    def test_proof_must_be_a_single_separate_regular_file(self):
        proof = self.folder.parent / "proof"
        proof.mkdir()
        bundle = proof / "proof.json"
        def decline():
            with patch.object(subprocess, "run") as gh, self.assertRaises(ValueError):
                verify.verify(self.folder, self.tag, self.commit, proof=proof)
            gh.assert_not_called()
        decline()
        bundle.touch()
        decline()
        bundle.unlink()
        bundle.symlink_to(self.sums)
        decline()
        bundle.unlink()
        bundle.write_bytes(b"proof")
        (proof / "extra").touch()
        decline()

    def test_changed_proof_stops_before_opening_the_package(self):
        proof = self.folder.parent / "proof"
        proof.mkdir()
        bundle = proof / "proof.json"
        bundle.write_bytes(b"original")
        with patch.object(subprocess, "run", side_effect=lambda *_a, **_k: bundle.write_bytes(b"changed")), \
                patch.object(verify, "binary_digest") as read, self.assertRaises(ValueError):
            verify.verify(self.folder, self.tag, self.commit, proof=proof)
        read.assert_not_called()

    def test_incomplete_provenance_never_parses_an_archive(self):
        with patch.object(subprocess, "run", side_effect=[
            None, None, subprocess.CalledProcessError(1, "gh")
        ]), patch.object(verify, "binary_digest") as read:
            with self.assertRaises(subprocess.CalledProcessError):
                self.run_check()
            read.assert_not_called()

    def test_refuse_changes_during_check(self):
        def change(path, *_):
            if path == self.source:
                self.package.write_bytes(b"changed")
        with patch.object(verify, "attest", side_effect=change), self.assertRaises(ValueError):
            self.run_check()

    def test_refuse_wrong_pin_or_inconsistent_sources(self):
        with patch.object(verify, "attest"):
            for item in (self.sums, self.source):
                original = item.read_bytes()
                item.write_bytes(original + b"extra")
                with self.assertRaises(ValueError):
                    self.run_check()
                item.write_bytes(original)

    def test_wrong_tag_revision_or_link_never_calls_gh(self):
        with patch.object(subprocess, "run") as gh:
            for tag, revision in [("v0.0.0", self.commit), (self.tag, "a" * 7),
                                  ("../tag", self.commit), (self.tag, "b" * 40)]:
                with self.assertRaises(ValueError):
                    verify.verify(self.folder, tag, revision)
            self.source.unlink()
            self.source.symlink_to(self.package)
            with self.assertRaises(ValueError):
                self.run_check()
            gh.assert_not_called()


if __name__ == "__main__":
    unittest.main()
