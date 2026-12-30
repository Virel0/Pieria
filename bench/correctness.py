#!/usr/bin/env python3
"""Compares what Pieria makes of many kinds of files with what ffmpeg and ffprobe make of them:
not how fast, but whether the answers are the same. `correctness_files.py` makes the files,
`correctness_jobs.py` holds the jobs, and `correctness_known.py` the differences explained, each
with the decision or observation that explains it.

    python3 bench/correctness.py --pieria target/release/pieria --out DIR
    python3 bench/correctness.py --pieria target/release/pieria --out DIR --group sound --only 'aac*'

Writes one line for each variant and job into DIR/GROUP.md: the same, differs as documented, not
handled (Pieria's status 4, which leaves the file to another program), or differs. Groups are run one at a time, their variants side by side. It ends with 1 if
anything differs that isn't explained.
"""
import argparse
import collections
import fnmatch
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import traceback
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import correctness_files
import correctness_jobs
import correctness_known

LIMIT = 60


class Tools:
    """Where the programs are, and what was already asked of them about a file."""

    def __init__(self, pieria, ffmpeg, ffprobe):
        self.pieria, self.ffmpeg, self.ffprobe = pieria, ffmpeg, ffprobe
        self.reports = {}

    def run(self, words):
        try:
            return subprocess.run([str(w) for w in words], capture_output=True, stdin=subprocess.DEVNULL,
                                  timeout=LIMIT)
        except subprocess.TimeoutExpired as late:
            return subprocess.CompletedProcess(late.cmd, 99, b"", b"took over a minute")

    def ours(self, *words):
        return self.run([self.pieria, *words])

    def theirs(self, program, *words):
        return self.run([program, "-v", "error", *(["-nostdin"] if program == self.ffmpeg else []), *words])

    def said(self, done, whole=False):
        text = done.stderr.decode(errors="replace").strip()
        return text if whole else (text.splitlines() or [""])[-1][:200]

    def refused(self, done):
        if done.returncode == 0:
            return ["nothing found"]
        return [f"status {done.returncode}: {self.said(done).removeprefix('pieria: ')}"]

    def report(self, file):
        if file not in self.reports:
            done = self.ours("probe", file)
            self.reports[file] = json.loads(done.stdout) if done.returncode == 0 else {"streams": [], "attachments": []}
        return self.reports[file]

    def details(self, file, kind):
        """The first stream of a kind as Pieria reports it, or ffprobe's codec where it doesn't."""
        for stream in self.report(file)["streams"]:
            if stream["details"]["kind"] == kind:
                codec = stream["codec"]
                return {**stream["details"], "codec": codec if isinstance(codec, str) else str(codec)}
        return None

    def video(self, file):
        return self.details(file, "video")

    def audio(self, file):
        return self.details(file, "audio")

    def audio_facts(self, path):
        said = self.theirs(self.ffprobe, "-select_streams", "a:0", "-show_entries",
                           "stream=sample_rate,channels,channel_layout,start_time,duration", "-of", "json", path)
        return json.loads(said.stdout)["streams"][0]

    def start(self, path):
        said = self.theirs(self.ffprobe, "-show_entries", "format=start_time", "-of", "json", path)
        return float(json.loads(said.stdout)["format"].get("start_time") or 0)

    def copy(self, file, folder, form, video, audio):
        """ffmpeg's copy into a segment for each keyframe, as HLS is served."""
        folder.mkdir()
        codec, container = (self.video(file) or {}).get("codec"), self.report(file)["container"]
        in_stream = container in ("mpegts", "avi")
        if form == "ts":
            # A transport stream's or AVI's keyframes come with their parameter sets.
            keep = ["-bsf:v", f"{codec}_mp4toannexb" + ("" if in_stream else ",dump_extra=freq=keyframe")]
            kind, ending = ["-hls_segment_type", "mpegts", "-hls_segment_options", "avoid_negative_ts=disabled"], "ts"
        else:
            keep = ["-tag:v", "hvc1" if codec == "hevc" else "avc1", "-strict", "unofficial", "-output_ts_offset", 10]
            if container == "mpegts" and (self.audio(file) or {}).get("codec") == "aac":
                keep += ["-bsf:a", "aac_adtstoasc"]
            kind, ending = ["-hls_segment_type", "fmp4", "-hls_fmp4_init_filename", "init.mp4", "-hls_segment_options",
                            "avoid_negative_ts=disabled:use_editlist=0:movflags=+skip_sidx+frag_discont"], "m4s"
        return self.theirs(self.ffmpeg, "-copyts", "-i", file, "-map", f"0:{video}",
                           *(["-map", f"0:{audio}"] if audio is not None else []), "-c", "copy", *keep,
                           "-hls_time", "0.001", "-avoid_negative_ts", "disabled", "-f", "hls",
                           "-hls_list_size", "0", *kind, "-hls_segment_filename", folder / f"seg%d.{ending}",
                           folder / "list.m3u8")


