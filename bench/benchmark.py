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
- pcm: `pieria pcm` against Melete's ffmpeg runs for intro and credit fingerprints
  (src/segments/mod.rs, decode and audio): the opening quarter (at most 600 s) and the last
  quarter (at most 360 s) of the first audio stream, mono, at 8 kHz, as s16le; both runs add up.
  The file's length comes from `pieria probe`. pcm-matched runs ffmpeg the same way with
  `aresample`'s filter_size=128, the quality `docs/decisions/resampling.md` holds Pieria to.
- analysis: `pieria pcm FILE --format f32le --loudness` against Melete's one ffmpeg run for
  music analysis (src/sound/decoding.rs, decode): the first audio stream at its own layout as
  f32le to a pipe, and through loudnorm beside it.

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


def windows(pieria, path):
    """Melete's intro and credit windows for the file at `path`, as (start, length) pairs."""
    report = json.loads(subprocess.run([pieria, "probe", path], capture_output=True).stdout)
    duration = report["duration_ns"] / 1e9
    opening = min(duration * 0.25, 600.0)
    end = min(duration * 0.25, 360.0)
    credits_from = max(duration - end, opening)
    return [(0.0, opening), (credits_from, duration - credits_from)]


def pcm_commands(pieria, ffmpeg, path, matched):
    """Pieria's and Melete's commands for the fingerprint windows of `path`."""
    ours, theirs = [], []
    for start, length in windows(pieria, path):
        ss, t = f"{start:.3f}", f"{length:.3f}"
        ours.append([pieria, "pcm", path, "--from", ss, "--duration", t, "--channels", "1",
                     "--rate", "8000", "--format", "s16le"])
        quality = ["-af", "aresample=filter_size=128"] if matched else []
        theirs.append([ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-ss", ss,
                       "-t", t, "-i", path, "-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1",
                       *quality, "-ar", "8000", "-f", "s16le", "pipe:1"])
    return ours, theirs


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
    parser.add_argument("--ffmpeg", help="for the loudness, pcm and analysis jobs")
    parser.add_argument("--jobs", default="probe,keyframes",
                        help="comma-separated: probe, keyframes, loudness, pcm, pcm-matched, "
                             "analysis")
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
        for job in ("pcm", "pcm-matched"):
            if job in wanted:
                jobs[job] = pcm_commands(args.pieria, args.ffmpeg, path, job == "pcm-matched")
        if "analysis" in wanted:
            jobs["analysis"] = (
                [[args.pieria, "pcm", path, "--format", "f32le", "--loudness"]],
                [[args.ffmpeg, "-hide_banner", "-nostats", "-v", "info", "-nostdin", "-i",
                  "file:" + path, "-vn", "-filter_complex",
                  "[0:a:0]asplit=2[raw][loud];[loud]loudnorm=print_format=json[measured]",
                  "-map", "[raw]", "-f", "f32le", "pipe:1", "-map", "[measured]", "-f", "null",
                  "-"]],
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
