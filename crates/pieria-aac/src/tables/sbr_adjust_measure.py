"""Measures how SBR sets the gain of each subband of its range from the envelopes, from two
black-box decoders, ffmpeg's (`aac`) and Apple's AudioToolbox (through `afconvert`), and writes
the constants as Rust beside this script (sbr_adjust.rs), the limiter test fixture
(crates/pieria-aac/src/sbr/adjust/limiters.txt) and a test stream's ffmpeg output
(crates/pieria-aac/tests/files/sbr-adjust-ffmpeg.f32).

    python3 sbr_adjust_measure.py

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). sbr_adjust.py reads one header's
gains; the bands and copies come from the rules sbr_freq_measure.py and sbr_patch_measure.py
measured. Standard library only; fourteen measurements at a time.
"""

import fractions
import math
import multiprocessing
import os
import struct
import sys
import tempfile

import sbr_adjust as A
import sbr_patch_measure as pm
import sbr_probe as sp
import sbr_qmf_measure as qm

HERE = os.path.dirname(os.path.abspath(__file__))
TOLERANCE = 3e-3   # a gain read within this of the rule's, against the unlimited gain
# The rule's thresholds are searched for between these many octaves, by limiter_bands.
SEARCH = {1: (0.30, 0.55), 2: (0.18, 0.32), 3: (0.10, 0.22)}
CRITICAL = sorted({math.log2(b / a) for a in range(1, 65) for b in range(a + 1, 65)})


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


# -- The rules the measurements left standing. --

def limiter_edges(low, copies, lb, octaves, protect_top=False):
    """The limiter bands' edges: the low-resolution edges and the copies' first subbands;
    the copies' first subbands and the end of the last copy are kept (with `protect_top`,
    AudioToolbox's way, the range's end too). Walking up, of two edges closer than `octaves`
    the upper goes unless kept, else the lower unless kept."""
    if lb == 0:
        return [low[0], low[-1]]
    kept = {c[0] for c in copies} | {copies[-1][1]}
    if protect_top:
        kept.add(low[-1])
    e = sorted(set(low) | {c[0] for c in copies})
    k = 1
    while k < len(e):
        if math.log2(e[k] / e[k - 1]) < octaves:
            if e[k] not in kept:
                del e[k]
                continue
            if e[k - 1] not in kept:
                del e[k - 1]
                continue
        k += 1
    return e


def predict(h, refs, energies, edges, limit, cap):
    """Each copied target's gain: sqrt(reference / energy), held to `limit` times the
    limiter band's own sqrt(sum of references / sum of energies), then all raised together
    until the band's energy is its references' (at most by `cap`). Targets above the last
    edge get none. refs covers every subband of the range; energies the copied ones."""
    out = {}
    for a, b in zip(edges, edges[1:]):
        ts = [t for t in range(a, b) if t in h.source]
        if not ts:
            continue
        sr = sum(refs[t] for t in range(a, b))
        se = sum(energies[t] for t in ts)
        top = limit * math.sqrt(sr / se) if limit else float("inf")
        g = {t: min(math.sqrt(refs[t] / energies[t]), top) for t in ts}
        boost = min(math.sqrt(sr / sum(energies[t] * g[t] ** 2 for t in ts)), cap)
        out.update({t: g[t] * boost for t in ts})
    return out


def misfit(h, got, refs, energies, edges, limit, cap):
    """The largest difference between the gains read and the rule's, against each
    target's unlimited gain."""
    want = predict(h, refs, energies, edges, limit, cap)
    return max(abs(abs(got[(t, 0)]) - want.get(t, 0.0)) / math.sqrt(refs[t] / energies[t])
               for t in h.source)


# -- One header with random envelope values, read for the limiter survey. --

def survey_one(job):
    key, lb, decoder = job
    try:
        h = A.Header(*key, lb=lb, lg=0)
    except ValueError:
        return job, None
    rng = A.rng_for(key)
    values = A.random_values(h, 1, rng)
    got = A.gains(h, [values], 1, decoder)
    if got is None:
        return job, None
    refs = {t: A.reference(values[A.band_of(h.high, t)], 0) for t in range(h.kx, h.k2)}
    energies = {t: A.energy(h, t, range(32)) for t in h.source}
    return job, {"gains": got[0], "fit": got[1], "refs": refs, "energies": energies,
                 "low": h.low, "copies": h.copies}


def _init():
    sp._TMP = tempfile.mkdtemp()


