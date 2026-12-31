#!/usr/bin/env python3
"""Runs every job a media server asks of ffmpeg through Pieria and through ffmpeg, on the same
files, and writes a table: wall time, processor time, peak memory, time to the first segment, and
whether Pieria's answer is right (docs/decisions/whole-comparison.md).

    python3 bench/compare_files.py --film FILM --out DIR
    python3 bench/compare.py --pieria target/release/pieria --files DIR --film FILM --results R
    python3 bench/compare.py --results R --table

Each job runs once unmeasured, for its answer and to have the files in memory, then --runs times
with the two sides taking turns; a run that other programs disturbed is done again (Linux).
Results are added to R as they come, and a job already there is passed over, so a run cut short by
--minutes goes on where it stopped. Linux needs GNU time for peak memory. --gpu vaapi or nvidia
adds a card's jobs; --after-gpu names a command run after each of them, which stops everything
unless it ends with 0. --tuned also tries ffmpeg with faster options than the media server's, and
--vmaf scores pictures by VMAF beside SSIM.
"""
import argparse
import dataclasses
import fnmatch
import json
import os
from pathlib import Path
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time

import compare_checks
import compare_jobs
import compare_tuned

GNU_TIME = "/usr/bin/time"
LIMIT = 600


@dataclasses.dataclass
class Run:
    commands: list
    out: Path
    said: str = ""
    status: int = 0
    wall: float = 0.0
    cpu: float = 0.0
    peak: int = 0
    late: bool = False
    # Processors other programs used meanwhile.
    others: float = 0.0
    first: float | None = None
    scores: dict = dataclasses.field(default_factory=dict)

    @property
    def stdout(self):
        return self.out / "stdout"

    @property
    def asked(self):
        return [str(a) for a in self.commands[0]]


def watch(out, begun, ended, found):
    """Notes when the first segment is in the playlist."""
    while not ended.is_set():
        for name in ("segments.m3u8", "ffmpeg.m3u8"):
            try:
                text = (out / name).read_text()
            except OSError:
                continue
            if any(line and line[0] != "#" for line in text.splitlines()):
                found.append(time.perf_counter() - begun)
                return
        ended.wait(0.005)


def start(command, stdout, stderr, report):
    # Linux carries a process's peak memory across fork and exec, so a command started from
    # Python would report at least Python's own; GNU time's small footprint is the floor instead.
    if sys.platform.startswith("linux"):
        command = [GNU_TIME, "-f", "%M", "-o", report, *command]
    return subprocess.Popen([str(a) for a in command], stdin=subprocess.DEVNULL, stdout=stdout,
                            stderr=stderr, start_new_session=True)


def stop(run, children):
    """Ends commands that took too long, with what GNU time started for them."""
    run.late = True
    for child in children:
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def perform(build, tools, out, together=1, keep=False, segments=False,
            limit=LIMIT):
    """Runs one side of a job into the empty folder `out`; with `keep`, standard output stays."""
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    folders = [out] + [out / f"beside{n}" for n in range(1, together)]
    for folder in folders[1:]:
        folder.mkdir()
    sets = [build(tools, folder) for folder in folders]
    run = Run(sets[0], out)
    ended, found = threading.Event(), []
    used, begun = spent(), time.perf_counter()
    if segments:
        threading.Thread(target=watch, args=(out, begun, ended, found), daemon=True).start()
    kept = run.stdout if keep else os.devnull
    with open(kept, "wb") as stdout, tempfile.TemporaryFile() as said:
        for step in zip(*sets):
            reports = [tempfile.NamedTemporaryFile("r") for _ in step]
            children = [start(c, stdout, said, r.name) for c, r in zip(step, reports)]
            timer = threading.Timer(limit, stop, (run, children))
            timer.start()
            peaks = 0
            for child, report in zip(children, reports):
                _, status, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(status)
                run.cpu += usage.ru_utime + usage.ru_stime
                run.status = run.status or child.returncode
                numbers = report.read().split()
                # Darwin counts bytes; GNU time KiB.
                peaks += int(numbers[-1]) if numbers else usage.ru_maxrss // 1024
            timer.cancel()
            run.peak = max(run.peak, peaks)
        run.wall = time.perf_counter() - begun
        if used is not None:
            run.others = max(0.0, spent() - used - run.cpu) / run.wall
        ended.set()
        said.seek(0)
        run.said = said.read().decode(errors="replace")
    run.first = found[0] if found else (run.wall if segments else None)
    return run


