"""Run a local end-to-end check on one explicit video path.

Use a trusted build. No media, paths, device descriptions, driver text or
decoder logs are included in the report. See docs/decisions/transcode-check.md.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time


# Generated input, output dimensions and number of two-second cuts.
WORKLOADS = {
    "smoke": ("640x360", (640, 360), 3),
    "hd": ("1920x1080", (1280, 720), 3),
    "minute": ("1920x1080", (1280, 720), 30),
}


class Refused(Exception):
    """The selected combination did not pass the check."""


def run(args, cwd):
    return subprocess.run(args, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, timeout=120, check=True).stdout


def digest(file):
    total = hashlib.sha256()
    with file.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            total.update(block)
    return total.hexdigest()


def verify(summary, api, parts, size=(640, 360)):
    # Device names are free-form strings. Never forward the summary itself.
    expected = dict(decode_api=api, encode_api=api, codec="h264", format="ts",
                    width=size[0], height=size[1], bit_depth=8, pictures=48 * parts, segments=parts)
    if not isinstance(summary, dict) or any(
        type(summary.get(k)) is not type(v) or summary[k] != v for k, v in expected.items()
    ):
        raise Refused()


def check_part(directory, part, size):
    # Read independent transport files, never a playlist with arbitrary URIs.
    name = f"seg{part}.ts"
    streams = json.loads(run(["ffprobe", "-v", "error", "-show_entries",
                              "stream=codec_name,width,height,start_time", "-of", "json", name],
                             directory)).get("streams") or [{}]
    begins = streams[0].pop("start_time", None)
    if begins is None or streams != [dict(codec_name="h264", width=size[0], height=size[1])]:
        raise Refused()
    frames = run(["ffmpeg", "-v", "error", "-xerror", "-i", name, "-map", "0:v:0",
                  "-fps_mode", "passthrough", "-f", "framemd5", "-"], directory)
    if sum(not row.startswith(b"#") for row in frames.splitlines()) != 48:
        raise Refused()
    return begins


def exercise(binary, api, source, device, work, workload):
    resolution, size, parts = WORKLOADS[workload]
    starts = ",".join(str(n * 2_000_000_000) for n in range(parts))
    codec = "libx264" if source == "avc" else "libx265"
    pixel = "yuv420p" if source == "avc" else "yuv420p10le"
    # Keep x265's worker pool bounded even on a large machine.
    extra = ["-x265-params", "pools=2:frame-threads=1"] if source == "hevc10" else []
    run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
         f"testsrc2=size={resolution}:rate=24:duration={2 * parts}", "-c:v", codec, "-threads", "2",
         "-pix_fmt", pixel, "-g", "48", "-bf", "0", "-preset", "ultrafast",
         *extra, "-movflags", "+faststart", "input.mp4"], work)
    timings = []
    begins = {}
    for start in (0, parts - 1):
        output = work / f"out{start}"
        output.mkdir()
        args = [binary, "transcode", "input.mp4", output.name, "--video", "0", "--starts",
                starts, "--from", str(start), "--format", "ts",
                "--codec", "h264", "--api", api, "--encoder", api]
        if workload != "smoke":
            args.extend(["--height", str(size[1])])
        if device is not None:
            args.extend(["--device", str(device)])
        before = time.monotonic()
        summary = json.loads(run(args, work))
        elapsed = time.monotonic() - before
        verify(summary, api, parts - start, size)
        for part in range(start, parts):
            # A cut made after seeking must be the full run's cut, not just any two seconds.
            at = check_part(output, part, size)
            if begins.setdefault(part, at) != at:
                raise Refused()
        timings.append(elapsed)
    # Compare unrounded times. These measure the CLI, excluding the independent checks.
    return dict(full_ms=round(timings[0] * 1000), seek_ms=round(timings[1] * 1000),
                full_in_time=timings[0] <= 2 * parts, seek_in_time=timings[1] <= 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--api", choices=["vaapi", "vulkan", "cpu"], required=True)
    parser.add_argument("--input", choices=["avc", "hevc10"], default="avc")
    parser.add_argument("--device", type=int)
    parser.add_argument("--workload", choices=WORKLOADS, default="smoke")
    parser.add_argument("--require-realtime", action="store_true",
                        help="also require full and seek jobs to fit their playback times")
    parser.add_argument("--sha256", help="require this trusted binary digest before execution")
    args = parser.parse_args()
    report = dict(api=args.api, source=args.input, passed=False)
    if args.workload != "smoke":
        report["workload"] = args.workload
    try:
        if args.device is not None and (args.api == "cpu" or args.device < 0):
            raise Refused()
        binary = args.binary.resolve(strict=True)
        if not binary.is_file():
            raise Refused()
        checksum = digest(binary)
        if args.sha256 is not None and checksum != args.sha256:
            raise Refused()
        with tempfile.TemporaryDirectory() as tmp:
            times = exercise(binary, args.api, args.input, args.device, Path(tmp), args.workload)
        if checksum != digest(binary):
            raise Refused()
        on_time = times["full_in_time"] and times["seek_in_time"]
        report.update(times, sha256=checksum, passed=on_time or not args.require_realtime)
    except (Refused, OSError, RuntimeError, ValueError, AttributeError, subprocess.SubprocessError):
        pass
    print(json.dumps(report, sort_keys=True))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