def survey(jobs):
    out = {}
    with multiprocessing.Pool(14, _init) as pool:
        for i, (job, rec) in enumerate(pool.imap_unordered(survey_one, jobs, chunksize=4)):
            out[job] = rec
            if i % 500 == 0:
                say("  read", i, "of", len(jobs))
    return out


def distinct_headers():
    """One header for each different pair of low-resolution table and copies."""
    seen = {}
    for job in pm.jobs():
        try:
            h = A.Header(*job)
        except ValueError:
            continue
        seen.setdefault((tuple(h.low), tuple(h.copies)), (job, h))
    return list(seen.values())


def interval(recs, lb, limit, cap, lo, hi, protect_top=False):
    """The thresholds between lo and hi octaves whose limiter bands fit every reading, as
    the critical ratios (where some header's bands change) around them: (lowest, highest,
    whether they run unbroken), or None."""
    cs = [c for c in CRITICAL if lo <= c <= hi]
    good = []
    for a, b in zip(cs, cs[1:]):
        m = (a + b) / 2
        if all(fits(rec, lb, m, limit, cap, protect_top) for rec in recs):
            good.append((a, b))
    if not good:
        return None
    return good[0][0], good[-1][1], len(good) == cs.index(good[-1][1]) - cs.index(good[0][0])


def fits(rec, lb, octaves, limit, cap, protect_top=False):
    h = rec["header"]
    edges = limiter_edges(rec["low"], rec["copies"], lb, octaves, protect_top)
    return misfit(h, rec["gains"], rec["refs"], rec["energies"], edges, limit, cap) < TOLERANCE


def sensitive(headers, lb, lo, hi):
    """Headers whose limiter bands change for some threshold between lo and hi octaves."""
    cs = [lo] + [c for c in CRITICAL if lo < c < hi] + [hi]
    return [job for job, h in headers
            if len({tuple(limiter_edges(h.low, h.copies, lb, (a + b) / 2))
                    for a, b in zip(cs, cs[1:])}) > 1]


def with_headers(readings):
    out = []
    for (key, lb, decoder), rec in readings.items():
        if rec is None or rec["fit"] > 0.01:
            continue
        rec["header"] = A.Header(*key, lb=lb, lg=0)
        rec["key"], rec["lb"], rec["decoder"] = key, lb, decoder
        out.append(rec)
    return out


# -- Single-header experiments. --

BASE = (6, 8, 8)  # a 24000 Hz core, range 16 to 41 (aac-sbr-bands.md)
LOUD = [28, 48, 20, 36, 22, 40]  # low-resolution values far apart, in 1.5 dB steps


def levels():
    """|G|^2 times the source's energy, against 2^(v/2) or 2^v, for one envelope a frame in
    1.5 dB steps and two in 3 dB steps, every subband with its own gain (interpolation on)
    and with one gain a band (off)."""
    rng = A.rng_for(BASE)
    for interp in (1, 0):
        h = A.Header(*BASE, lb=0, lg=3, interp=interp)
        for n in (1, 2):
            amp = 0 if n == 1 else 1
            envs = [A.random_values(h, 1, rng, 20, 36) if n == 1 else
                    A.random_values(h, 1, rng, 10, 18) for _ in range(n)]
            segs = A.segments(n)
            for decoder in ("aac", "at"):
                g, fit = A.gains(h, envs, 1, decoder)
                offs = []
                for t in h.source:
                    for i, seg in enumerate(segs):
                        b = A.band_of(h.high, t)
                        if interp:
                            e = A.energy(h, t, seg)
                        else:
                            lo, hi = h.high[b], h.high[b + 1]
                            e = sum(A.energy(h, u, seg) for u in range(lo, hi)) / (hi - lo)
                        v = envs[i][b] / 2 if amp == 0 else envs[i][b]
                        offs.append(math.log2(abs(g[(t, i)]) ** 2 * e) - v)
                say("interpolation %d, %d envelope(s) in %s dB steps, %s: fit within %.2g;"
                    " log2(|G|^2 E) - v%s from %.5f to %.5f; turn at most %.2g"
                    % (interp, n, "1.5" if amp == 0 else "3", decoder, fit,
                       "/2" if amp == 0 else "", min(offs), max(offs),
                       max(abs(math.atan2(v.imag, v.real)) for v in g.values())))
    return -round(sum(offs) / len(offs))