def spent():
    """The processor time everything on the machine has taken, in seconds; None without /proc."""
    try:
        first = Path("/proc/stat").read_text().split("\n", 1)[0]
    except OSError:
        return None
    fields = [int(n) for n in first.split()[1:9]]
    return (sum(fields) - fields[3] - fields[4]) / os.sysconf("SC_CLK_TCK")


def settle(limit):
    """Waits, nothing of ours running, until other programs leave the machine alone."""
    for _ in range(100):
        before = spent()
        if before is None:
            return
        time.sleep(0.5)
        if (spent() - before) / 0.5 < limit:
            return
        time.sleep(0.5)
    print("the machine stays busy; measuring anyway", file=sys.stderr)


def after_gpu(command, job, run):
    if job.uses_gpu and run.late:
        raise SystemExit(f"stopped after {job.key}: a GPU run took too long and was ended")
    if command and job.uses_gpu and subprocess.run(command, shell=True).returncode:
        raise SystemExit(f"stopped after {job.key}: the check after a GPU run failed")


def one_job(job, tools, args, work):
    file = tools.files / job.file
    row = dict(job=job.key, group=job.group, name=job.name)
    if not file.exists():
        return {**row, "verdict": "no file"}
    tools.bits = 1.0
    sides = {"theirs": job.theirs, "ours": job.ours}

    def go(side, keep=False):
        run = perform(sides[side], tools, work / side, job.together, keep, job.segments,
                      args.limit)
        after_gpu(args.after_gpu, job, run)
        return run

    try:
        theirs = go("theirs", keep=True)
        ours = go("ours", keep=True)
        for _ in range(3):
            spent = compare_checks.bits(theirs) if job.match_bits and not ours.status else 0
            share = compare_checks.bits(ours) / spent if spent else 1.0
            if abs(share - 1) <= 0.01 or not share:
                break
            tools.bits /= share
            ours = go("ours", keep=True)
        if theirs.status:
            said = theirs.said.strip().splitlines() or [""]
            return {**row, "verdict": "ffmpeg failed", "note": said[0].replace(str(work), "")[:160]}
        if ours.status:
            said = (ours.said.strip().splitlines() or [""])[-1][:200]
            return {**row, "verdict": "not handled" if ours.status == 4 else "failed",
                    "status": ours.status, "note": said}
        right, note = job.check(tools, file, ours, theirs)
    except (subprocess.SubprocessError, ValueError, KeyError, IndexError, OSError,
            AttributeError) as error:
        return {**row, "verdict": "failed", "note": f"{type(error).__name__} in its command or check"}
    if args.tuned:
        row["scores"] = ours.scores
        row["tuned"] = tuned(job, tools, args, work, ours, theirs)
    runs = {"ours": [], "theirs": []}
    for _ in range(args.runs):
        for side in runs:
            runs[side].append(undisturbed(lambda: go(side), args.busy))
    for side, done in runs.items():
        row[side] = summed(done)
        if job.segments:
            row[side]["first"] = statistics.median(r.first for r in done)
    return {**row, "verdict": "wrong" if right is False else "right", "note": note,
            "bit_rate_factor": round(tools.bits, 4)}


def undisturbed(go, busy):
    for _ in range(4):
        settle(busy)
        run = go()
        # /proc counts hundredths of a second, too coarse to judge a short run by.
        if run.wall < 0.5 or run.others < busy:
            break
    return run


