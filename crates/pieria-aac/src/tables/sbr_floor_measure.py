"""Measures SBR's noise from two black-box decoders, ffmpeg's (`aac`) and Apple's AudioToolbox
(through `afconvert`): the table it draws from and how it walks it, how loud the noise floors
make it, and what the limiter, the smoothing and a new header do to it. Writes the table and
constants as Rust beside this script (sbr_floor.rs) and a test stream's ffmpeg output
(crates/pieria-aac/tests/files/sbr-noise-ffmpeg.f32).

    python3 sbr_floor_measure.py

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). sbr_floor.py separates the noise and
reads it; the bands, copies and gains come from the rules the earlier scripts measured.
Standard library only.
"""

import math
import os
import random
import re
import struct
import sys

import sbr_adjust as A
import sbr_adjust_measure as am
import sbr_floor as F
import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
FRAMES = 24      # frames read for the table: 768 slots, each entry read about three times
LOUD = 40        # the envelope value of the subbands the table is read in
SMOOTHING = [float(v) for v in re.findall(
    r"-?\d\.\d+", open(os.path.join(HERE, "sbr_adjust.rs")).read().split("SBR_SMOOTHING")[1]
    .split("];")[0])]


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


def flat(h, value, floor, n_env=1):
    """Every band at one value, every noise band at one floor."""
    nh = len(h.high) - 1
    nq = len(h.noise) - 1
    return F.payload(h, [[value] * nh] * n_env, 1, [[floor] * nq] * (1 if n_env == 1 else 2))


def reference(value, n_env=1):
    return 2.0 ** (value / 2 - 31) if n_env == 1 else 2.0 ** (value - 31)


def need(ok, what):
    """Stops the script where a measurement leaves the model it writes."""
    if not ok:
        sys.exit("not as modelled: " + what)


def misfit(a, b, lo, hi):
    return max(abs(x - y) for x, y in zip(a[lo:hi], b[lo:hi])) / max(abs(v) for v in b[lo:hi])


def full_noise(h, table, level, n_slots, n, origin=0, rule=None):
    """Noise at one level in every subband of the range, read from `table` by `rule`."""
    rule = rule or (lambda t, l: F.index(h, t, l, origin))
    return F.signal({(t, l): level * table[rule(t, l) % 512]
                     for t in range(h.kx, h.k2) for l in range(n_slots)}, n)


# -- The table. --

def separation():
    """The noise part doesn't depend on the core: two different cores give the same."""
    h = F.Setup()
    data = F.plain(h, lambda i: flat(h, 30, 0), 6)
    a = F.parts(6, data, 6)[1]
    b = F.parts(6, data, 6, same=True)[1]
    say("noise part with two different cores: largest difference %.2g of a peak %.2g"
        % (max(abs(x - y) for x, y in zip(a, b)), max(abs(v) for v in a)))


def table():
    """The table, fitted from two loud subbands at the bottom of the range, each noise floor
    0 there and 30 elsewhere, read by the index rule; then the rule checked."""
    h = F.Setup(nb=3)
    nh, nq = len(h.high) - 1, len(h.noise) - 1
    values = [LOUD, LOUD] + [0] * (nh - 2)
    floors = [[0] + [30] * (nq - 1)]
    _, y = F.parts(6, F.plain(h, lambda i: F.payload(h, [values], 1, floors), FRAMES), FRAMES)
    q = F.ratio(0)
    level = math.sqrt(reference(LOUD) * q / (1 + q))
    got = F.fit_table(h, y, [h.kx, h.kx + 1], 32 * FRAMES, level)
    model = F.signal({(t, l): level * got[F.index(h, t, l)]
                      for t in (h.kx, h.kx + 1) for l in range(32 * FRAMES)}, len(y))
    say("table: 512 entries, from subbands %d and %d over %d slots: misfit %.2g; mean |W|^2"
        " %.4f; parts from %.5f to %.5f"
        % (h.kx, h.kx + 1, 32 * FRAMES, misfit(model, y, 0, 64 * 32 * FRAMES),
           sum(abs(v) ** 2 for v in got) / 512, min(min(v.real, v.imag) for v in got),
           max(max(v.real, v.imag) for v in got)))
    return got


