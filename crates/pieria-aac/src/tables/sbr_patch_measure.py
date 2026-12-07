"""Measures how SBR fills its range with copies of the core's subbands, from two black-box
decoders, ffmpeg's (`aac`) and Apple's AudioToolbox (through `afconvert`), and checks the rule
docs/observations/aac-sbr-patches.md gives against every header measured.

    python3 sbr_patch_measure.py              # measure, keeping nothing
    python3 sbr_patch_measure.py --keep FILE  # also keep the measurements, as JSON lines
    python3 sbr_patch_measure.py --from FILE  # check measurements kept before

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). sbr_patch.py reads one header's
copies; the bands come from the rules sbr_freq_measure.py measured. Standard library only;
fourteen measurements at a time.
"""

import json
import multiprocessing
import os
import re
import subprocess
import sys
import tempfile

import sbr_freq_measure as bands
import sbr_patch
import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
# AudioToolbox's output starts this many samples later than ffmpeg's, for SBR streams
# (docs/observations/aac-sbr-qmf.md).
AT_SHIFT = 962
SIDE_RATES = (6, 8)


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


def load_tables():
    t = open(os.path.join(HERE, "sbr_frequencies.rs")).read()

    def table(name, width):
        body = t.split("pub static %s" % name)[1].split("];")[0].split("= [", 1)[1]
        rows = []
        for line in body.strip().splitlines():
            line = line.strip().rstrip(",")
            rows.append(None if line == "None" else
                        [int(v) for v in re.findall(r"\d+", line)][:width])
        return rows

    def const(name):
        return re.search(r"pub const %s: [^=]+= ([^;]+);" % name, t).group(1)

    per = [int(v) for v in re.findall(r"\d+", const("SBR_BANDS_PER_OCTAVE"))]
    most = [int(v) for v in re.findall(r"\d+", const("SBR_MAX_SUBBANDS"))]
    c = {"per_octave": per, "two_regions": float(const("SBR_TWO_REGIONS")),
         "warp": float(const("SBR_ALTER_WARP"))}
    return table("SBR_START", 16), table("SBR_STOP", 14), most, int(const("SBR_MAX_FIRST")), c


STARTS, STOPS, MOST, FIRST, CONSTANTS = load_tables()


def high_table(rate, start, stop, xover, fs, alter):
    """The high-resolution edges the bands rules give, or None where they refuse."""
    if not STARTS[rate] or not STOPS[rate]:
        return None
    k0 = STARTS[rate][start]
    k2 = min((stop - 12) * k0, 64) if stop >= 14 else STOPS[rate][stop]
    if not k0 or not k2 or k2 <= k0 or k2 - k0 > MOST[rate]:
        return None
    whole = bands.master(k0, k2, fs, alter, CONSTANTS)
    if whole is None or len(whole) - xover < 2 or whole[xover] > FIRST:
        return None
    return whole, whole[xover:]


def ffmpeg_complaint(data):
    p = subprocess.run([sp.FFMPEG, "-hide_banner", "-loglevel", "warning", "-f", "aac", "-i",
                        "-", "-f", "null", "-"], input=data, capture_output=True)
    lines = [line.split("] ")[-1] for line in p.stderr.decode().splitlines()]
    return lines[0] if lines else None


def measure(job):
    rate, start, stop, xover, fs, alter = job
    rec = {"rate": rate, "start": start, "stop": stop, "xover": xover, "fs": fs,
           "alter": alter}
    tables = high_table(*job)
    if tables is None:
        return rec
    whole, high = tables
    nlow = len(bands.halve(high)) - 1
    hdr = sp.header(amp=1, start=start, stop=stop, xover=xover, extra1=(fs, alter, 0),
                    extra2=(2, 3, 1, 1))
    rec.update(master=whole, kx=high[0], k2=high[-1])
    why = ffmpeg_complaint(sbr_patch.frames(hdr, nlow, 1, 14, rate))
    if why:
        rec["ffmpeg"] = why
    for d, shift in (("aac", 0), ("at", AT_SHIFT)):
        got = sbr_patch.sources(hdr, nlow, 1, rate, high[0], high[-1], d, shift)
        rec[d] = None if got is None else {t: classify(v) for t, v in got.items()}
    return rec


def classify(reading):
    """A target subband's source, "empty" where it holds nothing, or None where neither."""
    source, best, second, level = reading
    if level < -30:
        return "empty"
    if best >= 0.6 and second <= 0.45 and level > -10:
        return source
    return None


def jobs():
    """Every header the bands rules take at every core rate, frequency scale 2 with the alter
    scale and no crossover; at 24000 Hz and 16000 Hz, every other scale and every crossover;
    and at 48000 Hz, frequency scale 0 with every crossover."""
    out = [(r, a, b, 0, 2, 1) for r in range(3, 12) for a in range(16) for b in range(16)]
    out += [(r, a, b, 0, fs, alter) for fs, alter in ((1, 1), (3, 1), (0, 1), (2, 0), (1, 0),
                                                      (3, 0), (0, 0))
            for r in SIDE_RATES for a in range(16) for b in range(16)]
    out += [(r, a, b, x, 2, 1) for r in SIDE_RATES for a in range(16) for b in range(16)
            for x in range(1, 8)]
    # Crossovers that start the range past where the first copy ends, at 48000 Hz.
    out += [(3, a, b, x, 0, 1) for a in range(16) for b in range(16) for x in range(1, 8)]
    return [j for j in out if high_table(*j) is not None]


