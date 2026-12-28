#!/usr/bin/env python3
"""Times Pieria's H.265 encoder against ffmpeg's libx265 on film excerpts, and writes one CSV
row per encode for bd_rate.py (docs/decisions/hevc-cpu-encoder.md).

    python3 hevc_speed.py --encoder PATH/hevc_encode --work DIR --film FILE
        [--starts 100,330,560,700] [--frames 48] [--size 1280x544] [--bits 8]
        [--qps 24,28,32,36] [--crfs 22,26,30,34] [--preset veryfast] [--runs 2]
        [--threads default] [--between 3] [--skip-x265] [--out results.csv]

Each excerpt is --frames pictures from one of --starts seconds into FILE, scaled to --size by
ffmpeg and kept in DIR as raw nv12, or p010le for --bits 10. Pieria codes it at each of --qps
with the hevc_encode example, and libx265 at each of --crfs with --preset; both read the same raw
file. Each stream is decoded with ffmpeg and scored against the excerpt with its ssim filter, and
Pieria's reconstruction must equal the decoded frames. Wall time, processor time and peak memory
come from os.wait4, of the fastest of --runs runs. Standard library only; ffmpeg is found on
PATH.
"""

import argparse
import csv
import filecmp
import os
import re
import subprocess
import sys
import time

QUIET = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y"]


def run(cmd, runs):
    """The least wall time of `runs` runs of `cmd`, with its processor time and peak MiB."""
    best = None
    for _ in range(runs):
        start = time.time()
        child = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        _, status, usage = os.wait4(child.pid, 0)
        wall = time.time() - start
        if status:
            sys.exit(f"failed: {' '.join(cmd)}")
        peak = usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)
        took = (wall, usage.ru_utime + usage.ru_stime, peak)
        if best is None or took[0] < best[0]:
            best = took
    return best


def score(stream, raw, a):
    """SSIM of luma and of all planes of `stream` against the excerpt `raw`."""
    source = ["-f", "rawvideo", "-pix_fmt", a.format, "-s", a.size, "-r", str(a.fps), "-i", raw]
    cmd = ["ffmpeg", "-nostdin", "-hide_banner", "-i", stream, *source]
    text = subprocess.run([*cmd, "-lavfi", "ssim", "-f", "null", "-"], capture_output=True, text=True).stderr
    return [float(re.search(rf"SSIM.* {of}:([0-9.]+)", text).group(1)) for of in ("Y", "All")]


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--encoder", required=True)
    p.add_argument("--work", required=True)
    p.add_argument("--film", required=True)
    p.add_argument("--starts", default="100,330,560,700")
    p.add_argument("--frames", type=int, default=48)
    p.add_argument("--fps", type=int, default=24)
    p.add_argument("--size", default="1280x544")
    p.add_argument("--bits", type=int, default=8, choices=(8, 10))
    p.add_argument("--qps", default="24,28,32,36")
    p.add_argument("--crfs", default="22,26,30,34")
    p.add_argument("--preset", default="veryfast")
    p.add_argument("--runs", type=int, default=2)
    p.add_argument("--threads", default="default")
    p.add_argument("--between", default="3")
    p.add_argument("--skip-x265", action="store_true")
    p.add_argument("--out", default="-")
    a = p.parse_args()
    a.format = "nv12" if a.bits == 8 else "p010le"
    width, height = a.size.split("x")
    os.makedirs(a.work, exist_ok=True)
    out = csv.writer(sys.stdout if a.out == "-" else open(a.out, "w", newline=""))
    head = "input config curve qp frames fps bytes ssim_y ssim wall cpu peak_mib exact"
    out.writerow(head.split())
    for start in a.starts.split(","):
        raw = os.path.join(a.work, f"at{start}.{a.format}")
        cut = ["-ss", start, "-i", a.film, "-frames:v", str(a.frames), "-vf", f"scale={width}:{height}"]
        subprocess.run([*QUIET, *cut, "-pix_fmt", a.format, "-f", "rawvideo", raw], check=True)
        stream, recon, decoded = (os.path.join(a.work, n) for n in ("s.hevc", "recon.raw", "decoded.raw"))
        for qp in a.qps.split(","):
            cmd = [a.encoder, raw, width, height, str(a.fps), qp, stream, a.threads, "0", a.between, str(a.bits)]
            took = run(cmd, a.runs)
            subprocess.run([*cmd, recon], check=True)
            subprocess.run([*QUIET, "-i", stream, "-pix_fmt", a.format, "-f", "rawvideo", decoded], check=True)
            exact = int(filecmp.cmp(recon, decoded, shallow=False))
            row = [f"at{start}", "pieria", "q", qp, a.frames, a.fps, os.path.getsize(stream)]
            out.writerow([*row, *score(stream, raw, a), *(f"{t:.2f}" for t in took), exact])
        for crf in [] if a.skip_x265 else a.crfs.split(","):
            source = ["-f", "rawvideo", "-pix_fmt", a.format, "-s", a.size, "-r", str(a.fps), "-i", raw]
            pix = "yuv420p" if a.bits == 8 else "yuv420p10le"
            codec = ["-c:v", "libx265", "-preset", a.preset, "-crf", crf, "-pix_fmt", pix, "-f", "hevc"]
            took = run([*QUIET, *source, *codec, stream], a.runs)
            row = [f"at{start}", f"x265-{a.preset}", "q", crf, a.frames, a.fps, os.path.getsize(stream)]
            out.writerow([*row, *score(stream, raw, a), *(f"{t:.2f}" for t in took), ""])


if __name__ == "__main__":
    main()
