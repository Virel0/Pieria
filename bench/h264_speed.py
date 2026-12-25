#!/usr/bin/env python3
"""Times Pieria's H.264 encoder against ffmpeg's libx264 at the preset the host app uses, both
at constant quantisers, on synthetic 1080p clips, and writes one CSV row per encode for
bd_rate.py (docs/decisions/h264-cpu-encoder.md).

    python3 h264_speed.py --encoder PATH/h264_encode --work DIR [--frames 60] [--runs 2]
        [--threads default] [--qps 22,26,30,34] [--clips A,B,C] [--x264 name:OPTIONS] ...
        [--skip-x264] [--vmaf]

Clip A is sharp and noisy, B is clean, and C moves slowly under light noise. Each encode is
decoded with ffmpeg and scored against its source with its ssim filter, and with --vmaf by its
libvmaf; Pieria's reconstruction must equal the decoded frames. Wall time, processor time and
peak memory come from os.wait4, of the fastest of --runs runs that write the stream alone.
--x264 adds a setting with more libx264 options, such as `slices:-x264-params sliced-threads=1`.
Standard library only; ffmpeg is found on PATH.
"""

import argparse
import csv
import filecmp
import json
import os
import re
import subprocess
import sys
import time

WIDTH, HEIGHT, FPS = 1920, 1080, 30
SIZE = f"{WIDTH}x{HEIGHT}"
RAW = ["-f", "rawvideo", "-pix_fmt", "nv12", "-s", SIZE, "-r", str(FPS)]
QUIET = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y"]
MOVING = "mandelbrot=s=%s:r=%d:start_scale=0.4:end_scale=0.39,scroll=h=0.003:v=0.0017"
CLIPS = {
    "A": f"testsrc2=s={SIZE}:r={FPS},noise=alls=8:allf=t",
    "B": f"mandelbrot=s={SIZE}:r={FPS}",
    "C": MOVING % (SIZE, FPS) + ",noise=alls=4:allf=t",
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


def score(stream, source, work, vmaf):
    """SSIM-Y, and VMAF if asked or else 0, of a stream against its source."""
    cmd = ["ffmpeg", "-nostdin", "-hide_banner", "-r", str(FPS), "-i", stream, *RAW, "-i", source]
    text = subprocess.run(
        [*cmd, "-lavfi", "ssim", "-f", "null", "-"], capture_output=True, text=True, check=True
    ).stderr
    ssim = float(re.search(r"SSIM Y:([0-9.]+)", text).group(1))
    if not vmaf:
        return ssim, 0.0
    log = os.path.join(work, "vmaf.json")
    graph = f"libvmaf=log_fmt=json:log_path={log}:n_threads=4"
    subprocess.run([*cmd, "-lavfi", graph, "-f", "null", "-"], capture_output=True, check=True)
    with open(log) as f:
        return ssim, json.load(f)["pooled_metrics"]["vmaf"]["mean"]


def exact(encoder, clip, stream, args, work):
    """Whether the encoder writes `stream` again with a reconstruction equal to its decoding."""
    again, recon = (os.path.join(work, name) for name in ("again.h264", "recon.nv12"))
    run([encoder, clip, *args, again, "4", "0", recon])
    # Compared piece by piece, as this process's own size counts in its children's peak.
    if not filecmp.cmp(again, stream, shallow=False):
        return False
    raw = ["-f", "rawvideo", "-pix_fmt", "nv12", "-"]
    decoder = subprocess.Popen([*QUIET, "-i", stream, *raw], stdout=subprocess.PIPE)
    with open(recon, "rb") as f:
        same = True
        while same:
            frame = f.read(WIDTH * HEIGHT * 3 // 2)
            same = decoder.stdout.read(WIDTH * HEIGHT * 3 // 2) == frame
            if not frame:
                break
    decoder.stdout.close()
    decoder.wait()
    os.remove(recon)
    return same


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--encoder", required=True)
    p.add_argument("--work", required=True)
    p.add_argument("--frames", type=int, default=60)
    p.add_argument("--runs", type=int, default=2)
    p.add_argument("--threads", default="default", help="Pieria's threads; libx264 has its own")
    p.add_argument("--qps", default="22,26,30,34")
    p.add_argument("--clips", default="A,B,C")
    p.add_argument("--x264", action="append", default=[], help="name:OPTIONS, another setting")
    p.add_argument("--skip-x264", action="store_true")
    p.add_argument("--vmaf", action="store_true")
    a = p.parse_args()
    os.makedirs(a.work, exist_ok=True)
    settings = {"x264-veryfast": []}
    settings.update((name, more.split()) for name, more in (s.split(":", 1) for s in a.x264))
    out = csv.writer(sys.stdout)
    head = "input config curve qp frames fps bytes ssim_y vmaf wall cpu peak_mib exact"
    out.writerow(head.split())
    for name in a.clips.split(","):
        clip = os.path.join(a.work, f"{name}-{a.frames}.nv12")
        if not os.path.exists(clip):
            source = ["-f", "lavfi", "-i", CLIPS[name], "-frames:v", str(a.frames)]
            run([*QUIET, *source, "-pix_fmt", "nv12", "-f", "rawvideo", clip])
        for qp in a.qps.split(","):
            args = [str(WIDTH), str(HEIGHT), str(FPS), qp]
            stream = os.path.join(a.work, "out.h264")
            jobs = {f"pieria-t{a.threads}": [a.encoder, clip, *args, stream, a.threads]}
            if not a.skip_x264:
                for config, more in settings.items():
                    x264 = ["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"]
                    x264 += ["-qp", qp, *more]
                    jobs[config] = [*QUIET, *RAW, "-i", clip, *x264, stream]
            for config, cmd in jobs.items():
                wall, cpu, peak = min(run(cmd) for _ in range(a.runs))
                ssim, vmaf = score(stream, clip, a.work, a.vmaf)
                ours = config.startswith("pieria")
                same = exact(a.encoder, clip, stream, args, a.work) if ours else ""
                row = [name, config, "qp", qp, a.frames, FPS, os.path.getsize(stream), ssim]
                row += [f"{vmaf:.3f}", f"{wall:.3f}", f"{cpu:.2f}", f"{peak:.0f}", same]
                out.writerow(row)
                sys.stdout.flush()
                if same is False:
                    sys.exit("the reconstruction differs from the decoded stream")


if __name__ == "__main__":
    main()