def summed(done):
    found = {k: statistics.median(getattr(r, k) for r in done) for k in ("wall", "cpu")}
    long = [r.others for r in done if r.wall >= 0.5]
    return {**found, "peak": max(r.peak for r in done), "others": round(max(long), 2) if long
            else None, "walls": [round(r.wall, 4) for r in done]}


def tuned(job, tools, args, work, ours, theirs):
    """ffmpeg's times for the job with faster options, and whether each answer still counts."""
    found, wanted = [], compare_checks.bits(theirs) if job.match_bits else 0
    for name in compare_tuned.variants(theirs.commands):
        share = 1.0

        def build(t, out):
            made = compare_tuned.variants(job.theirs(t, out))[name]
            return compare_tuned.spending(made, share)

        def go(keep=False):
            run = perform(build, tools, work / "tuned", job.together, keep, job.segments,
                          args.limit)
            after_gpu(args.after_gpu, job, run)
            return run

        for _ in range(3):
            first = go(keep=True)
            spent = compare_checks.bits(first) / wanted if wanted and not first.status else 1.0
            if abs(spent - 1) <= 0.01 or not spent:
                break
            share /= spent
        if first.status:
            found.append({"name": name, "counts": False, "wall": first.wall, "note": "failed"})
            continue
        try:
            right, note = job.check(tools, tools.files / job.file, ours, first)
        except (subprocess.SubprocessError, ValueError, KeyError, IndexError, OSError,
                AttributeError) as error:
            right, note = False, type(error).__name__
        counts = right is not False and (not job.match_bits or (
            spent <= 1 + compare_tuned.SPENT and compare_tuned.as_good(first.scores, ours.scores)))
        runs = [undisturbed(go, args.busy) for _ in range(args.runs)]
        found.append({"name": name, "counts": counts, **summed(runs), **first.scores,
                      "note": note})
    return found


def judged(row, margin):
    """The verdict with its speed: a job meets the rule when it's no slower and no heavier."""
    if "ours" not in row:
        return row["verdict"]
    slower = row["ours"]["wall"] > row["theirs"]["wall"] * (1 + margin)
    heavier = row["ours"]["peak"] > row["theirs"]["peak"] * (1 + margin)
    behind = " and ".join(w for w, is_ in (("slower", slower), ("heavier", heavier)) if is_)
    return ("wrong answer, " if row["verdict"] == "wrong" else "") + (behind or "meets the rule")


def table(rows, margin):
    def pair(row, key, form, unit=1.0):
        a, b = row["ours"].get(key), row["theirs"].get(key)
        return "" if a is None else f"{format(a * unit, form)} / {format(b * unit, form)}"

    counts = {}
    for group in dict.fromkeys(r["group"] for r in rows):
        print(f"\n### {group[0].upper()}{group[1:]}\n")
        print("| Job | Wall, s | Ratio | Processor, s | Peak, MiB | First segment, s | Verdict | "
              "Seen |\n|---|---|---|---|---|---|---|---|")
        for row in (r for r in rows if r["group"] == group):
            verdict = judged(row, margin)
            counts[verdict] = counts.get(verdict, 0) + 1
            cells = [""] * 5
            if "ours" in row:
                cells = [pair(row, "wall", ".3f"),
                         f"{row['ours']['wall'] / row['theirs']['wall']:.2f}",
                         pair(row, "cpu", ".2f"), pair(row, "peak", ".0f", 1 / 1024),
                         pair(row, "first", ".2f")]
            note = re.sub(r"\s+", " ", row.get("note", "")).replace("|", "/")
            print("| " + " | ".join([row["name"], *cells, verdict, note]) + " |")
    tuned_table(rows)
    print("\n" + "; ".join(f"{n} {v}" for v, n in sorted(counts.items(), key=lambda c: -c[1])))