def check_index(tab):
    """The table and rule against whole ranges of noise: other headers, the stream's first
    frame, other rules, and AudioToolbox."""
    q = F.ratio(0)
    level = math.sqrt(reference(30) * q / (1 + q))
    for key in ((6, 8, 8), (6, 5, 8), (6, 10, 4)):
        h = F.Setup(*key)
        n = 64 * 32 * 5
        for decoder in ("aac", "at"):
            if decoder == "at" and key != (6, 8, 8):
                continue
            _, y = F.parts(6, F.plain(h, lambda i: flat(h, 30, 0), 6), 6, decoder)
            rules = {"index": None}
            if decoder == "aac" and key == (6, 5, 8):
                rules.update({
                    "t instead of t - kx": lambda t, l: h.width * l + t,
                    "width - 1 a slot": lambda t, l: (h.width - 1) * l + t - h.kx,
                    "width + 1 a slot": lambda t, l: (h.width + 1) * l + t - h.kx,
                    "511 entries": lambda t, l: (h.width * l + t - h.kx) % 511})
            for name, rule in rules.items():
                model = full_noise(h, tab, level, 160, n, rule=rule)
                lo = 2048 if decoder == "at" else 0
                if rule is None:
                    need(misfit(model, y, lo, n) < 1e-4, "the index rule")
                say("  range %d to %d (width %d), %s, %s: misfit %.2g from sample %d"
                    % (h.kx, h.k2, h.width, decoder, name, misfit(model, y, lo, n), lo))


# -- Levels. --

def columns(h, tab, groups, n):
    """Unit noise in each group (subbands, slots), n samples from the stream's start."""
    return [F.noise_column(h, tab, ts, slots, n) for ts, slots in groups]


def floors(tab):
    """The noise level and the copies' gains for several noise floors."""
    h = F.Setup()
    for q in (0, 3, 6, 12, 20):
        _, y = F.parts(6, F.plain(h, lambda i: flat(h, 30, q), 5), 5)
        n = 64 * 32 * 4
        cols = columns(h, tab, [(range(h.kx, h.k2), range(32 * f, 32 * f + 32))
                                for f in range(4)], n)
        w, fit = F.weights(cols, y, 2048, n)
        Q = F.ratio(q)
        need(abs(w[2] ** 2 / reference(30) / (Q / (1 + Q)) - 1) < 1e-3, "noise floor %d" % q)
        say("noise floor %2d: level^2 / reference %.6f, Q/(1+Q) with Q = 2^(6-q) %.6f;"
            " misfit %.2g" % (q, w[2] ** 2 / reference(30), Q / (1 + Q), fit))
    for q in (0, 6, 12):
        def data(rise):
            return F.plain(h, lambda i: flat(h, 30 + rise, q), A.FRAMES)
        ya = F.parts(6, data(0), A.FRAMES, same=True)[0]
        yb = F.parts(6, data(A.STEPS), A.FRAMES, same=True)[0]
        start = 2048 * A.READ
        hf = [(b - a) / (A.SCALE - 1) for a, b in zip(ya[start:start + 2048],
                                                      yb[start:start + 2048])]
        keys = sorted(h.source)
        g, fit = A.fit([A.basis(h, t, range(32)) for t in keys], hf)
        Q = F.ratio(q)
        r = [abs(v) ** 2 * A.energy(h, t, range(32)) * (1 + Q) / reference(30)
             for t, v in zip(keys, g)]
        say("noise floor %2d: copies' |G|^2 E (1 + Q) / reference from %.5f to %.5f; misfit %.2g"
            % (q, min(r), max(r), fit))


EPSILON = 2.0 ** -37


def rule(refs, qs, es, edges, lim, cap=10 ** 0.2, eps=EPSILON):
    """Each subband's noise level over sqrt(ref Q / (1 + Q)): its gain's share left by the
    limiter, times the limiter band's boost (aac-sbr-noise.md). es: copied subbands only."""
    out = {}
    for a, b in zip(edges, edges[1:]):
        ts = range(a, b)
        sr = sum(refs[t] for t in ts)
        se = sum(es.get(t, 0.0) for t in ts)
        top = lim * math.sqrt(sr / se) if lim else float("inf")
        made, share = 0.0, {}
        for t in ts:
            gu = math.sqrt(refs[t] / ((es.get(t, 0.0) + eps) * (1 + qs[t])))
            g = min(gu, top)
            share[t] = g / gu
            made += es.get(t, 0.0) * g * g + refs[t] * qs[t] / (1 + qs[t]) * share[t] ** 2
        boost = min(math.sqrt(sr / made), cap)
        out.update({t: share[t] * boost for t in ts})
    return out


