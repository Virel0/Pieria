"""Measures SBR's frequency bands from two black-box decoders, ffmpeg's (`aac`) and Apple's
AudioToolbox (through `afconvert`), and writes what the bands need as Rust beside this script:
sbr_frequencies.rs.

    python3 sbr_freq_measure.py              # measure every header, then write
    python3 sbr_freq_measure.py --keep FILE  # also keep the measurements, as JSON lines
    python3 sbr_freq_measure.py --from FILE  # write from measurements kept before

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). sbr_freq.py reads each header's bands
from crafted frames; this script measures every header at every core rate, tables where SBR's
range starts and stops, and finds the rules and constants that give every master, high- and
low-resolution and noise floor table both decoders showed. Where a rule's form was a guess, the
script says how many tables each other form it tried gets wrong. docs/observations/
aac-sbr-bands.md records what it printed. Standard library only; it runs fourteen measurements
at a time and takes about three hours.
"""

import json
import math
import multiprocessing
import os
import sys
import tempfile

import sbr_freq
import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
RATES = range(0, 12)
SCALES = [(fs, alter) for fs in (2, 1, 3, 0) for alter in (1, 0)]
# Headers measured again with each crossover and each noise bands field, at two core rates.
SIDE_RATES = (6, 8)


def jobs():
    """(rate, start, stop, crossover, frequency scale, alter scale, noise bands) to measure."""
    out = [(r, a, b, 0, fs, alter, 2) for fs, alter in SCALES for r in RATES
           for a in range(16) for b in range(16)]
    out += [(r, a, b, x, 2, 1, 2) for r in SIDE_RATES for a in range(16) for b in range(16)
            for x in range(1, 8)]
    out += [(r, a, b, 0, fs, 1, nb) for r in SIDE_RATES for a in range(16) for b in range(16)
            for fs in (2, 0) for nb in (0, 1, 3)]
    return out


def _init():
    sp._TMP = tempfile.mkdtemp()
    sbr_freq.load_codes(os.path.join(HERE, "sbr_books.rs"))


def _measure(job):
    return sbr_freq.measure(*job)


def measure_all(keep=None):
    todo = jobs()
    out = []
    with multiprocessing.Pool(14, _init) as pool:
        for i, rec in enumerate(pool.imap_unordered(_measure, todo, chunksize=4)):
            out.append(rec)
            if keep:
                keep.write(json.dumps(rec) + "\n")
                keep.flush()
            if i % 500 == 0:
                say("measured", i, "of", len(todo))
    return out


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


# -- The rules, as Python, the same as crates/pieria-aac/src/sbr/bands.rs. --

def rnd(x):
    return int(math.floor(x + 0.5))


def region(a, b, per_octave, sort=True):
    count = 2 * rnd(per_octave * math.log2(b / a) / 2)
    if count <= 0:
        return None
    edges = [rnd(a * (b / a) ** (i / count)) for i in range(count + 1)]
    widths = [edges[i + 1] - edges[i] for i in range(count)]
    return sorted(widths) if sort else widths


