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


def verify(summary, api, parts):
    # Device names are free-form strings. Never forward the summary itself.
    expected = dict(decode_api=api, encode_api=api, codec="h264", format="ts",
                    width=640, height=360, bit_depth=8, pictures=48 * parts, segments=parts)
    if not isinstance(summary, dict) or any(
        type(summary.get(k)) is not type(v) or summary[k] != v for k, v in expected.items()
    ):
        raise Refused()


def check_part(directory, part):
    # Read independent transport files, never a playlist with arbitrary URIs.
    name = f"seg{part}.ts"
    streams = json.loads(run(["ffprobe", "-v", "error", "-show_entries",
                              "stream=codec_name,width,height", "-of", "json", name], directory))
    if streams.get("streams") != [dict(codec_name="h264", width=640, height=360)]:
        raise Refused()
    frames = run(["ffmpeg", "-v", "error", "-xerror", "-i", name, "-map", "0:v:0",
                  "-fps_mode", "passthrough", "-f", "framemd5", "-"], directory)
    if sum(not row.startswith(b"#") for row in frames.splitlines()) != 48:
        raise Refused()


def exercise(binary, api, source, device, work):
    codec = "libx264" if source == "avc" else "libx265"
    pixel = "yuv420p" if source == "avc" else "yuv420p10le"
    run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
         "testsrc2=size=640x360:rate=24:duration=6", "-c:v", codec, "-threads", "2",
         "-pix_fmt", pixel, "-g", "48", "-bf", "0", "-preset", "ultrafast",
         "-movflags", "+faststart", "input.mp4"], work)
    timings = []
    for start in (0, 2):
        output = work / f"out{start}"
        output.mkdir()
        args = [binary, "transcode", "input.mp4", output.name, "--video", "0", "--starts",
                "0,2000000000,4000000000", "--from", str(start), "--format", "ts",
                "--codec", "h264", "--api", api, "--encoder", api]
        if device is not None:
            args.extend(["--device", str(device)])
        before = time.monotonic()
        summary = json.loads(run(args, work))
        elapsed = time.monotonic() - before
        verify(summary, api, 3 - start)
        for part in range(start, 3):
            check_part(output, part)
        timings.append(round(elapsed * 1000))
    return dict(full_ms=timings[0], seek_ms=timings[1])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--api", choices=["vaapi", "vulkan", "cpu"], required=True)
    parser.add_argument("--input", choices=["avc", "hevc10"], default="avc")
    parser.add_argument("--device", type=int)
    parser.add_argument("--sha256", help="require this trusted binary digest before execution")
    args = parser.parse_args()
    report = dict(api=args.api, source=args.input, passed=False)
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
            times = exercise(binary, args.api, args.input, args.device, Path(tmp))
        if checksum != digest(binary):
            raise Refused()
        report.update(times, sha256=checksum, passed=True)
    except (Refused, OSError, RuntimeError, ValueError, AttributeError, subprocess.SubprocessError):
        pass
    print(json.dumps(report, sort_keys=True))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
