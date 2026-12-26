#!/usr/bin/env python3
"""Times Pieria's H.264 encoder against ffmpeg's libx264 at the preset the host app uses, on
synthetic clips, and writes one CSV row per encode for bd_rate.py
(docs/decisions/h264-cpu-encoder.md).

    python3 h264_speed.py --encoder PATH/h264_encode --work DIR [--qps 22,26,30,34]
        [--rates 3000000,5000000,...] [--source 3840x2160] [--height 1080] [--frames 60]
        [--runs 2] [--threads default] [--clips A,B,C,D] [--x264 name:OPTIONS] ...
        [--skip-x264] [--vmaf] [--films DIR]

With --qps both code at constant quantisers. With --rates both run the host app's command: each
rate as target and cap with a buffer of two seconds, a key picture every six seconds, and with
--height the source scaled to that many lines by ffmpeg, whose scaled pictures Pieria reads from
a pipe: its times and memory are then the sums of both processes', and the longer wall time.

Clip A is sharp and noisy, B is clean, C moves slowly under light noise, and D cuts between
four scenes, one with fast motion. E and F are what films are like at a host's rates: pictures
from 60 s into Sintel and Big Buck Bunny (Blender Foundation, CC BY 3.0), brought to the source's
size from the files DIR/sintel.mkv and DIR/bbb.mkv.

Each encode is decoded with ffmpeg and scored against its source, scaled the same way, with its
ssim filter, and with --vmaf by its libvmaf; Pieria's reconstruction must equal the decoded
frames. Wall time, processor time and peak memory come from os.wait4, of the fastest of --runs
runs that write the stream alone. `low` is the least a decoder's buffer holds over the stream in
hundredths of its size, by the leaky bucket of ITU-T H.264 annex C filled to nine tenths first;
below 0 a picture comes late.
--x264 adds a setting with more libx264 options, such as `slices:-x264-params sliced-threads=1`.
Standard library only; ffmpeg and ffprobe are found on PATH.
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

FPS = 30
FILMS = {"E": "sintel.mkv", "F": "bbb.mkv"}
FILM_FPS = 24
QUIET = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y"]
MOVING = "mandelbrot=s=%s:r=%d:start_scale=0.4:end_scale=0.39,scroll=h=0.003:v=0.0017"
PART = "trim=duration=1.5,setpts=PTS-STARTPTS"
CUTS = (
    f"testsrc2=s=%s:r=%d,{PART}[a];"
    f"mandelbrot=s=%s:r=%d:start_scale=0.4:end_scale=0.39,scroll=h=0.02:v=0.009,{PART}[b];"
    f"mandelbrot=s=%s:r=%d:start_scale=0.02:end_scale=0.001,{PART}[c];"
    "cellauto=s=%s:r=%d:rule=110,gblur=2[d];[a][b][c][d]concat=n=4"
)
CLIPS = {
    "A": "testsrc2=s=%s:r=%d,noise=alls=8:allf=t",
    "B": "mandelbrot=s=%s:r=%d",
    "C": MOVING + ",noise=alls=4:allf=t",
    "D": CUTS,
}


def raw(size, fps):
    return ["-f", "rawvideo", "-pix_fmt", "nv12", "-s", "%dx%d" % size, "-r", str(fps)]


def make(a, name, clip):
    """Writes the pictures of clip `name` as NV12 to the file `clip`."""
    if name in FILMS:
        if not a.films:
            sys.exit(f"clip {name} is made from a film: --films says where it is")
        made = ["-ss", "60", "-i", os.path.join(a.films, FILMS[name]), "-map", "0:v:0"]
        made += ["-vf", f"scale={a.source.replace('x', ':')}"]
    else:
        graph = CLIPS[name]
        graph %= (a.source, FPS) * (graph.count("%") // 2)
        made = ["-filter_complex", graph]
    made += ["-frames:v", str(a.frames), "-pix_fmt", "nv12", "-f", "rawvideo", clip]
    run([*QUIET, *made])


def run(*cmds):
    """Runs cmds, each reading what the one before writes; returns the wall seconds, and the sums
    of their processor seconds and peak memories in MiB."""
    start = time.monotonic()
    children = []
    for n, cmd in enumerate(cmds):
        out = subprocess.DEVNULL if n + 1 == len(cmds) else subprocess.PIPE
        source = children[-1].stdout if children else subprocess.DEVNULL
        children.append(subprocess.Popen(cmd, stdin=source, stdout=out, stderr=subprocess.PIPE))
        if children[:-1]:
            source.close()
    cpu = peak = 0
    for cmd, child in zip(cmds, children):
        err = child.stderr.read()
        _, child.returncode, usage = os.wait4(child.pid, 0)
        if child.returncode != 0:
            sys.exit(f"{cmd[0]} failed: {err.decode(errors='replace')[-400:]}")
        cpu += usage.ru_utime + usage.ru_stime
        peak += usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)
    return time.monotonic() - start, cpu, peak


def score(stream, source, work, vmaf):
    """SSIM of luma and of all planes, and VMAF if asked or else 0, of a stream against its
    source, given as ffmpeg's options for it, the filter it goes through and its rate."""
    options, scale, fps = source
    cmd = ["ffmpeg", "-nostdin", "-hide_banner", "-r", str(fps), "-i", stream, *options]
    graph = f"[1:v]{scale}[s];[0:v]format=yuv420p[e];[e][s]"
    text = subprocess.run(
        [*cmd, "-lavfi", graph + "ssim", "-f", "null", "-"],
        capture_output=True, text=True, check=True,
    ).stderr
    ssim = [float(re.search(rf"SSIM.* {of}:([0-9.]+)", text).group(1)) for of in ("Y", "All")]
    if not vmaf:
        return *ssim, 0.0
    log = os.path.join(work, "vmaf.json")
    graph += f"libvmaf=log_fmt=json:log_path={log}:n_threads=4"
    subprocess.run([*cmd, "-lavfi", graph, "-f", "null", "-"], capture_output=True, check=True)
    with open(log) as f:
        return *ssim, json.load(f)["pooled_metrics"]["vmaf"]["mean"]