def borders():
    """The misfit with two envelopes' slots moved by s from 16 per envelope."""
    h = A.Header(*BASE, lb=0, lg=3)
    envs = [[12] * 12, [17] * 12]
    y = A.high_band(h, A.payload(h, envs, 1), A.payload(h, envs, 1, A.STEPS), "aac")
    for s in (-2, -1, 0, 1, 2):
        segs = [[(l + s) % 32 for l in range(16)], [(l + s) % 32 for l in range(16, 32)]]
        cols = [A.basis(h, t, seg) for t in sorted(h.source) for seg in segs]
        say("  envelopes starting at slots %d and %d: misfit %.2g"
            % (s % 32, 16 + s, A.fit(cols, y)[1]))


def smoothing(decoder):
    """Smoothing on: the gain at slot l as w_0 g(l) + w_1 g(l - 1) + ..., g the gains above.
    Returns the weights, lag 0 first."""
    h = A.Header(*BASE, lb=0, lg=3, smooth=0)
    envs = [[12, 13, 11, 14, 10, 12], [17, 16, 18, 15, 19, 16]]
    y = A.high_band(h, A.payload(h, envs, 0), A.payload(h, envs, 0, A.STEPS), decoder)
    segs = A.segments(2)
    g = {}
    for t in h.source:
        b = A.band_of(h.low, t)
        g[t] = [math.sqrt(A.reference(envs[i][b], 1) / A.energy(h, t, segs[i]))
                for i in (0, 1) for _ in range(16)]
    cols = []
    for lag in range(6):
        col = {}
        for t in h.source:
            w = tuple(g[t][(l - lag) % 32] for l in range(32))
            for k, v in A.basis(h, t, range(32), w).items():
                col[k] = col.get(k, 0j) + v
        cols.append(col)
    w, fit = A.fit(cols, y)
    say("smoothing (%s): misfit %.2g; weights %s; imaginary parts at most %.1g"
        % (decoder, fit, " ".join("%.5f" % v.real for v in w), max(abs(v.imag) for v in w)))
    return [v.real for v in w]


def limits():
    """The limiter's ceiling for limiter_gains 0, 1 and 2, and the most its boost restores,
    from one limiter band over the range and low-resolution values far apart."""
    found = {}
    for lg in (0, 1, 2):
        h = A.Header(*BASE, lb=0, lg=lg)
        for decoder in ("aac", "at"):
            g, fit = A.gains(h, [LOUD], 0, decoder)
            refs = {t: A.reference(LOUD[A.band_of(h.low, t)], 0) for t in h.source}
            es = {t: A.energy(h, t, range(32)) for t in h.source}
            ratio = {t: abs(g[(t, 0)]) / math.sqrt(refs[t] / es[t]) for t in h.source}
            top = max(ratio.values())
            free = [r for r in ratio.values() if r > top * 0.995]
            boost = sum(free) / len(free)
            mean = math.sqrt(sum(refs.values()) / sum(es.values()))
            clipped = [abs(g[(t, 0)]) / boost / mean for t in h.source
                       if ratio[t] < boost * 0.995]
            say("limiter_gains %d (%s): fit within %.2g; %d of %d gains held, at %.5f to %.5f"
                " times the band's; all raised by %.5f"
                % (lg, decoder, fit, len(clipped), len(ratio), min(clipped), max(clipped),
                   boost))
            found.setdefault(lg, []).append((sum(clipped) / len(clipped), boost))
    return found


# -- What the script writes. --

def decibels(v, places=1):
    return round(20 * math.log10(v), places) + 0.0


def f32(v):
    """The shortest decimal whose nearest 32-bit float is v's (read exactly, as Rust reads
    a literal, not through a 64-bit float)."""
    bits = struct.unpack("<I", struct.pack("<f", v))[0]
    near = [fractions.Fraction(struct.unpack("<f", struct.pack("<I", b))[0])
            for b in (bits - 1, bits, bits + 1)]
    for places in range(1, 10):
        text = "%.*g" % (places, float(near[1]))
        x = fractions.Fraction(text)
        if abs(x - near[1]) < min(abs(x - near[0]), abs(x - near[2])):
            return text if "." in text or "e" in text else text + ".0"
    return repr(v)


