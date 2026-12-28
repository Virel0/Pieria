#!/usr/bin/env python3
"""Sets a run of `compare.py` against the runs before it, on the same kind of machine, and names
the jobs that got slower, heavier or stopped being right (docs/decisions/whole-comparison.md).

    python3 bench/compare_history.py --results R --history H [--retry R2] [--keep]

What's compared is Pieria's share of ffmpeg's time and memory, as shared machines differ from run
to run and the two sides take turns on the same one. --retry writes R2, the results without the
jobs named, for `compare.py --results R2` to measure those once more. --keep adds this run to H.
Ends with 1 if any job is named.
"""
import argparse
import json
from pathlib import Path
import statistics

# Runs looked back on, and how many are needed before a share is judged.
BACK = 7
ENOUGH = 3
# How far past the median of those runs a share may go, and by how much of a second or how many
# KiB of Pieria's own at least: under that, a short job's noise.
SLOWER, SECONDS = 1.2, 0.05
HEAVIER, KIB = 1.2, 8 * 1024


def shares(rows):
    """Each job's verdict and Pieria's shares of ffmpeg's time and memory, where measured."""
    found = {}
    for row in rows:
        kept = found[row["job"]] = {"verdict": row["verdict"]}
        if "ours" in row:
            for key in ("wall", "peak"):
                kept[key] = row["ours"][key] / max(row["theirs"][key], 1e-6)
    return found


def worse(rows, past):
    """The jobs of `rows` that did worse than in the runs of `past`, the latest last, and how."""
    past, found = past[-BACK:], {}
    now = shares(rows)
    for row in rows:
        job = row["job"]
        before = [run[job] for run in past if job in run]
        if row["verdict"] != "right":
            if any(b["verdict"] == "right" for b in before):
                found[job] = f"was right, now: {row['verdict']} {row.get('note', '')}".strip()
            continue
        said = []
        for key, factor, least, word in (("wall", SLOWER, SECONDS, "time"),
                                         ("peak", HEAVIER, KIB, "memory")):
            known = [b[key] for b in before if key in b]
            if key not in now[job] or len(known) < ENOUGH:
                continue
            usual = statistics.median(known)
            over = row["ours"][key] - usual * row["theirs"][key]
            if now[job][key] > usual * factor and over > least:
                said.append(f"{now[job][key]:.2f} of ffmpeg's {word}, usually {usual:.2f}")
        if said:
            found[job] = "; ".join(said)
    return found


def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--results", type=Path, required=True)
    parser.add_argument("--history", type=Path, required=True)
    parser.add_argument("--retry", type=Path)
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
    rows, past = lines(args.results), lines(args.history)
    if not rows:
        raise SystemExit("no results")
    found = worse(rows, past)
    for job, how in found.items():
        print(f"- {job}: {how}")
    if not found:
        print(f"No job did worse than in the last {min(len(past), BACK)} runs.")
    if args.retry:
        args.retry.write_text("".join(json.dumps(r) + "\n" for r in rows if r["job"] not in found))
    if args.keep:
        args.history.parent.mkdir(parents=True, exist_ok=True)
        kept = [*past, shares(rows)][-4 * BACK:]
        args.history.write_text("".join(json.dumps(run) + "\n" for run in kept))
    return 1 if found else 0


if __name__ == "__main__":
    raise SystemExit(main())
