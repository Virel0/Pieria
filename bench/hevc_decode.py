#!/usr/bin/env python3
"""Times Pieria's H.265 decoder on the processor against ffmpeg's, on a fixed set of streams:
two synthetic ones and a minute of each film given (docs/decisions/speed-and-memory.md).

    python3 hevc_decode.py --pieria PATH/pieria --work DIR --film FILE [--film FILE ...]
        [--seconds 60] [--runs 5] [--processors 1,all]

The synthetic streams are `testsrc2` with noise through libx265 (preset medium, `-crf 23`):
1080p, 120 pictures, at 8 and at 10 bits. A film's blocks go through every part of the decoder,
which a test pattern's don't (docs/benchmarks/2026-12-26-hevc-cpu-films.md): so at least one
film is asked for. A film's first --seconds are taken as they are where its video is H.265, and
through libx265 (preset medium, `-crf 23`) at 8 and at 10 bits where it isn't; no film comes
with the repository.

Pieria runs as `pieria gpu-decode STREAM --api cpu -o /dev/null`, the path a transcode on the
processor takes, and ffmpeg as `ffmpeg -i STREAM -f null -`, which writes no picture, as a job
that hands pictures on does. Each takes the threads it takes by default on the processors it is
given, one or as many as --processors says (Linux only; `all` elsewhere). Each runs --runs times
after one run not counted, the programs in turn; wall time and processor time (user and system)
are medians, memory the highest peak, all from os.wait4. One line of JSON per stream and count of
processors, then a table. Standard library only; ffmpeg and ffprobe are found on PATH.
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import time

QUIET = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error"]
X265 = ["-c:v", "libx265", "-preset", "medium", "-crf", "23", "-x265-params", "log-level=error"]
PIXELS = {"8": "yuv420p", "10": "yuv420p10le"}


def make(work, films, seconds):
    """Makes the streams that aren't in `work` yet; gives their names and paths."""
    streams = {}

    def stream(name, source, encode):
        streams[name] = os.path.join(work, name + ".hevc")
        if not os.path.exists(streams[name]):
            subprocess.run(
                QUIET + ["-y"] + source + encode + ["-f", "hevc", streams[name]], check=True
            )

    for depth, pixels in PIXELS.items():
        source = ["-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=24", "-frames:v", "120"]
        noise = ["-vf", "noise=alls=8:allf=t,format=" + pixels]
        stream("synthetic-" + depth, source, noise + X265)
    for film in films:
        name = "film-" + os.path.splitext(os.path.basename(film))[0]
        probe = ["ffprobe", "-v", "error", "-select_streams", "v:0"]
        probe += ["-show_entries", "stream=codec_name", "-of", "csv=p=0", film]
        codec = subprocess.run(probe, check=True, capture_output=True, text=True).stdout.strip()
        cut = ["-t", str(seconds), "-i", film, "-map", "0:v:0"]
        if codec == "hevc":
            stream(name, cut, ["-c:v", "copy", "-bsf:v", "hevc_mp4toannexb"])
            continue
        for depth, pixels in PIXELS.items():
            stream(name + "-" + depth, cut, ["-pix_fmt", pixels] + X265)
    return streams


def run(cmd, processors):
    """Runs cmd on some of the processors; gives its wall seconds, processor seconds and peak
    memory in MiB."""
    before = None
    if processors != "all":
        some = sorted(os.sched_getaffinity(0))[: int(processors)]
        before = lambda: os.sched_setaffinity(0, some)  # noqa: E731
    start = time.perf_counter()
    child = subprocess.Popen(
        cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, preexec_fn=before
    )
    _, status, usage = os.wait4(child.pid, 0)
    wall = time.perf_counter() - start
    if status != 0:
        sys.exit("failed: " + " ".join(cmd))
    # The peak is in bytes on Darwin and in KiB elsewhere.
    peak = usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)
    return wall, usage.ru_utime + usage.ru_stime, peak


def measure(cmds, processors, count):
    """Runs each of cmds `count` times in turn after one run not counted; gives the medians."""
    runs = {who: [] for who in cmds}
    for i in range(count + 1):
        for who, cmd in cmds.items():
            result = run(cmd, processors)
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
    parser.add_argument("--processors", default="all")
    args = parser.parse_args()
    os.makedirs(args.work, exist_ok=True)
    rows = []
    for name, stream in make(args.work, args.film, args.seconds).items():
        cmds = {
            "pieria": [args.pieria, "gpu-decode", stream, "--api", "cpu", "-o", os.devnull],
            "ffmpeg": QUIET + ["-i", stream, "-f", "null", "-"],
        }
        for processors in args.processors.split(","):
            row = {"stream": name, "processors": processors}
            row.update(measure(cmds, processors, args.runs))
            print(json.dumps(row), flush=True)
            rows.append(row)
    print("\n| stream | processors | Pieria | ffmpeg | wall time to ffmpeg's | processor time |")
    print("|---|---|---|---|---|---|")
    for row in rows:
        ours, theirs = row["pieria"], row["ffmpeg"]
        cells = [
            "%d ms (%d), %s MiB" % (r["wall_ms"], r["processor_ms"], r["peak_mib"])
            for r in (ours, theirs)
        ]
        cells += ["%.2f" % (ours[k] / max(1, theirs[k])) for k in ("wall_ms", "processor_ms")]
        print("| %s | %s | %s |" % (row["stream"], row["processors"], " | ".join(cells)))


if __name__ == "__main__":
    main()