def exact(cmds, stream, size, work):
    """Whether the encoder, the last of `cmds`, writes `stream` again with a reconstruction equal
    to its decoding."""
    again, recon = (os.path.join(work, name) for name in ("again.h264", "recon.nv12"))
    last = [again if arg == stream else arg for arg in cmds[-1]]
    last[-3] = "4"
    run(*cmds[:-1], [*last, recon])
    # Compared piece by piece, as this process's own size counts in its children's peak.
    if not filecmp.cmp(again, stream, shallow=False):
        return False
    out = ["-f", "rawvideo", "-pix_fmt", "nv12", "-"]
    decoder = subprocess.Popen([*QUIET, "-i", stream, *out], stdout=subprocess.PIPE)
    bytes_each = size[0] * size[1] * 3 // 2
    with open(recon, "rb") as f:
        same = True
        while same:
            frame = f.read(bytes_each)
            same = decoder.stdout.read(bytes_each) == frame
            if not frame:
                break
    decoder.stdout.close()
    decoder.wait()
    os.remove(recon)
    return same


def low(stream, rate, fps):
    """The least a buffer of two seconds at `rate` holds, in hundredths of it."""
    cmd = ["ffprobe", "-v", "error", "-show_entries", "packet=size", "-of", "csv=p=0", stream]
    text = subprocess.run(cmd, capture_output=True, text=True, check=True).stdout
    held = least = 0.9 * 2 * rate
    for line in text.split():
        held -= 8 * int(line.split(",")[0])
        least = min(least, held)
        held = min(max(held, 0) + rate / fps, 2 * rate)
    return f"{100 * least / (2 * rate):.1f}"