def tuned_table(rows):
    """ffmpeg's faster options, job by job, each against the media server's own and Pieria."""
    rows = [r for r in rows if r.get("tuned") and "ours" in r]
    if not rows:
        return
    print("\n### ffmpeg with faster options\n\n| Job | Options | Wall, s | Pieria's share of it | "
          "Peak, MiB | SSIM, Pieria's | VMAF, Pieria's | As good as Pieria |\n"
          "|---|---|---|---|---|---|---|---|")
    for row in rows:
        for it in sorted(row["tuned"], key=lambda v: v["wall"]):
            cells = [row["name"], it["name"]]
            if "peak" not in it:
                print("| " + " | ".join([*cells, "", "", "", "", "", it["note"]]) + " |")
                continue
            cells += [f"{it['wall']:.3f}", f"{row['ours']['wall'] / it['wall']:.2f}",
                      f"{it['peak'] / 1024:.0f}"]
            for key, form in (("ssim", ".4f"), ("vmaf", ".2f")):
                pair = (it.get(key), row["scores"].get(key))
                cells.append("" if None in pair else ", ".join(format(v, form) for v in pair))
            print("| " + " | ".join([*cells, "yes" if it["counts"] else "no"]) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--results", type=Path, required=True, help="a file of one JSON row a job")
    parser.add_argument("--table", action="store_true", help="only print what's in --results")
    parser.add_argument("--margin", type=float, default=0.03, help="what counts as noise")
    parser.add_argument("--pieria")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--files", type=Path)
    parser.add_argument("--film", type=Path, help="the whole film, for the long jobs")
    parser.add_argument("--jobs", default="*", help="which, as 'group: name' with * and ?")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--minutes", type=float, help="start no job after this long")
    parser.add_argument("--busy", type=float, default=0.3,
                        help="wait until others use fewer processors than this (Linux)")
    parser.add_argument("--limit", type=float, default=LIMIT, help="the most seconds a run may take")
    parser.add_argument("--gpu", choices=("none", "vaapi", "nvidia"), default="none")
    parser.add_argument("--render-node", default="/dev/dri/renderD128")
    parser.add_argument("--after-gpu", help="a shell command run after each GPU run")
    parser.add_argument("--tuned", action="store_true", help="try faster ffmpeg options too")
    parser.add_argument("--svt-params", default="", help="-svtav1-params for ffmpeg's SVT-AV1")
    parser.add_argument("--vmaf", action="store_true", help="score pictures by VMAF as well")
    args = parser.parse_args()
    known = [json.loads(line) for line in args.results.read_text().splitlines()
             ] if args.results.exists() else []
    if args.table:
        return table(known, args.margin)
    begun, done = time.monotonic(), {row["job"] for row in known}
    with tempfile.TemporaryDirectory() as names, tempfile.TemporaryDirectory(
            dir=args.results.resolve().parent) as work:
        # Under names of their own: a system may give a program called ffmpeg less of the machine.
        for name, program in (("reference", args.ffmpeg), ("reference-probe", args.ffprobe)):
            os.symlink(Path(shutil.which(program)).resolve(), Path(names) / name)
        files = Path(names) / "files"
        files.mkdir()
        for path in args.files.resolve().iterdir():
            os.symlink(path, files / path.name)
        if args.film:
            os.symlink(args.film.resolve(), files / "film")
        tools = compare_jobs.Tools(str(Path(args.pieria).resolve()), f"{names}/reference",
                                   f"{names}/reference-probe", files, args.gpu, args.render_node,
                                   vmaf=args.vmaf, svt_params=args.svt_params)
        for job in compare_jobs.every_job():
            card = job.group.partition("transcode, ")[2]
            if (job.key in done or not fnmatch.fnmatch(job.key, args.jobs)
                    or card in ("vaapi", "nvidia") and card != args.gpu):
                continue
            if args.minutes and time.monotonic() - begun > args.minutes * 60:
                print("time is up; run it again to go on")
                return 75
            row = one_job(job, tools, args, Path(work))
            with args.results.open("a") as out:
                out.write(json.dumps(row) + "\n")
            print(f"{row['job']}: {judged(row, args.margin)} {row.get('note', '')}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