def read_factors(h, tab, y, refs, qs, frames=(3, 4), halves=False):
    """Each subband's noise level, over sqrt(ref Q / (1 + Q)), read over the given frames of
    a repeating stream; with `halves`, each half frame's apart, and the first half's given."""
    n = 64 * 32 * (frames[-1] + 1)
    ts = list(range(h.kx, h.k2))
    slots = range(32 * frames[0] - 10, 32 * frames[-1] + 32)
    parts = [[l for l in slots if (l % 32 < 16) == first] for first in (True, False)]
    groups = [([t], p) for p in (parts if halves else [list(slots)]) for t in ts]
    w, fit = F.weights(columns(h, tab, groups, n), y, 64 * 32 * frames[0], n)
    return {t: v / math.sqrt(refs[t] * qs[t] / (1 + qs[t])) for t, v in zip(ts, w)}, fit


def limiter(tab):
    """Noise levels under the limiter (limit -3 dB, one limiter band), random values and
    floors, against the rule."""
    rng = random.Random(7)
    for interp in (1, 0):
        h = F.Setup(nb=2, lg=0, interp=interp)
        nl, nq = len(h.low) - 1, len(h.noise) - 1
        worst, held = 0.0, 0
        for _ in range(3):
            values = [rng.randint(24, 40) for _ in range(nl)]
            fl = [rng.randint(0, 14) for _ in range(nq)]
            data = F.plain(h, lambda i: F.payload(h, [values], 0, [fl]), A.FRAMES)
            _, y = F.parts(6, data, A.FRAMES, same=True)
            refs = {t: reference(values[F.band_of(h.low, t)]) for t in range(h.kx, h.k2)}
            qs = {t: F.ratio(fl[F.band_of(h.noise, t)]) for t in range(h.kx, h.k2)}
            es = F.core_energy(h, 140, range(32))
            if not interp:
                es = band_means(h, es)
            got, _ = read_factors(h, tab, y, refs, qs, (A.READ - 1, A.READ))
            want = rule(refs, qs, es, [h.kx, h.k2], am.A_LIMITS[0])
            worst = max(worst, max(abs(got[t] / want[t] - 1) for t in got))
            held += sum(1 for t in got if got[t] < max(got.values()) * 0.999)
        need(worst < 1e-4, "the limiter's hold on noise")
        say("limiter, interpolation %d: noise levels within %.2g of the rule over 3 headers"
            " (%d subbands held)" % (interp, worst, held))


def band_means(h, es):
    out = {}
    for a, b in zip(h.low, h.low[1:]):
        m = sum(es.get(t, 0.0) for t in range(a, b)) / (b - a)
        out.update({t: m for t in range(a, b) if t in es})
    return out


def epsilon(tab):
    """With a quiet core the copies fade and the boost lifts the noise: the energy added to
    each subband's before its gain is taken, solved from the boost."""
    for gg, n_env, interp in ((104, 1, 1), (112, 1, 1), (120, 1, 1), (104, 2, 1), (104, 1, 0)):
        h = F.Setup(interp=interp)
        data = F.plain(h, lambda i: flat(h, 16 if n_env == 1 else 8, 6, n_env), A.FRAMES)
        _, y = F.parts(6, data, A.FRAMES, gg=gg, same=True)
        ref = reference(16)
        refs = {t: ref for t in range(h.kx, h.k2)}
        qs = {t: 1.0 for t in refs}
        got, _ = read_factors(h, tab, y, refs, qs, (A.READ - 1, A.READ), n_env == 2)
        boost = sum(got.values()) / len(got)
        es = F.core_energy(h, gg, range(32) if n_env == 1 else range(16))
        if not interp:
            es = band_means(h, es)
        lo, hi = 2.0 ** -60, 2.0 ** -20
        for _ in range(200):
            mid = math.sqrt(lo * hi)
            b = rule(refs, qs, es, [h.kx, h.k2], 0, 9.0, mid)[h.kx]
            lo, hi = (mid, hi) if b < boost else (lo, mid)
        need(abs(math.log2(lo) / math.log2(EPSILON) - 1) < 1e-3, "the energy added")
        say("global gain %d, %d envelope(s), interpolation %d: noise lifted by %.5f; energy"
            " added 2^%.4f" % (gg, n_env, interp, boost, math.log2(lo)))


# -- Over time. --

def slot_levels(h, tab, y, slots, n, origin_of):
    """One level per slot, shared by every subband, over y[lo:n] (lo where every slot
    reaching it is counted); origin_of(l) the slot the index counts from."""
    cols = [F.signal({(t, l): tab[F.index(h, t, l, origin_of(l))] for t in range(h.kx, h.k2)},
                     n) for l in slots]
    return F.weights(cols, y, 64 * (slots[0] + 9), n)