def commands(a, clip, fps, stream, quality, settings):
    """The size coded, how the source is read and scaled, and each config's commands."""
    width, height = map(int, a.source.split("x"))
    size, scale = (width, height), "format=yuv420p"
    if a.height:
        # As the filter rounds -2: to the nearest even width.
        size = (2 * round(width * a.height / height / 2), a.height)
        scale = f"scale=-2:{a.height},{scale}"
    source = [*raw((width, height), fps), "-i", clip]
    seconds = 6 if a.rates else 0
    x264 = ["-qp", quality]
    if a.rates:
        x264 = ["-profile:v", "high", "-b:v", quality, "-maxrate", quality]
        x264 += ["-bufsize", str(2 * int(quality)), "-force_key_frames", "expr:gte(t,n_forced*6)"]
        quality = f"{quality}:{quality}:{2 * int(quality)}"
    ours = [a.encoder, "-" if a.height else clip, str(size[0]), str(size[1]), str(fps), quality]
    ours = [[*ours, stream, a.threads, str(seconds), "3"]]
    if a.height:
        pipe = ["-vf", scale, "-pix_fmt", "nv12", "-f", "rawvideo", "-"]
        ours.insert(0, [*QUIET, *source, *pipe])
    jobs = {f"pieria-t{a.threads}": ours}
    for config, more in settings.items():
        start = [*QUIET, *source, "-vf", scale, "-c:v", "libx264", "-preset", "veryfast"]
        jobs[config] = [[*start, *x264, *more, stream]]
    return size, (source, scale, fps), jobs


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--encoder", required=True)
    p.add_argument("--work", required=True)
    p.add_argument("--frames", type=int, default=60)
    p.add_argument("--runs", type=int, default=2)
    p.add_argument("--threads", default="default", help="Pieria's threads; libx264 has its own")
    p.add_argument("--qps", default="22,26,30,34")
    p.add_argument("--rates", help="bits a second, in place of --qps")
    p.add_argument("--source", default="1920x1080")
    p.add_argument("--height", type=int, default=0)
    p.add_argument("--clips", default="A,B,C,D")
    p.add_argument("--films", help="the folder with the films that clips E and F are made from")
    p.add_argument("--x264", action="append", default=[], help="name:OPTIONS, another setting")
    p.add_argument("--skip-x264", action="store_true")
    p.add_argument("--vmaf", action="store_true")
    a = p.parse_args()
    os.makedirs(a.work, exist_ok=True)
    settings = {} if a.skip_x264 else {"x264-veryfast": []}
    settings.update((name, more.split()) for name, more in (s.split(":", 1) for s in a.x264))
    out = csv.writer(sys.stdout)
    head = "input config curve qp frames fps bytes ssim_y ssim vmaf wall cpu peak_mib exact low"
    out.writerow(head.split())
    stream = os.path.join(a.work, "out.h264")
    for name in a.clips.split(","):
        clip = os.path.join(a.work, f"{name}-{a.source}-{a.frames}.nv12")
        if not os.path.exists(clip):
            make(a, name, clip)
        fps = FILM_FPS if name in FILMS else FPS
        for quality in (a.rates or a.qps).split(","):
            size, source, jobs = commands(a, clip, fps, stream, quality, settings)
            for config, cmds in jobs.items():
                wall, cpu, peak = min(run(*cmds) for _ in range(a.runs))
                scores = score(stream, source, a.work, a.vmaf)
                bits = os.path.getsize(stream)
                least = low(stream, int(quality), fps) if a.rates else ""
                same = exact(cmds, stream, size, a.work) if config.startswith("pieria") else ""
                row = [f"{name}-{size[1]}" if a.rates else name, config]
                row += ["rate" if a.rates else "qp", quality, a.frames, fps, bits]
                row += [*scores[:2], f"{scores[2]:.3f}", f"{wall:.3f}", f"{cpu:.2f}"]
                out.writerow([*row, f"{peak:.0f}", same, least])
                sys.stdout.flush()
                if same is False:
                    sys.exit("the reconstruction differs from the decoded stream")


if __name__ == "__main__":
    main()