def rust(shift, limits, boost, octaves, weights):
    out = ["//! SBR's envelope adjustment: the energy each envelope value asks for, the limiter",
           "//! and the smoothing of gains over slots.",
           "//! Measured from ffmpeg's and Apple's AudioToolbox decoders by "
           "`sbr_adjust_measure.py`, which wrote",
           "//! this file (`docs/observations/aac-sbr-adjust.md`).", "",
           "/// An envelope value v asks each subband for an energy of 2^(v / 2 - this) per slot"
           " in 1.5 dB",
           "/// steps, 2^(v - this) in 3 dB steps, on the scale of the QMF banks (`sbr_qmf.rs`).",
           "pub const SBR_ENVELOPE_SHIFT: i32 = %d;" % shift, "",
           "/// The most a gain may be, over its limiter band's own, by limiter_gains 0 to 2"
           " (-3, 0 and",
           "/// +3 dB); limiter_gains 3 sets no limit.",
           "pub const SBR_LIMITS: [f32; 3] = [%s];" % ", ".join(f32(v) for v in limits), "",
           "/// The most the limiter raises a limiter band's gains by (+4 dB), to make up the",
           "/// energy it held back.",
           "pub const SBR_LIMITER_BOOST: f32 = %s;" % f32(boost), "",
           "/// Limiter band edges closer than this many octaves merge, by limiter_bands 1 to 3;",
           "/// limiter_bands 0 sets one band over the range.",
           "pub const SBR_LIMITER_OCTAVES: [f32; 3] = [%s];"
           % ", ".join(f32(v) for v in octaves), "",
           "/// With smoothing on, a slot's gain is the sum of these times the gains of that slot",
           "/// and the four before it, newest first.",
           "pub const SBR_SMOOTHING: [f32; 5] = [%s];" % ", ".join(f32(v) for v in weights),
           ""]
    return "\n".join(out)


def fixture(recs, octaves):
    lines = ["# The limiter bands' edges for each header and limiter_bands 1 to 3 that",
             "# sbr_adjust_measure.py read from ffmpeg: rate start stop crossover frequency_scale",
             "# alter_scale limiter_bands: edges. Written by sbr_adjust_measure.py."]
    for rec in sorted(recs, key=lambda r: (r["key"], r["lb"])):
        if rec["lb"] == 0 or rec["decoder"] != "aac":
            continue
        edges = limiter_edges(rec["low"], rec["copies"], rec["lb"], octaves[rec["lb"] - 1])
        lines.append("%s %d: %s" % (" ".join(map(str, rec["key"])), rec["lb"],
                                    " ".join(map(str, edges))))
    path = os.path.join(HERE, "..", "sbr", "adjust", "limiters.txt")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")


def test_values(frame, envelope, band):
    """The envelope values of the test stream, in 3 dB steps (crates/pieria-aac/src/sbr/
    adjust/tests.rs makes the same)."""
    return 8 + (3 * band + 5 * envelope + 7 * frame) % 9


def test_file():
    """ffmpeg's output for frames 4 and 5 of `sbr-qmf-core.aac`'s cores with SBR data: two
    envelopes a frame across the high-resolution bands, limiter bands 2 a octave, gains held
    to -3 dB, smoothing on, as 32-bit floats."""
    h = A.Header(*BASE, lb=2, lg=0, interp=1, smooth=0)
    out = []
    for i in range(8):
        x = sp.core(1000 + i, rate_index=6, top=1024)
        envs = [[test_values(i, e, b) for b in range(len(h.high) - 1)] for e in (0, 1)]
        sp.fill(x, (h.bits if i == 0 else "0") + A.payload(h, envs, 1))
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), 6))
    y = sp.decode(b"".join(out), "aac")[0]
    path = os.path.join(HERE, "..", "..", "tests", "files", "sbr-adjust-ffmpeg.f32")
    with open(path, "wb") as f:
        f.write(struct.pack("<%df" % 4096, *y[4 * 2048: 6 * 2048]))