def smoothed(levels, before):
    """The smoothing FIR over slot levels, `before` standing for the levels before the
    first."""
    return [sum(w * (levels[i - k] if i >= k else before) for k, w in enumerate(SMOOTHING))
            for i in range(len(levels))]


def smoothing(tab):
    """Noise levels slot by slot with smoothing on and envelopes alternating, from the
    stream's start."""
    h = F.Setup(smooth=0)
    va, vb = 10, 16
    data = F.plain(h, lambda i: F.payload(
        h, [[va] * (len(h.high) - 1), [vb] * (len(h.high) - 1)], 1,
        [[6] * (len(h.noise) - 1)] * 2), 4)
    _, y = F.parts(6, data, 4)
    slots = list(range(0, 96))
    w, fit = slot_levels(h, tab, y, slots, 64 * 96, lambda l: 0)
    la, lb = (math.sqrt(reference(v, 2) / 2) for v in (va, vb))
    plan = [la if l % 32 < 16 else lb for l in slots]
    want = {"the first level": smoothed(plan, la), "zeros": smoothed(plan, 0.0)}
    say("smoothing: noise levels per slot misfit %.2g; slots 0 to 15 from %.5f to %.5f of"
        " the first envelope's level" % (fit, min(w[:16]) / la, max(w[:16]) / la))
    for name, v in want.items():
        say("  against the gains' smoothing with %s as history: slots 0 to 31 within %.2g,"
            " 32 to 79 within %.2g" % (name, max(abs(a / b - 1) for a, b in zip(w[:32], v)),
                                       max(abs(a / b - 1) for a, b in zip(w[32:80], v[32:]))))


FIELDS = {"start": dict(start=7), "stop": dict(stop=9), "xover": dict(xover=1),
          "freq_scale": dict(fs=1), "alter_scale": dict(alter=0), "noise_bands": dict(nb=1),
          "limiter_bands": dict(lb=1), "limiter_gains": dict(lg=2), "interpol_freq": dict(interp=0),
          "smoothing_mode": dict(smooth=1), "none": {}}


