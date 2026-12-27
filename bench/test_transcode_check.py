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

    def test_minute_scales_and_checks_every_cut_and_the_last_seek(self):
        def fake(args, _cwd):
            if args[0] == "ffmpeg":
                self.assertIn("testsrc2=size=1920x1080:rate=24:duration=60", args)
                return b""
            self.assertEqual(args[args.index("--height") + 1], "720")
            self.assertEqual(args[args.index("--device") + 1], "1")
            self.assertEqual(args[args.index("--starts") + 1].split(",")[-1], "58000000000")
            parts = 30 - int(args[args.index("--from") + 1])
            return json.dumps(dict(decode_api="vaapi", encode_api="vaapi", codec="h264",
                                   format="ts", width=1280, height=720, bit_depth=8,
                                   pictures=48 * parts, segments=parts))

        with tempfile.TemporaryDirectory() as root, patch.object(check, "check_part") as part, \
                patch.object(check, "run", side_effect=fake), \
                patch.object(check.time, "monotonic", side_effect=[0, 60, 61, 63.0001]):
            times = check.exercise("pieria", "vaapi", "hevc10", 1, Path(root), "minute")
            self.assertTrue(times["full_in_time"])
            self.assertFalse(times["seek_in_time"])
            self.assertEqual(times["seek_ms"], 2000)
            self.assertEqual([c.args[1] for c in part.call_args_list], [*range(30), 29])
            part.assert_called_with(Path(root) / "out29", 29, (1280, 720))

    def test_refuse_a_seek_that_lands_at_another_time(self):
        def fake(args, _cwd):
            if args[0] == "ffprobe":
                stream = dict(codec_name="h264", width=640, height=360, start_time=next(times))
                return json.dumps(dict(streams=[stream]))
            if args[0] == "ffmpeg":
                return b"#header\n" + b"frame\n" * 48
            parts = 3 - int(args[args.index("--from") + 1])
            return json.dumps(dict(decode_api="cpu", encode_api="cpu", codec="h264", format="ts",
                                   width=640, height=360, bit_depth=8, pictures=48 * parts,
                                   segments=parts))

        for last, right in [("5.4", True), ("1.4", False)]:
            times = iter(["1.4", "3.4", "5.4", last])
            with tempfile.TemporaryDirectory() as root, patch.object(check, "run", side_effect=fake):
                args = ("pieria", "cpu", "avc", None, Path(root), "smoke")
                if right:
                    check.exercise(*args)
                else:
                    with self.assertRaises(check.Refused):
                        check.exercise(*args)

    def test_timing_gate_is_explicit_and_preserves_measurements(self):
        for strict, status in [(False, 0), (True, 1)]:
            args = ["check", __file__, "--api", "cpu", "--workload", "hd"]
            if strict:
                args.append("--require-realtime")
            times = dict(full_ms=6001, seek_ms=1100, full_in_time=False, seek_in_time=True)
            with patch.object(check, "exercise", return_value=times), \
                    patch.object(sys, "argv", args), redirect_stdout(StringIO()) as out:
                self.assertEqual(check.main(), status)
                data = json.loads(out.getvalue())
                self.assertEqual(data["workload"], "hd")
                self.assertEqual(data["passed"], not strict)
                self.assertEqual(data["full_ms"], 6001)

    def test_refuse_a_segment_at_the_input_size(self):
        data = dict(streams=[dict(codec_name="h264", width=1920, height=1080)])
        with patch.object(check, "run", return_value=json.dumps(data)), self.assertRaises(check.Refused):
            check.check_part(Path("."), 0, (1280, 720))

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