def master(k0, k2, fs, alter, c, variant=None):
    """The master table's edges, or None where the rule makes a band of no width or none.
    `c` holds the constants; `variant` names a form tried and rejected."""
    if fs == 0:
        span = k2 - k0
        width, count = (2, 2 * rnd(span / 4)) if alter else (1, 2 * (span // 2))
        if count <= 0:
            return None
        widths = [width] * count
        left = span - count * width
        i = 0
        while left < 0 and i < count:
            widths[i] -= 1
            left += 1
            i += 1
        i = count - 1
        while left > 0 and i >= 0:
            widths[i] += 1
            left -= 1
            i -= 1
        widths.sort()
    else:
        per = c["per_octave"][fs - 1]
        two = k2 / k0 > c["two_regions"]
        k1 = 2 * k0 if two else k2
        widths = region(k0, k1, per, variant != "unsorted")
        if widths is None:
            return None
        if two:
            warp = c["warp"] if alter else 1.0
            second = region(k1, k2, per / warp, variant != "unsorted")
            if second is None:
                return None
            if variant != "no-widening" and second[0] < widths[-1]:
                change = min(widths[-1] - second[0], (second[-1] - second[0]) // 2)
                second[0] += change
                second[-1] -= change
                second.sort()
            widths = widths + second
    if not widths or min(widths) <= 0:
        return None
    edges = [k0]
    for w in widths:
        edges.append(edges[-1] + w)
    return edges


def halve(high):
    bands = len(high) - 1
    return [high[0]] + [e for i, e in enumerate(high) if i and (bands - i) % 2 == 0]


def noise_edges(low, kx, k2, per_octave):
    bands = len(low) - 1
    count = max(rnd(per_octave * math.log2(k2 / kx)), 1)
    out, at = [low[0]], 0
    for k in range(count):
        at += (bands - at) // (count - k)
        out.append(low[at])
    return out


# -- Reading the measurements. --

def agreed(rec, key):
    """The edges both decoders gave, or None. Where SBR's copies of the core don't reach
    the top of its range, ffmpeg leaves those bands empty and shows only the edges below:
    those must be AudioToolbox's first ones."""
    got = rec.get(key)
    if not got:
        return None
    a, t = got["aac"], got["at"]
    if a == t:
        return t
    if len(a) < len(t) and a[:-1] == t[:len(a) - 1] and a[-1] <= t[len(a) - 1]:
        return t
    return None


def tables(recs):
    """Where SBR's range starts at each core rate and start field, and where it stops at each
    stop field below 14, from the headers both decoders agreed on; checks no header disagrees."""
    k0, k2, clash = {}, {}, 0
    for r in recs:
        e = agreed(r, "high_edges")
        if e is None or r["xover"]:
            continue
        for table, key, value in ((k0, (r["rate"], r["start"]), e[0]),
                                  (k2, (r["rate"], r["stop"]), e[-1])):
            if key[1] >= 14 and table is k2:
                continue
            if table.setdefault(key, value) != value:
                clash += 1
    say("range: start and stop disagreeing across headers:", clash)
    return k0, k2


def check_stop_rules(recs, k0):
    bad = {14: 0, 15: 0}
    seen = {14: 0, 15: 0}
    for r in recs:
        e = agreed(r, "high_edges")
        if e is None or r["xover"] or r["stop"] < 14:
            continue
        seen[r["stop"]] += 1
        if e[-1] != min((r["stop"] - 12) * e[0], 64):
            bad[r["stop"]] += 1
    say("stop 14: two times the start, capped at 64:", seen[14] - bad[14], "of", seen[14])
    say("stop 15: three times the start, capped at 64:", seen[15] - bad[15], "of", seen[15])


def masters(recs):
    """(k0, k2, fs, alter) -> the master table both decoders gave with crossover 0."""
    out = {}
    for r in recs:
        e = agreed(r, "high_edges")
        if e is not None and not r["xover"]:
            out[(e[0], e[-1], r["fs"], r["alter"])] = e
    return out


def fit(recs):
    """Finds the constants every master table agrees with: bands per octave for each
    frequency scale, the span past which there are two regions, the alter scale's widening."""
    m = masters(recs)
    c = {"per_octave": [None, None, None], "two_regions": 2.2, "warp": 1.0}
    for fs in (1, 2, 3):
        fits = []
        for per in range(4, 25):
            trial = dict(c, per_octave=[per] * 3, two_regions=99.0)
            one = [k for k in m if k[2] == fs and k[1] / k[0] <= 2.0]
            if one and all(master(*k, trial) == m[k] for k in one):
                fits.append(per)
        say("frequency scale", fs, "bands an octave that fit every one-octave table:", fits)
        c["per_octave"][fs - 1] = fits[0]
    # The span: every ratio a table shows one region at, and every one it shows two.
    one_at, two_at = [], []
    for k, e in m.items():
        if k[2] == 0:
            continue
        ratio = k[1] / k[0]
        as_one = master(*k, dict(c, two_regions=99.0)) == e
        as_two = master(*k, dict(c, two_regions=0.0, warp=1.3)) == e or \
            master(*k, dict(c, two_regions=0.0, warp=1.0)) == e
        if as_one and not as_two:
            one_at.append(ratio)
        elif as_two and not as_one:
            two_at.append(ratio)
    lo, hi = max(one_at), min(two_at)
    say("two regions past a span between", round(lo, 5), "and", round(hi, 5))
    c["two_regions"] = round((lo + hi) / 2, 4)
    warps = [w / 100 for w in range(100, 201)
             if all(master(*k, dict(c, warp=w / 100)) == e for k, e in m.items()
                    if k[2] and k[3] and k[1] / k[0] > c["two_regions"])]
    say("alter scale widening that fits every table:", warps[0], "to", warps[-1])
    c["warp"] = round((warps[0] + warps[-1]) / 2, 2)
    return c, m


def check_masters(m, c):
    bad = [k for k, e in m.items() if master(*k, c) != e]
    say("master tables the rules give:", len(m) - len(bad), "of", len(m), bad[:5])
    for v in ("unsorted", "no-widening"):
        n = sum(1 for k, e in m.items() if master(*k, c, v) != e)
        say("  as", v, "they would get wrong:", n)
    return not bad


def check_derived(recs, c):
    """The high-resolution table from the crossover, the low-resolution table, and the noise
    floor bands, against every header both decoders agreed on."""
    hi = lo = nz = unread = 0
    hi_bad, lo_bad = [], []
    per_noise = {}
    for r in recs:
        e = agreed(r, "high_edges")
        if e is None:
            continue
        if r["xover"]:
            # The crossover's table is the master's from the crossover on: the master is
            # the same header's without one, where both decoders showed it.
            base = r.get("_master")
            if base is None:
                unread += 1
            else:
                hi += 1
                if base[r["xover"]:] != e:
                    hi_bad.append(r)
        low = agreed(r, "low_edges")
        if low is not None:
            lo += 1
            if halve(e) != low:
                lo_bad.append(r)
        noise = agreed(r, "noise_edges")
        if noise is not None and low is not None:
            nz += 1
            per_noise.setdefault(r["nb"], []).append((low, e[0], e[-1], noise))
    say("high-resolution tables from the crossover:", hi - len(hi_bad), "of", hi,
        "(%d more without the master read)" % unread)
    say("low-resolution tables, every other edge:", lo - len(lo_bad), "of", lo)
    fits = {}
    for nb, rows in sorted(per_noise.items()):
        ok = [p / 4 for p in range(0, 25)
              if all(noise_edges(low, kx, k2, p / 4) == n for low, kx, k2, n in rows)]
        say("noise bands field", nb, ":", len(rows), "tables, noise bands an octave that fit:",
            ok)
        fits[nb] = ok
    return not hi_bad and not lo_bad, fits


def refusals(recs, k0, k2, c):
    """ffmpeg's refusals against the rules: the most subbands SBR's range may span at each
    core rate, from the spans taken and those refused ("too many QMF subbands", with the
    span), and any other refusal the rules don't make."""
    taken, refused, other = {}, {}, []
    for r in recs:
        if r["xover"]:
            continue
        rate = r["rate"]
        a = k0.get((rate, r["start"]))
        b = min((r["stop"] - 12) * a, 64) if a and r["stop"] >= 14 else \
            k2.get((rate, r["stop"]))
        why = r.get("ffmpeg")
        if why and "too many QMF subbands" in why:
            refused.setdefault(rate, []).append(int(why.rsplit(":", 1)[1]))
        elif why:
            if a and b and master(a, b, r["fs"], r["alter"], c) is not None:
                other.append((rate, r["start"], r["stop"], r["fs"], r["alter"], why))
        elif agreed(r, "high_edges"):
            e = agreed(r, "high_edges")
            taken.setdefault(rate, []).append(e[-1] - e[0])
    most = {}
    for rate in sorted(taken):
        hi = max(taken[rate])
        over = [s for s in refused.get(rate, []) if s > hi]
        under = [s for s in refused.get(rate, []) if 0 < s <= hi]
        say("core rate", rate, ": spans taken up to", hi, "subbands, refused from",
            min(over) if over else None, "; refused inside that:", len(under),
            "; refused at or below 0:", sum(1 for s in refused.get(rate, []) if s <= 0))
        most[rate] = hi
    say("other refusals the rules don't make:", len(other), other[:4])
    return most


def first_limit(recs, k0, k2, c):
    """The highest subband SBR's range may start at once the crossover is applied: ffmpeg
    refuses higher ones ("Start frequency border too high")."""
    taken, refused = [], []
    for r in recs:
        a = k0.get((r["rate"], r["start"]))
        b = (min((r["stop"] - 12) * a, 64) if r["stop"] >= 14 else
             k2.get((r["rate"], r["stop"]))) if a else None
        whole = master(a, b, r["fs"], r["alter"], c) if a and b and b > a else None
        if whole is None or len(whole) - r["xover"] < 2:
            continue
        if r.get("ffmpeg", "").startswith("Start frequency border too high"):
            refused.append(whole[r["xover"]])
        elif agreed(r, "high_edges"):
            taken.append(whole[r["xover"]])
    say("first subband taken up to", max(taken), "; refused from", min(refused))
    return max(taken)


def crosscheck(recs, k0, k2, c, most, first):
    """Each header ffmpeg refuses or takes, against what the rules do with it: refused for
    the same reason, or taken. Refusals over copies of the core ("patch") are left to the
    change that makes the high band; "unread" headers are taken by ffmpeg and by the rules
    but didn't land in both decoders."""
    tally = {}
    for r in recs:
        if r["rate"] not in most:
            continue
        a = k0.get((r["rate"], r["start"]))
        b = (min((r["stop"] - 12) * a, 64) if r["stop"] >= 14 else
             k2.get((r["rate"], r["stop"]))) if a else None
        if not a or not b:
            rule = "no table"
        elif b <= a or b - a > most[r["rate"]]:
            rule = "span"
        else:
            whole = master(a, b, r["fs"], r["alter"], c)
            if whole is None:
                rule = "master"
            elif len(whole) - r["xover"] < 2:
                rule = "crossover"
            elif whole[r["xover"]] > first:
                rule = "first subband"
            else:
                rule = "taken"
        why = r.get("ffmpeg")
        if why:
            seen = "patch" if "atch" in why else why.split(":")[0]
        else:
            seen = "taken" if agreed(r, "high_edges") else "unread"
        tally[(seen, rule)] = tally.get((seen, rule), 0) + 1
    for (seen, rule), n in sorted(tally.items()):
        say("  ffmpeg: %s; rules: %s: %d" % (seen, rule, n))
    return tally


def rust(k0, k2, c, noise, max_span, first):
    def row(table, rate, n):
        vals = [table.get((rate, i)) for i in range(n)]
        if all(v is None for v in vals):
            return "    None,"
        return "    Some([" + ", ".join(str(v or 0) for v in vals) + "]),"
    out = ["//! SBR's frequency bands: where its range starts and stops at each core rate, and the",
           "//! constants of the rules that place its bands.",
           "//! Measured from ffmpeg's and Apple's AudioToolbox decoders by "
           "`sbr_freq_measure.py`, which wrote",
           "//! this file (`docs/observations/aac-sbr-bands.md`).", "",
           "/// The first QMF subband of SBR's range, by core sample rate index and start field;",
           "/// None where no header at the rate decoded in both, 0 where that start didn't.",
           "#[rustfmt::skip]",
           "pub static SBR_START: [Option<[u8; 16]>; 13] = ["]
    out += [row(k0, r, 16) for r in range(13)]
    out += ["];", "",
            "/// The QMF subband after SBR's range, by core sample rate index and stop field below",
            "/// 14; None where no header at the rate decoded in both, 0 where that stop didn't.",
            "#[rustfmt::skip]",
            "pub static SBR_STOP: [Option<[u8; 14]>; 13] = ["]
    out += [row(k2, r, 14) for r in range(13)]
    out += ["];", "",
            "/// Bands an octave in the master table, by frequency scale 1 to 3.",
            "pub const SBR_BANDS_PER_OCTAVE: [u8; 3] = [%s];" % ", ".join(
                str(p) for p in c["per_octave"]), "",
            "/// The ratio of SBR's stop to its start past which the master table has two regions.",
            "pub const SBR_TWO_REGIONS: f64 = %r;" % c["two_regions"], "",
            "/// How much wider the second region's bands are with the alter scale.",
            "pub const SBR_ALTER_WARP: f64 = %r;" % c["warp"], "",
            "/// Noise floor bands an octave, by noise bands field.",
            "pub const SBR_NOISE_BANDS_PER_OCTAVE: [f32; 4] = [%s];" % ", ".join(
                "%r" % float(noise[nb]) for nb in range(4)), "",
            "/// The most QMF subbands SBR's range may span, by core sample rate index; 0 where",
            "/// none was measured.",
            "pub const SBR_MAX_SUBBANDS: [u8; 13] = [%s];" % ", ".join(
                str(max_span.get(r, 0)) for r in range(13)), "",
            "/// The highest QMF subband SBR's range may start at, after the crossover.",
            "pub const SBR_MAX_FIRST: u8 = %d;" % first, ""]
    return "\n".join(out)


def fixture(recs):
    """The tables both decoders showed at the first core rate measured with every crossover
    and noise bands field, for crates/pieria-aac/src/sbr/bands/tests.rs: header fields, then the
    high-resolution, low-resolution and noise floor edges (empty where not read). Of headers
    showing the same tables, only the first is kept."""
    lines, shown = {}, set()
    for r in sorted(recs, key=lambda r: tuple(r[k] for k in ("rate", "start", "stop", "xover",
                                                              "fs", "alter", "nb"))):
        e = agreed(r, "high_edges")
        if e is None or r["rate"] != SIDE_RATES[0]:
            continue
        key = tuple(r[k] for k in ("rate", "start", "stop", "xover", "fs", "alter", "nb"))
        parts = [e, agreed(r, "low_edges") or [], agreed(r, "noise_edges") or []]
        if repr(parts) in shown:
            continue
        shown.add(repr(parts))
        lines[key] = " ".join(map(str, key)) + ":" + "|".join(
            " ".join(map(str, p)) for p in parts)
    head = ["# Written by crates/pieria-aac/src/tables/sbr_freq_measure.py: the SBR band tables",
            "# both decoders showed. rate start stop crossover scale alter noise-bands:"
            "high|low|noise"]
    return "\n".join(head + [lines[k] for k in sorted(lines)]) + "\n"


def main():
    args = sys.argv[1:]
    if args[:1] == ["--from"]:
        recs = [json.loads(line) for line in open(args[1])]
    else:
        keep = open(args[1], "w") if args[:1] == ["--keep"] else None
        recs = measure_all(keep)
    k0, k2 = tables(recs)
    check_stop_rules(recs, k0)
    c, m = fit(recs)
    if not check_masters(m, c):
        sys.exit("the rules don't give every master table")
    by_header = {}
    for r in recs:
        e = agreed(r, "high_edges")
        if e is not None and not r["xover"]:
            by_header[(r["rate"], r["start"], r["stop"], r["fs"], r["alter"])] = e
    for r in recs:
        if r["xover"]:
            r["_master"] = by_header.get((r["rate"], r["start"], r["stop"], r["fs"],
                                          r["alter"]))
    ok, noise_fits = check_derived(recs, c)
    if not ok:
        sys.exit("the rules don't give every high- and low-resolution table")
    noise = {nb: (fits[len(fits) // 2] if fits else None) for nb, fits in noise_fits.items()}
    if any(noise.get(nb) is None for nb in range(4)):
        sys.exit("no noise bands an octave fits a field")
    max_span = refusals(recs, k0, k2, c)
    first = first_limit(recs, k0, k2, c)
    tally = crosscheck(recs, k0, k2, c, max_span, first)
    if any(seen not in ("taken", "unread", "patch") and rule == "taken"
           or seen == "taken" and rule != "taken" for seen, rule in tally):
        sys.exit("the rules and ffmpeg take different headers")
    with open(os.path.join(HERE, "sbr_frequencies.rs"), "w") as f:
        f.write(rust(k0, k2, c, noise, max_span, first))
    with open(os.path.join(HERE, "..", "sbr", "bands", "measured.txt"), "w") as f:
        f.write(fixture(recs))


if __name__ == "__main__":
    main()