def _init():
    sp._TMP = tempfile.mkdtemp()


def measure_all(keep):
    todo = jobs()
    say("headers to measure:", len(todo))
    out = []
    with multiprocessing.Pool(14, _init) as pool:
        for i, rec in enumerate(pool.imap_unordered(measure, todo, chunksize=4)):
            out.append(rec)
            if keep:
                keep.write(json.dumps(rec) + "\n")
                keep.flush()
            if i % 1000 == 0:
                say("measured", i, "of", len(todo))
    return out


def patches(master, kx, goal, variant=None):
    """The copies the rule makes, as (first target, end, first source), before a last copy of
    fewer than three subbands is left out; None where no copy can start."""
    k0, k2, last = master[0], master[-1], len(master) - 1
    k = next(i for i, e in enumerate(master) if e >= goal) if goal < k2 else last
    usb, msb, out, rounds = kx, k0, [], 0
    while True:
        j = k
        sb = master[j]
        odd = (sb - 2 + k0) % 2
        while sb > k0 - 1 + msb - odd:
            j -= 1
            if j < 0:
                return None
            sb = master[j]
            odd = (sb - 2 + k0) % 2
        width = sb - usb
        if width > 0:
            out.append((usb, sb, k0 - odd - width))
            usb = msb = sb
        elif variant == "restart":
            # Tried and rejected: start again from where the empty copy ended.
            usb = msb = sb
        else:
            # No copy reaches past the range's start: the next draws on sources up to the
            # range's start, not the master table's.
            msb = usb
        rounds += 1
        if rounds > 2 * len(master):
            return None
        if master[k] - sb < 3:
            k = last
        if sb == k2:
            return out


def kept(copies):
    if len(copies) > 1 and copies[-1][1] - copies[-1][0] < 3:
        return copies[:-1]
    return copies


def source_map(copies):
    return {t: s + t - a for a, b, s in copies for t in range(a, b)}


def misreads(rec, decoder, goal, variant=None):
    """Targets whose reading disagrees with the rule's copies (readings neither clear nor
    empty are skipped)."""
    copies = patches(rec["master"], rec["kx"], goal, variant)
    if copies is None:
        return None
    want = source_map(kept(copies))
    got = rec.get(decoder) or {}
    return [(t, got[str(t)], want.get(t, "empty")) for t in range(rec["kx"], rec["k2"])
            if got.get(str(t)) is not None and got[str(t)] != want.get(t, "empty")]


def goals(recs):
    """For each core rate, the goal subbands with which the rule gives every AudioToolbox
    reading."""
    out = {}
    for rate in sorted({r["rate"] for r in recs}):
        rs = [r for r in recs if r["rate"] == rate and "kx" in r and not r.get("ffmpeg")
              and r.get("at")]
        fits = [g for g in range(1, 80) if all(misreads(r, "at", g) == [] for r in rs)]
        say("core rate", rate, ":", len(rs), "headers; goals that fit every one:",
            "%d to %d" % (fits[0], fits[-1]) if fits else "none",
            "" if not fits or fits == list(range(fits[0], fits[-1] + 1)) else fits)
        out[rate] = fits
    return out


def unfilled(rec):
    """The subbands of low-resolution bands that the rule's copies don't fill."""
    copies = kept(patches(rec["master"], rec["kx"], rec["goal"]))
    have = source_map(copies)
    low = bands.halve(rec["master"][rec["xover"]:])
    out = set()
    for a, b in zip(low, low[1:]):
        if any(t not in have for t in range(a, b)):
            out.update(range(a, b))
    return out


def check_ffmpeg(recs):
    """ffmpeg's readings against the rule. Where they differ, every such subband must read
    empty, and the copies must leave the top of the range unfilled; then either the
    subbands lie in the low-resolution band the copies don't fill, or they run on below it,
    with AudioToolbox's copies the rule's."""
    agree = band = below = 0
    for r in recs:
        if "kx" not in r or r.get("ffmpeg") or not r.get("aac"):
            continue
        bad = misreads(r, "aac", r["goal"])
        if not bad:
            agree += 1
            continue
        top = unfilled(r)
        if all(got == "empty" for _, got, _ in bad) and top:
            if all(t in top for t, _, _ in bad):
                band += 1
                continue
            if misreads(r, "at", r["goal"]) == [] and max(t for t, _, _ in bad) < max(top):
                below += 1
                say("  ffmpeg leaves empty below the band:", r["rate"], r["start"],
                    r["stop"], r["xover"], r["fs"], r["alter"], [t for t, _, _ in bad],
                    "unfilled", sorted(top))
                continue
        say("  ffmpeg differs otherwise:", r["rate"], r["start"], r["stop"], r["xover"],
            r["fs"], r["alter"], bad)
        return False
    say("ffmpeg: %d headers as the rule; %d differ only by leaving empty the copies in the "
        "band they don't fill, %d also below it" % (agree, band, below))
    return True