def resets(tab):
    """A header at frame 3 changing one field: does the index start again, and the
    smoothing?"""
    base = dict(rate=6, start=8, stop=8, nb=0, xover=0, fs=2, alter=1, lb=0, lg=3, interp=1,
                smooth=0)
    a = F.Setup(**base)
    for name, change in FIELDS.items():
        b = F.Setup(**dict(base, **change))
        hs = [a, a, a, b, b, b]

        def data(i):
            h = hs[i]
            return (h.bits if i in (0, 3) else "0") + flat(h, 10 if i < 3 else 22, 6)
        _, y = F.parts(6, data, 6)
        n = 64 * 150
        found = {}
        def walk(t, l, again):
            if l < 96:
                return F.index(a, t, l)
            return F.index(b, t, l, 96) + (0 if again else a.width * 96)
        for how, again in (("goes on", False), ("starts again", True)):
            slots = list(range(80, 150))
            cols = [F.signal({(t, l): tab[walk(t, l, again) % 512]
                              for t in range(hs[l // 32].kx, hs[l // 32].k2)}, n)
                    for l in slots]
            w, fit = F.weights(cols, y, 64 * 89, n)
            found[how] = (fit, w[16:21])
        how = min(found, key=lambda k: found[k][0])
        fit, w = found[how]
        lb = math.sqrt(reference(22) / 2)
        say("  new header, %s changed: the index %s (misfit %.2g, the other %.2g); first"
            " levels after it %s" % (name, how, fit,
                                     max(v[0] for v in found.values()),
                                     " ".join("%.4f" % (v / lb) for v in w)))


# -- AudioToolbox, subband by subband. --

def audiotoolbox(tab):
    """Noise levels where the copies stop short of the range's end, with one limiter band and
    with limiter_bands 2, both decoders, against the rule with each decoder's limiter edges
    (aac-sbr-adjust.md)."""
    octaves = am_octaves()[1]  # limiter_bands 2
    for lb in (0, 2):
        h = F.Setup(3, 6, 14, lb=lb)
        values = [30] * (len(h.high) - 1)
        data = F.plain(h, lambda i: F.payload(h, [values], 1, [[6] * (len(h.noise) - 1)]),
                       A.FRAMES)
        refs = {t: reference(30) for t in range(h.kx, h.k2)}
        qs = {t: 1.0 for t in refs}
        es = F.core_energy(h, 140, range(32))
        for decoder in ("aac", "at"):
            y = F.parts(3, data, A.FRAMES, decoder, same=True)[1]
            got, fit = read_factors(h, tab, y, refs, qs, (A.READ - 1, A.READ))
            say("  %s, limiter_bands %d, range %d to %d, copies to %d: levels %s (misfit %.2g)"
                % (decoder, lb, h.kx, h.k2, h.copies[-1][1], " ".join(
                    "%d:%.4f" % (t, v) for t, v in sorted(got.items())), fit))
            for top in ((False, True) if lb else (False,)):
                edges = am.limiter_edges(h.low, h.copies, lb, octaves, top)
                want = rule(refs, qs, es, edges, None)
                err = max(abs(got[t] - want.get(t, 0.0)) for t in got)
                say("    limiter edges %s%s: within %.2g"
                    % (edges, " (range's end kept)" if top else "", err))


def am_octaves():
    t = open(os.path.join(HERE, "sbr_adjust.rs")).read()
    return [float(v) for v in re.findall(r"\d\.\d+", t.split("SBR_LIMITER_OCTAVES")[1]
                                         .split("];")[0])]


# -- What the script writes. --

def rust(tab):
    cells = ["[%s, %s]," % (am.f32(v.real), am.f32(v.imag)) for v in tab]
    rows = "\n".join("    " + " ".join(cells[i:i + 4]) for i in range(0, 512, 4))
    return "\n".join([
        "//! SBR's noise: the table it draws from and the constants that set its level.",
        "//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `sbr_floor_measure.py`,"
        " which",
        "//! wrote this file (`docs/observations/aac-sbr-noise.md`).", "",
        "/// Noise floor value q makes Q = 2^(this - q): the noise's share of a subband's energy"
        " is",
        "/// Q / (1 + Q).",
        "pub const SBR_NOISE_FLOOR_OFFSET: i32 = 6;", "",
        "/// Added to each subband's mean energy before its gain is taken, on the scale of the"
        " QMF",
        "/// banks (`sbr_qmf.rs`): 2^-37.",
        "pub const SBR_ENERGY_FLOOR: f32 = %s;" % am.f32(EPSILON), "",
        "/// The noise table, real and imaginary parts: subband t of the range k_x..k_2 at slot"
        " l reads",
        "/// entry (l (k_2 - k_x) + t - k_x) mod 512, l counted from the stream's start or the"
        " last",
        "/// header that changed the bands.",
        "#[rustfmt::skip]",
        "pub static SBR_NOISE: [[f32; 2]; 512] = [", rows, "];", ""])


def test_values(frame, envelope, band):
    return 8 + (3 * band + 5 * envelope + 7 * frame) % 9


def test_floors(frame, envelope, band):
    """The test stream's noise floors (crates/pieria-aac/src/sbr/adjust/tests.rs)."""
    return (2 * band + 5 * envelope + 3 * frame) % 11


def test_file():
    """ffmpeg's output for the first two frames of `sbr-qmf-core.aac`'s cores with SBR data as
    in sbr_adjust_measure.py's test stream, but noise bands 2 an octave and noise floors from
    0 to 10: the stream's start, where the noise table and the smoothing begin."""
    h = F.Setup(nb=2, lb=2, lg=0, interp=1, smooth=0)
    out = []
    for i in range(8):
        x = sp.core(1000 + i, rate_index=6, top=1024)
        envs = [[test_values(i, e, b) for b in range(len(h.high) - 1)] for e in (0, 1)]
        fl = [[test_floors(i, e, b) for b in range(len(h.noise) - 1)] for e in (0, 1)]
        sp.fill(x, (h.bits if i == 0 else "0") + F.payload(h, envs, 1, fl))
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), 6))
    y = sp.decode(b"".join(out), "aac")[0]
    path = os.path.join(HERE, "..", "..", "tests", "files", "sbr-noise-ffmpeg.f32")
    with open(path, "wb") as f:
        f.write(struct.pack("<%df" % 4096, *y[:2 * 2048]))
    say("test stream: noise edges %s; written" % h.noise)


def main():
    separation()
    tab = table()
    check_index(tab)
    floors(tab)
    limiter(tab)
    epsilon(tab)
    smoothing(tab)
    resets(tab)
    say("AudioToolbox against ffmpeg where copies stop short:")
    audiotoolbox(tab)
    with open(os.path.join(HERE, "sbr_floor.rs"), "w") as f:
        f.write(rust(tab))
    test_file()


if __name__ == "__main__":
    main()
