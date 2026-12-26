#!/usr/bin/env python3
"""Times Pieria's H.264 decoder on the processor against ffmpeg's, on a fixed set of streams:
four synthetic ones and a minute of each film given (docs/decisions/speed-and-memory.md).

    python3 h264_decode.py --pieria PATH/pieria --work DIR --film FILE [--film FILE ...]
        [--seconds 60] [--runs 5] [--threads 1,default]

The synthetic streams are `testsrc2` with noise through libx264 (preset medium, CABAC): 1080p
at a high rate (`-crf 19`, 120 pictures) and at a low one (2.7 Mbit/s, 240 pictures), each at 8
and at 10 bits. Their time is mostly entropy decoding at the high rate and prediction of still
blocks at the low one, and on both Pieria is nearer ffmpeg than on films
(docs/benchmarks/2026-12-26-h264-cpu-films.md): so at least one film is asked for. A film's
first --seconds are taken as they are where its video is H.264, and through libx264 (preset
medium, `-crf 23`) where it isn't; no film comes with the repository.

Pieria runs as `pieria decode STREAM -o /dev/null`, ffmpeg as `ffmpeg -i STREAM -f rawvideo -y
/dev/null`, which writes its pictures as Pieria does, and as `ffmpeg -i STREAM -f null -`,
which writes none, as a job that hands pictures on does. Each runs --runs times after one run
not counted, the programs in turn; wall time and processor time (user and system) are medians,
memory the highest peak, all from os.wait4. One line of JSON per stream and thread count, then
a table. Standard library only; ffmpeg and ffprobe are found on PATH.
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import time

QUIET = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y"]
SOURCE = "testsrc2=size=1920x1080:rate=24"
SYNTHETIC = {
    "high-8": ("yuv420p", "high", 120, ["-crf", "19"]),
    "low-8": ("yuv420p", "high", 240, ["-b:v", "2700k"]),
    "high-10": ("yuv420p10le", "high10", 120, ["-crf", "19"]),
    "low-10": ("yuv420p10le", "high10", 240, ["-b:v", "2700k"]),
}
X264 = ["-c:v", "libx264", "-preset", "medium"]


def make(work, films, seconds):
    """Makes the streams that aren't in `work` yet; gives their names and paths."""
    streams = {}
    for name, (pixels, profile, frames, rate) in SYNTHETIC.items():
        path = os.path.join(work, name + ".h264")
        if not os.path.exists(path):
            source = ["-f", "lavfi", "-i", SOURCE, "-vf", "noise=alls=8:allf=t,format=" + pixels]
            encode = X264 + ["-profile:v", profile] + rate
            subprocess.run(
                QUIET + source + ["-frames:v", str(frames)] + encode + ["-f", "h264", path],
                check=True,
            )
        streams[name] = path
    for film in films:
        name = "film-" + os.path.splitext(os.path.basename(film))[0]
        path = os.path.join(work, name + ".h264")
        if not os.path.exists(path):
            probe = ["ffprobe", "-v", "error", "-select_streams", "v:0"]
            probe += ["-show_entries", "stream=codec_name", "-of", "csv=p=0", film]
            codec = subprocess.run(probe, check=True, capture_output=True, text=True).stdout.strip()
            video = ["-c:v", "copy", "-bsf:v", "h264_mp4toannexb"] if codec == "h264" else None
            video = video or X264 + ["-crf", "23", "-pix_fmt", "yuv420p"]
            cut = ["-t", str(seconds), "-i", film, "-map", "0:v:0"]
            subprocess.run(QUIET + cut + video + ["-f", "h264", path], check=True)
        streams[name] = path
    return streams


def run(cmd):
    """Runs cmd; gives its wall seconds, processor seconds and peak memory in MiB."""
    start = time.perf_counter()
    child = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _, status, usage = os.wait4(child.pid, 0)
    wall = time.perf_counter() - start
    if status != 0:
        sys.exit("failed: " + " ".join(cmd))
    # The peak is in bytes on Darwin and in KiB elsewhere.
    peak = usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)
    return wall, usage.ru_utime + usage.ru_stime, peak


def commands(pieria, stream, threads):
    """The three commands for `stream` on `threads` threads (`default` for each one's own)."""
    ours = [pieria, "decode", stream, "-o", "/dev/null"]
    theirs = QUIET[:-1]
    if threads != "default":
        ours += ["--threads", threads]
        theirs = theirs + ["-threads", threads]
    theirs = theirs + ["-i", stream]
    return {
        "pieria": ours,
        "ffmpeg": theirs + ["-f", "rawvideo", "-y", os.devnull],
        "ffmpeg, no output": theirs + ["-f", "null", "-"],
    }


def measure(cmds, count):
    """Runs each of cmds `count` times in turn after one run not counted; gives the medians."""
    runs = {who: [] for who in cmds}
    for i in range(count + 1):
        for who, cmd in cmds.items():
            result = run(cmd)
            if i:
                runs[who].append(result)
    return {
        who: {
            "wall_ms": round(1000 * statistics.median(r[0] for r in results)),
            "processor_ms": round(1000 * statistics.median(r[1] for r in results)),
            "peak_mib": round(max(r[2] for r in results), 1),
        }
        for who, results in runs.items()
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--pieria", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--film", action="append", required=True)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--threads", default="1,default")
    args = parser.parse_args()
    os.makedirs(args.work, exist_ok=True)
    rows = []
    for name, stream in make(args.work, args.film, args.seconds).items():
        for threads in args.threads.split(","):
            row = {"stream": name, "threads": threads}
            row.update(measure(commands(args.pieria, stream, threads), args.runs))
            print(json.dumps(row), flush=True)
            rows.append(row)
    print("\n| stream | threads | Pieria | ffmpeg | ffmpeg, no output | processor time to ffmpeg's |")
    print("|---|---|---|---|---|---|")
    for row in rows:
        cells = [
            "%d ms (%d), %s MiB" % (r["wall_ms"], r["processor_ms"], r["peak_mib"])
            for r in (row["pieria"], row["ffmpeg"], row["ffmpeg, no output"])
        ]
        ratio = row["pieria"]["processor_ms"] / max(1, row["ffmpeg, no output"]["processor_ms"])
        print("| %s | %s | %s | %.2f |" % (row["stream"], row["threads"], " | ".join(cells), ratio))


if __name__ == "__main__":
    main()