def refusals(recs):
    """ffmpeg's complaints about copies against the rule's count, and the most copies taken."""
    taken, refused, other = [], [], []
    for r in recs:
        if "kx" not in r:
            continue
        copies = patches(r["master"], r["kx"], r["goal"])
        why = r.get("ffmpeg") or ""
        n = None if copies is None else len(copies)
        if "Too many patches" in why or "patch construction failed" in why:
            refused.append((why.split(":")[0], n))
        elif why:
            other.append(why)
        elif r.get("aac") or r.get("at"):
            taken.append(n)
    say("copies (a short last one counted) in headers taken: up to", max(taken))
    for why in sorted({w for w, _ in refused}):
        ns = sorted({str(n) for w, n in refused if w == why})
        say("  ffmpeg: %s: %d headers, the rule's counts %s" %
            (why, sum(1 for w, _ in refused if w == why), ", ".join(ns)))
    say("other complaints:", len(other), sorted(set(other))[:3])
    return max(taken)


def rust(goal_by_rate, most):
    out = ["//! How SBR fills its range with copies of the core's subbands.",
           "//! Measured from ffmpeg's and Apple's AudioToolbox decoders by "
           "`sbr_patch_measure.py`, which wrote",
           "//! this file (`docs/observations/aac-sbr-patches.md`).", "",
           "/// The subband the first copies aim for, by core sample rate index; 64 where only",
           "/// the end of SBR's range is aimed for, 0 where none was measured.",
           "pub const SBR_PATCH_GOAL: [u8; 13] = [%s];" % ", ".join(
               str(goal_by_rate.get(r, 0)) for r in range(13)), "",
           "/// The most copies SBR's range may take, counting a short last one.",
           "pub const SBR_MAX_PATCHES: usize = %d;" % most, ""]
    return "\n".join(out)


def fixture(recs):
    """For crates/pieria-aac/src/sbr/patches/tests.rs: AudioToolbox's copies, read subband by
    subband, for each header where every subband read clearly, one header for each distinct
    set of copies: the header's fields, then each copy as first target, end and first
    source."""
    lines, seen = [], set()
    key = ("rate", "start", "stop", "xover", "fs", "alter")
    for r in sorted((r for r in recs if r.get("at")),
                    key=lambda r: tuple(r[k] for k in key)):
        got = r["at"]
        if any(v is None for v in got.values()) or r.get("ffmpeg"):
            continue
        copies, t = [], r["kx"]
        while t < r["k2"]:
            v = got[str(t)]
            if v == "empty":
                t += 1
                continue
            start = t
            while t < r["k2"] and got[str(t)] == v + t - start:
                t += 1
            copies.append("%d %d %d" % (start, t, v))
        text = ", ".join(copies)
        if text in seen:
            continue
        seen.add(text)
        lines.append(" ".join(str(r[k]) for k in key) + ": " + text)
    head = ["# Written by crates/pieria-aac/src/tables/sbr_patch_measure.py: AudioToolbox's",
            "# copies. rate start stop crossover scale alter: first target, end, first source"]
    return "\n".join(head + lines) + "\n"


def main():
    args = sys.argv[1:]
    if args[:1] == ["--from"]:
        recs = [json.loads(line) for line in open(args[1])]
    else:
        keep = open(args[1], "w") if args[:1] == ["--keep"] else None
        # Through JSON, as kept: subband numbers become the strings the checks look up.
        recs = [json.loads(json.dumps(rec)) for rec in measure_all(keep)]
    recs.sort(key=lambda r: tuple(r[k] for k in ("rate", "start", "stop", "xover", "fs",
                                                   "alter")))
    say("measured", len(recs), "headers")
    fits = goals(recs)
    chosen = {}
    for rate, gs in fits.items():
        if not gs:
            sys.exit("no goal fits core rate %d" % rate)
        # Where goals past every range fit, the goal never binds: 64 says so.
        chosen[rate] = 64 if gs[-1] >= 64 else (gs[0] + gs[-1]) // 2
    for r in recs:
        r["goal"] = chosen.get(r["rate"], 0)
    rejected = sum(1 for r in recs if "kx" in r and not r.get("ffmpeg") and r.get("at")
                   and misreads(r, "at", r["goal"], "restart") != [])
    say("  starting again from an empty copy's end instead, AudioToolbox's copies would differ"
        " in %d headers" % rejected)
    if not check_ffmpeg(recs):
        sys.exit("ffmpeg's copies differ from the rule elsewhere")
    most = refusals(recs)
    with open(os.path.join(HERE, "sbr_patches.rs"), "w") as f:
        f.write(rust(chosen, most))
    with open(os.path.join(HERE, "..", "sbr", "patches", "measured.txt"), "w") as f:
        f.write(fixture(recs))


if __name__ == "__main__":
    main()