def limiter_survey():
    """Reads every header for each limiter_bands setting; returns the readings and the
    thresholds that fit them all."""
    headers = distinct_headers()
    partial = [(job, h) for job, h in headers if h.copies[-1][1] < h.k2]
    full = [(job, h) for job, h in headers if h.copies[-1][1] == h.k2]
    sample = full[::max(1, len(full) // 150)]
    say("headers with different tables:", len(headers), "; copies stopping short of the end:",
        len(partial), "; others read:", len(sample))
    first = [(job, lb, "aac") for job, _ in partial + sample for lb in range(4)]
    readings = survey(first)
    recs = with_headers(readings)
    say("read", len(recs), "of", len(first), "(the rest refused or misread)")
    found = {}
    for lb in (1, 2, 3):
        lo, hi = SEARCH[lb]
        found[lb] = interval([r for r in recs if r["lb"] == lb], lb, A_LIMITS[0], A_BOOST,
                             lo, hi)
        say("limiter_bands %d, first pass: thresholds fitting every header from %.5f to %.5f"
            " octaves" % (lb, found[lb][0], found[lb][1]))
    more = []
    for lb in (1, 2, 3):
        lo, hi = found[lb][:2]
        more += [(job, lb, "aac") for job in sensitive(headers, lb, lo, hi)
                 if (job, lb, "aac") not in readings]
    say("headers whose limiter bands change within those thresholds, not yet read:", len(more))
    readings.update(survey(more))
    recs = with_headers(readings)
    octaves = []
    for lb in (1, 2, 3):
        lo, hi = found[lb][:2]
        got = interval([r for r in recs if r["lb"] == lb], lb, A_LIMITS[0], A_BOOST, lo, hi)
        n = sum(1 for r in recs if r["lb"] == lb)
        say("limiter_bands %d: %d headers; thresholds fitting all from %.5f to %.5f octaves"
            " (log2 of %s to %s), one run: %s"
            % (lb, n, got[0], got[1], ratio(got[0]), ratio(got[1]), got[2]))
        octaves.append((got[0] + got[1]) / 2)
    zero = [r for r in recs if r["lb"] == 0]
    say("limiter_bands 0: one band over the range fits %d of %d headers"
        % (sum(fits(r, 0, 0, A_LIMITS[0], A_BOOST) for r in zero), len(zero)))
    for lb in (1, 2, 3):
        rs = [r for r in recs if r["lb"] == lb]
        silent = [r for r in rs if limiter_edges(r["low"], r["copies"], lb, octaves[lb - 1])[-1]
                  < r["header"].k2]
        alt = sum(fits(r, lb, octaves[lb - 1], A_LIMITS[0], A_BOOST, True) for r in silent)
        say("limiter_bands %d: %d headers lose the range's end as an edge and leave copies"
            " above their last edge empty; keeping the end would fit %d of them"
            % (lb, len(silent), alt))
    return recs, octaves


def ratio(c):
    return next("%d/%d" % (b, a) for a in range(1, 65) for b in range(a + 1, 65)
                if abs(math.log2(b / a) - c) < 1e-12)


def audiotoolbox(recs, octaves):
    """AudioToolbox against the rule, over some of the headers read."""
    pick = [r for r in recs if r["lb"] == 2]
    short = [r for r in pick if r["header"].copies[-1][1] < r["header"].k2]
    rest = [r for r in pick if r["header"].copies[-1][1] == r["header"].k2][:60]
    got = with_headers(survey([(r["key"], 2, "at") for r in short + rest]))
    for name, group in (("copies stopping short", short), ("others", rest)):
        keys = {r["key"] for r in group}
        mine = [r for r in got if r["key"] in keys]
        ff = sum(fits(r, 2, octaves[1], A_LIMITS[0], A_BOOST) for r in mine)
        top = sum(fits(r, 2, octaves[1], A_LIMITS[0], A_BOOST, True) for r in mine)
        say("AudioToolbox, limiter_bands 2, %s: %d headers read; ffmpeg's limiter bands fit"
            " %d, keeping the range's end as an edge fits %d" % (name, len(mine), ff, top))


A_LIMITS = [10 ** (-3 / 20), 1.0, 10 ** (3 / 20)]
A_BOOST = 10 ** (4 / 20)


def main():
    shift = levels()
    borders()
    weights = smoothing("aac")
    smoothing("at")
    form = [math.cos(math.pi * i / 10) ** 2 / 3 for i in range(5)]
    say("smoothing weights against cos^2(pi i / 10) / 3: within %.2g"
        % max(abs(a - b) for a, b in zip(weights, form)))
    found = limits()
    for lg, want in enumerate(A_LIMITS):
        for lim, _ in found[lg]:
            if abs(lim / want - 1) > 1e-3:
                sys.exit("limiter_gains %d: %.5f is not %.1f dB" % (lg, lim, decibels(want)))
    if abs(found[0][0][1] / A_BOOST - 1) > 1e-3:
        sys.exit("the boost's cap is not 4 dB")
    say("limits %s dB, boost at most %s dB" % ([decibels(v[0][0]) for v in found.values()],
                                                decibels(found[0][0][1])))
    recs, octaves = limiter_survey()
    audiotoolbox(recs, octaves)
    with open(os.path.join(HERE, "sbr_adjust.rs"), "w") as f:
        f.write(rust(shift, A_LIMITS, A_BOOST, octaves, form))
    fixture(recs, octaves)
    test_file()


if __name__ == "__main__":
    main()