def compare(tools, variant, file, name, job, work):
    folder = Path(tempfile.mkdtemp(dir=work))
    try:
        wrong, note = job(tools, file, folder)
    except Exception:  # A check that breaks is a line in the table, not the end of the run.
        wrong, note = [f"the check failed: {traceback.format_exc().strip().splitlines()[-1]}"], ""
        if os.environ.get("CORRECTNESS_DEBUG"):
            traceback.print_exc()
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    if wrong is None:
        return None
    left, reasons = correctness_known.explain(variant, name, wrong)
    if not wrong:
        state = "same"
    elif all(w.startswith("status 4") for w in wrong):
        state = "not handled"
    elif left:
        state = "differs"
    else:
        state = "as documented"
    return {"variant": variant, "job": name, "state": state, "said": "; ".join(left or wrong),
            "why": ", ".join(reasons), "note": note}


def rows(tools, variant, file, chosen, work):
    """Every comparison of one variant, in a process of its own."""
    found = []
    video, audio = tools.video(file), tools.audio(file)
    for name, (job, fits) in correctness_jobs.JOBS.items():
        if fnmatch.fnmatch(name, chosen) and fits(video and video["codec"], audio and audio["codec"]):
            row = compare(tools, variant, file, name, job, work)
            if row:
                found.append(row)
    return found


def table(found):
    lines = ["| Variant | Job | Result | What differs | Explained by | Seen |", "|---|---|---|---|---|---|"]
    lines += ["| " + " | ".join(str(r[k]).replace("|", "/").replace("\n", " ") for k in
                               ("variant", "job", "state", "said", "why", "note")) + " |" for r in found]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--pieria", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="for the files, the work and the tables")
    parser.add_argument("--group", choices=[*correctness_files.groups(True)], action="append")
    parser.add_argument("--film", type=Path, help="a folder with compare_files.py's film clips, to add them")
    parser.add_argument("--only", default="*", help="variants, as a shell pattern")
    parser.add_argument("--job", default="*", help="jobs, as a shell pattern")
    parser.add_argument("--workers", type=int, default=6)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    args = parser.parse_args()
    files, work = args.out / "files", args.out / "work"
    for folder in (files, work):
        folder.mkdir(parents=True, exist_ok=True)
    tools = Tools(args.pieria.resolve(), args.ffmpeg, args.ffprobe)
    total = collections.Counter()
    correctness_files.prepare(args.ffmpeg, files, args.workers, args.film)
    groups = correctness_files.groups(args.film)
    for group in args.group or groups:
        begun = time.monotonic()
        names = [n for n in groups[group] if fnmatch.fnmatch(n, args.only)]
        with ProcessPoolExecutor(args.workers) as pool:
            each = pool.map(rows, *zip(*((tools, n, files / n, args.job, work) for n in names if (files / n).exists())))
            found = [row for part in each for row in part]
        (args.out / f"{group}.md").write_text(table(found))
        for row in found:
            if row["state"] == "differs":
                print(f"{row['variant']}, {row['job']}: {row['said']}")
        counts = collections.Counter(r["state"] for r in found)
        total += counts
        print(f"{group}: {len(names)} variants, {len(found)} comparisons, {dict(counts)}, "
              f"{time.monotonic() - begun:.0f} s", flush=True)
    return 1 if total["differs"] else 0


if __name__ == "__main__":
    sys.exit(main())
