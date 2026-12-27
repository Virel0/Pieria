"""Exercise the check without a GPU or a media library."""
from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import transcode_check as check


class Check(unittest.TestCase):
    def test_no_silent_cpu_substitution_or_partial_runs(self):
        good = dict(decode_api="vaapi", encode_api="vaapi", codec="h264", format="ts",
                    width=640, height=360, bit_depth=8, pictures=48, segments=1)
        check.verify(good, "vaapi", 1)
        for key, value in dict(decode_api="cpu", encode_api="cpu", segments=True,
                               pictures=47, codec="h265", height=720).items():
            with self.assertRaises(check.Refused):
                check.verify(dict(good, **{key: value}), "vaapi", 1)

    def test_digest_rejected_before_running_even_a_fixture(self):
        with patch.object(check, "run") as run, patch.object(
            sys, "argv", ["check", __file__, "--api", "cpu", "--sha256", "wrong"]
        ), redirect_stdout(StringIO()) as out:
            self.assertEqual(check.main(), 1)
            run.assert_not_called()
            self.assertEqual(json.loads(out.getvalue()), dict(api="cpu", source="avc", passed=False))

    def test_no_names_or_logs_on_subprocess_failure(self):
        with tempfile.TemporaryDirectory() as root:
            binary = Path(root) / "private-name"
            binary.touch()
            with patch.object(check, "exercise", side_effect=OSError("driver secret")), patch.object(
                sys, "argv", ["check", str(binary), "--api", "vaapi"]
            ), redirect_stdout(StringIO()) as out:
                self.assertEqual(check.main(), 1)
                self.assertEqual(json.loads(out.getvalue()),
                                 dict(api="vaapi", source="avc", passed=False))


if __name__ == "__main__":
    unittest.main()
