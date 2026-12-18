#!/usr/bin/env python3
"""Times Pieria's AV1 encoder against ffmpeg's libsvtav1 as the host app runs it, on synthetic
1080p clips, and writes one CSV row per encode for bd_rate.py
(docs/benchmarks/2026-12-18-av1-speed-rule.md).

    python3 av1_speed.py --encoder PATH/av1_encode --work DIR [--frames 60] [--threads N]
        [--presets 4] [--tools all] [--tiles -] [--rates 2500000,5000000,10000000,20000000]
        [--clips A,B,C] [--skip-svt]

Each encode is decoded with dav1d and scored against its source with ffmpeg's psnr and ssim
filters; Pieria's reconstruction must equal dav1d's frames. Wall time, processor time and peak
memory come from os.wait4, of a run that writes the stream alone, as ffmpeg's does; Pieria's
encoder then runs again, not timed, to write its reconstruction, and must write the same stream.
Standard library only; ffmpeg and dav1d are found on PATH.
"""

import argparse
import csv
import os
import re
import subprocess
import sys
import time

WIDTH, HEIGHT, FPS = 1920, 1080, 30
CLIPS = {
    "A": ("testsrc2=s=1920x1080:r=30,noise=alls=8:allf=t", "yuv420p"),
    "B": ("mandelbrot=s=1920x1080:r=30", "yuv420p"),
    "C": ("mandelbrot=s=1920x1080:r=30:start_scale=1.5", "yuv420p10le"),
}


def run(cmd):
    """Runs cmd; returns wall seconds, processor seconds and peak memory in MiB."""
    start = time.monotonic()
    child = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    err = child.stderr.read()
    _, status, usage = os.wait4(child.pid, 0)
    wall = time.monotonic() - start
    child.returncode = status
    if status != 0:
        sys.exit(f"{cmd[0]} failed: {err.decode(errors='replace')[-400:]}")
    peak = usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)
    return wall, usage.ru_utime + usage.ru_stime, peak


def score(decoded, source, fmt):
    """PSNR-Y and SSIM-Y of decoded raw frames against the source, by ffmpeg's filters."""
    raw = ["-f", "rawvideo", "-pix_fmt", fmt, "-s", f"{WIDTH}x{HEIGHT}"]
    graph = "[0:v][1:v]psnr[a];[0:v][1:v]ssim[b]"
    cmd = ["ffmpeg", "-hide_banner", *raw, "-i", decoded, *raw, "-i", source]
    cmd += ["-lavfi", graph, "-map", "[a]", "-f", "null", "-", "-map", "[b]", "-f", "null", "-"]
    text = subprocess.run(cmd, capture_output=True, text=True, check=True).stderr
    psnr = re.search(r"PSNR y:([0-9.]+)", text)
    ssim = re.search(r"SSIM Y:([0-9.]+)", text)
    return float(psnr.group(1)), float(ssim.group(1))


def ivf_bytes(path):
    """The bytes of the frames in an IVF file, without its headers."""
    data = open(path, "rb").read()
    at, total = 32, 0
    while at + 12 <= len(data):
        size = int.from_bytes(data[at : at + 4], "little")
        total += size
        at += 12 + size
    return total


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--encoder", required=True)
    p.add_argument("--work", required=True)
    p.add_argument("--frames", type=int, default=60)
    p.add_argument("--threads", default=str(os.cpu_count()))
    p.add_argument("--presets", default="4")
    p.add_argument("--tools", default="all")
    p.add_argument("--tiles", default="-", help="Pieria's tiles, as av1_encode takes them")
    p.add_argument("--rates", default="2500000,5000000,10000000,20000000")
    p.add_argument("--clips", default="A,B,C")
    p.add_argument("--svt-preset", default="10")
    p.add_argument("--skip-svt", action="store_true")
    a = p.parse_args()
    os.makedirs(a.work, exist_ok=True)
    out = csv.writer(sys.stdout)
    out.writerow("input config curve rate bytes frames fps psnr_y ssim_y wall cpu peak_mib".split())
    for clip in a.clips.split(","):
        source_graph, fmt = CLIPS[clip]
        bits = "10" if fmt.endswith("10le") else "8"
        source = os.path.join(a.work, f"{clip}.yuv")
        stream = os.path.join(a.work, "s.ivf")
        decoded = os.path.join(a.work, "d.yuv")
        recon = os.path.join(a.work, "r.yuv")
        raw = ["-f", "rawvideo", "-pix_fmt", fmt]
        quiet = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
        subprocess.run(
            [*quiet, "-f", "lavfi", "-i", source_graph, "-frames:v", str(a.frames), *raw, source],
            check=True,
        )
        for rate in a.rates.split(","):
            jobs = []
            if not a.skip_svt:
                # The host app's command: libsvtav1 preset 10, a bit rate, key frames every 6 s.
                cmd = [*quiet, *raw, "-s", f"{WIDTH}x{HEIGHT}", "-r", str(FPS), "-i", source]
                cmd += ["-c:v", "libsvtav1", "-preset", a.svt_preset, "-dolbyvision", "0"]
                cmd += ["-b:v", rate, "-force_key_frames", "expr:gte(t,n_forced*6)"]
                jobs.append((f"svt-p{a.svt_preset}", [*cmd, "-f", "ivf", stream], False))
            for preset in a.presets.split(","):
                for threads in a.threads.split(","):
                    cmd = [a.encoder, source, str(WIDTH), str(HEIGHT), bits, "120", stream, "-"]
                    cmd += [str(6 * FPS), a.tools, f"{rate}@{FPS}", a.tiles, threads, preset]
                    jobs.append((f"pieria-p{preset}-t{threads}", cmd, True))
            for config, cmd, own in jobs:
                wall, cpu, peak = run(cmd)
                subprocess.run(["dav1d", "-q", "-i", stream, "-o", decoded], check=True)
                if own:
                    # Once more, not timed, writing the reconstruction: the same stream, and
                    # the frames dav1d decodes from it.
                    again = os.path.join(a.work, "check.ivf")
                    run([*cmd[:6], again, recon, *cmd[8:]])
                    same = open(again, "rb").read() == open(stream, "rb").read()
                    os.remove(again)
                    if not same:
                        sys.exit(f"{config} {clip} {rate}: a second run wrote another stream")
                    if open(decoded, "rb").read() != open(recon, "rb").read():
                        sys.exit(f"{config} {clip} {rate}: not dav1d's frames")
                psnr, ssim = score(decoded, source, fmt)
                row = [clip, config, "rate", rate, ivf_bytes(stream), a.frames, FPS]
                out.writerow(row + [f"{psnr:.3f}", f"{ssim:.5f}", f"{wall:.2f}", f"{cpu:.2f}", f"{peak:.0f}"])
                sys.stdout.flush()
        for path in (source, stream, decoded, recon):
            if os.path.exists(path):
                os.remove(path)


if __name__ == "__main__":
    main()
