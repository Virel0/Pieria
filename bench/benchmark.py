#!/usr/bin/env python3
"""Times Pieria's commands against the ffprobe and ffmpeg commands Melete runs for the same
jobs, as the speed rule asks (docs/decisions/speed-and-memory.md): each command's wall time,
CPU time (user and system) and the peak memory of the process it starts, from the kernel:
through os.wait4 on Darwin, through GNU time (/usr/bin/time) on Linux.

- probe: `pieria probe FILE` against Melete's one ffprobe run per file
  (-show_format -show_streams -show_chapters, JSON).
- keyframes: `pieria keyframes FILE` against Melete's two ffprobe runs together: the start
  time, B-frames and frame rate, then a keyframe packet after every 6 s through
  -read_intervals. Their times add up; the larger of their peaks counts.
- loudness: `pieria loudness FILE` against Melete's ffmpeg run for ReplayGain at import
  (src/sound/decoding.rs, loudness_of): the first audio stream through loudnorm, to nothing.

Each command runs --runs times per file. The first run is reported apart, as the only one that
may read from disk rather than the page cache (dropping the cache needs root); the rest give the
median time and the largest peak. Standard library only, Python 3.9 or later. It prints one
JSON object per file and job, then a summary table.

    python3 benchmark.py --pieria ./pieria --ffprobe /usr/bin/ffprobe FILE...
    python3 benchmark.py --pieria ./pieria --ffmpeg /usr/bin/ffmpeg --jobs loudness FILE...
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time

# Melete's segment length (src/transcode.rs, SEGMENT_SECONDS).
SEGMENT_SECONDS = 6.0


# Linux carries a process's peak memory across fork and exec, so a command started straight
# from Python would report at least Python's own. There it is started through GNU time, whose
# small footprint is the floor instead, and whose report gives the peak.
GNU_TIME = "/usr/bin/time"


def run(cmd):
    """Runs `cmd`; returns its wall time and CPU time in seconds, its peak memory in KiB and its
    status."""
    linux = sys.platform.startswith("linux")
    report = tempfile.NamedTemporaryFile(mode="r") if linux else None
    if report:
        cmd = [GNU_TIME, "-f", "%M %U %S", "-o", report.name, *cmd]
    start = time.perf_counter()
    child = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _, status, usage = os.wait4(child.pid, 0)
    elapsed = time.perf_counter() - start
    if report:
        with report:
            fields = report.read().split()
            peak, cpu = int(fields[-3]), float(fields[-2]) + float(fields[-1])
    else:
        # Darwin reports ru_maxrss in bytes.
        peak, cpu = usage.ru_maxrss // 1024, usage.ru_utime + usage.ru_stime
    return elapsed, cpu, peak, os.waitstatus_to_exitcode(status)


def ffprobe_json(ffprobe, args, path):
    out = subprocess.run([ffprobe, "-v", "error", *args, "-of", "json", "file:" + path],
                         capture_output=True, text=True, check=True).stdout
    return json.loads(out)


def keyframe_commands(ffprobe, path):
    """Melete's two keyframe runs, with the start, duration and video stream they need."""
    info = ffprobe_json(ffprobe, ["-show_entries",
                                  "format=start_time,duration:stream=index,codec_type"], path)
    video = next(s["index"] for s in info["streams"] if s.get("codec_type") == "video")
    start = float(info["format"].get("start_time") or 0)
    duration = float(info["format"]["duration"])
    segments = max(1, int(-(-duration // SEGMENT_SECONDS)))
    intervals = ",".join(f"{start + n * SEGMENT_SECONDS:.6f}%+#1" for n in range(segments))
    first = [ffprobe, "-v", "error", "-show_entries",
             "format=start_time:stream=index,has_b_frames,avg_frame_rate", "-of", "json",
             "file:" + path]
    second = [ffprobe, "-v", "error", "-select_streams", str(video), "-read_intervals",
              intervals, "-show_entries", "packet=pts_time,dts_time,flags", "-of", "csv=p=0",
              "file:" + path]
    return [first, second]


def measure(commands, runs):
    """Runs a job (one or more commands one after another) `runs` times."""
    results = []
    for _ in range(runs):
        total, cpu, peak, codes = 0.0, 0.0, 0, []
        for cmd in commands:
            elapsed, used, memory, code = run(cmd)
            total += elapsed
            cpu += used
            peak = max(peak, memory)
            codes.append(code)
        results.append((total, cpu, peak, codes))
    first, rest = results[0], results[1:] or results
    return {
        "first_ms": round(first[0] * 1000, 2),
        "median_ms": round(statistics.median(r[0] for r in rest) * 1000, 2),
        "cpu_ms": round(statistics.median(r[1] for r in rest) * 1000, 2),
        "peak_kib": max(r[2] for r in rest),
        "status": sorted({c for r in results for c in r[3]}),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--pieria", required=True)
    parser.add_argument("--ffprobe", help="for the probe and keyframes jobs")
    parser.add_argument("--ffmpeg", help="for the loudness job")
    parser.add_argument("--jobs", default="probe,keyframes",
                        help="comma-separated: probe, keyframes, loudness")
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("files", nargs="+")
    args = parser.parse_args()
    wanted = args.jobs.split(",")
    rows = []
    for path in args.files:
        name = os.path.basename(path)
        size = os.path.getsize(path)
        jobs = {}
        if "probe" in wanted:
            jobs["probe"] = (
                [[args.pieria, "probe", path]],
                [[args.ffprobe, "-v", "error", "-print_format", "json", "-show_format",
                  "-show_streams", "-show_chapters", "file:" + path]],
            )
        if "keyframes" in wanted:
            jobs["keyframes"] = (
                [[args.pieria, "keyframes", path]],
                keyframe_commands(args.ffprobe, path),
            )
        if "loudness" in wanted:
            jobs["loudness"] = (
                [[args.pieria, "loudness", path]],
                [[args.ffmpeg, "-hide_banner", "-nostats", "-v", "info", "-nostdin", "-i",
                  "file:" + path, "-vn", "-map", "0:a:0", "-af", "loudnorm=print_format=json",
                  "-f", "null", "-"]],
            )
        for job, (pieria, melete) in jobs.items():
            ours = measure(pieria, args.runs)
            theirs = measure(melete, args.runs)
            row = {"file": name, "bytes": size, "job": job, "pieria": ours, "melete": theirs}
            print(json.dumps(row), flush=True)
            rows.append(row)
    print()
    print("| File | Job | pieria median (first) | ffmpeg/ffprobe median (first) | CPU: pieria / "
          "ffmpeg | Peak: pieria / ffmpeg |")
    print("|---|---|---|---|---|---|")
    for r in rows:
        p, f = r["pieria"], r["melete"]
        print(f"| {r['file']} | {r['job']} | {p['median_ms']} ms ({p['first_ms']}) | "
              f"{f['median_ms']} ms ({f['first_ms']}) | {p['cpu_ms']} / {f['cpu_ms']} ms | "
              f"{p['peak_kib'] / 1024:.1f} / {f['peak_kib'] / 1024:.1f} MiB |")


if __name__ == "__main__":
    main()
