"""Measures SBR's sinusoids from two black-box decoders, ffmpeg's (`aac`) and Apple's
AudioToolbox (through `afconvert`): where a flagged band's sinusoid sits, how it turns from slot
to slot, how loud it is, and what it does to the copies, the noise and the limiter. Writes a
test stream's ffmpeg output (crates/pieria-aac/tests/files/sbr-sine-ffmpeg.f32).

    python3 sbr_sine_measure.py

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). Like the noise, a sinusoid doesn't
depend on the core, so sbr_floor.py's separation gives it with the noise; the noise table is
sbr_floor.rs's. Standard library only.
"""

import math
import os
import re
import struct
import sys

import sbr_adjust as A
import sbr_floor as F
import sbr_floor_measure as FM
import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
LOUD = [28, 48, 20, 36, 22, 40]   # low-resolution values far apart, in 1.5 dB steps


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


def load_table():
    t = open(os.path.join(HERE, "sbr_floor.rs")).read().split("SBR_NOISE: [[f32; 2]; 512]")[1]
    return [complex(float(a), float(b))
            for a, b in re.findall(r"\[(-?[\d.e-]+), (-?[\d.e-]+)\]", t)]


TABLE = load_table()


def turn(t, l):
    """The measured turn of a sinusoid in subband t at slot l: -(j (-1)^t)^l."""
    return -((1j * (-1) ** t) ** l)


def flags(h, bands):
    return "".join("1" if i in bands else "0" for i in range(len(h.high) - 1))


def sine_columns(t, slots, n, rotation):
    """The real and imaginary parts of a unit sinusoid in subband t over the slots, turning
    by `rotation` (j or -j) a slot from -1 at slot 0."""
    return [F.signal({(t, l): unit * -(rotation ** l) for l in slots}, n) for unit in (1, 1j)]


def place():
    """For flagged bands of several widths, the subband and turn that fit the output best."""
    h = F.Setup()
    nh, nq = len(h.high) - 1, len(h.noise) - 1
    frames = (A.READ - 1, A.READ)
    n = 64 * 32 * (frames[-1] + 1)
    slots = range(32 * frames[0] - 10, 32 * frames[-1] + 32)
    for b in (0, 4, 10, 11):
        lo, hi = h.high[b], h.high[b + 1]
        data = F.plain(h, lambda i: F.payload(h, [[30] * nh], 1, [[6] * nq],
                                              flags(h, {b})), A.FRAMES)
        for decoder in ("aac", "at"):
            y = F.parts(6, data, A.FRAMES, decoder, same=True)[1]
            fits = []
            for t in range(lo, hi):
                noise = FM.columns(h, TABLE, [([u], slots) for u in range(h.kx, h.k2)
                                              if u != t], n)
                for rotation in (1j, -1j):
                    w, fit = F.weights(noise + sine_columns(t, slots, n, rotation), y,
                                       64 * 32 * frames[0], n)
                    fits.append((fit, t, rotation, complex(w[-2], w[-1])))
            fits.sort(key=lambda f: f[0])
            fit, t, rotation, amp = fits[0]
            say("  %s, band %d to %d: sinusoid in subband %d turning by %s a slot, misfit %.2g"
                " (next best %.2g); phase at slot 0 %.4f"
                % (decoder, lo, hi, t, "+j" if rotation == 1j else "-j", fit, fits[1][0],
                   math.atan2(amp.imag, amp.real)))
            FM.need(t == (lo + hi) // 2 and rotation == 1j * (-1) ** t, "the sinusoid's place")


def model(h, bands, values, floors_, sines, es, lim, tonal_bands, held=False):
    """Per subband (noise level over sqrt(R Q / (1 + Q)), sinusoid level) for one envelope of
    `values` across `bands` and one noise envelope, one limiter band, with sinusoids in the
    high-resolution bands `sines`: the noise rule of aac-sbr-noise.md, the copies giving way
    in each of `tonal_bands` holding a sinusoid, and the sinusoid `held` by the limiter or
    not."""
    ts = range(h.kx, h.k2)
    refs = {t: FM.reference(values[F.band_of(bands, t)]) for t in ts}
    qs = {t: F.ratio(floors_[F.band_of(h.noise, t)]) for t in ts}
    mids = {(h.high[b] + h.high[b + 1]) // 2 for b in sines}
    tonal = {t for t in ts
             if any(F.band_of(tonal_bands, m) == F.band_of(tonal_bands, t) for m in mids)}
    sr = sum(refs.values())
    top = lim * math.sqrt(sr / sum(es.values())) if lim else float("inf")
    made, level = 0.0, {}
    for t in ts:
        q = qs[t]
        gu = math.sqrt(refs[t] * (q if t in tonal else 1.0)
                       / ((es.get(t, 0.0) + FM.EPSILON) * (1 + q)))
        g = min(gu, top)
        share = g / gu
        sine = math.sqrt(refs[t] / (1 + q)) * (share if held else 1.0) if t in mids else 0.0
        noise = 0.0 if t in mids else share
        made += es.get(t, 0.0) * g * g + sine ** 2 + refs[t] * q / (1 + q) * noise ** 2
        level[t] = (noise, sine)
    boost = min(math.sqrt(sr / made), 10 ** 0.2)
    return {t: (v[0] * boost, v[1] * boost) for t, v in level.items()}, refs, qs


def read(h, y, mids, frames=(A.READ - 1, A.READ)):
    """Each other subband's noise level and each sinusoid's level, read from a repeating
    stream."""
    n = 64 * 32 * (frames[-1] + 1)
    slots = range(32 * frames[0] - 10, 32 * frames[-1] + 32)
    ts = [t for t in range(h.kx, h.k2) if t not in mids]
    cols = FM.columns(h, TABLE, [([t], slots) for t in ts], n)
    for t in mids:
        cols.append(F.signal({(t, l): turn(t, l) for l in slots}, n))
    w, fit = F.weights(cols, y, 64 * 32 * frames[0], n)
    return dict(zip(ts, w)), dict(zip(mids, w[len(ts):])), fit


def compare(h, values, floors_, sines, lim, decoder="aac", freq_res=0):
    """Reads one header's noise and sinusoids, with one envelope of `values` across the
    low- or high-resolution bands, and fits each variant of the rule: {(variant): largest
    relative error}, and the reading's misfit."""
    bands = h.high if freq_res else h.low
    data = F.plain(h, lambda i: F.payload(h, [values], freq_res, [floors_], flags(h, sines)),
                   A.FRAMES)
    y = F.parts(h.rate, data, A.FRAMES, decoder, same=True)[1]
    mids = sorted({(h.high[b] + h.high[b + 1]) // 2 for b in sines})
    noise, sine, fit = read(h, y, mids)
    es = F.core_energy(h, 140, range(32))
    out = {}
    for name, tonal in (("envelope", bands), ("high-resolution", h.high)):
        for held in (False, True):
            want, refs, qs = model(h, bands, values, floors_, sines, es, lim, tonal, held)
            err = [abs(noise[t] / math.sqrt(refs[t] * qs[t] / (1 + qs[t])) / want[t][0] - 1)
                   for t in noise]
            err += [abs(sine[t] / want[t][1] - 1) for t in sine]
            out[(name, held)] = max(err)
    return out, fit


def levels():
    """A sinusoid's level and what it does to the noise, for several floors and both
    decoders, envelopes across the high-resolution bands, no limit."""
    h = F.Setup()
    for q in (0, 6, 12):
        for decoder in ("aac", "at"):
            fits, misfit = compare(h, [30] * (len(h.high) - 1), [q] * (len(h.noise) - 1),
                                   {4, 11}, None, decoder, 1)
            say("  floor %d, %s: sinusoids in bands 4 and 11, noise and sinusoid levels within"
                " %.2g of the rule (read with misfit %.2g)"
                % (q, decoder, fits[("envelope", False)], misfit))
            FM.need(fits[("envelope", False)] < 1e-4, "the sinusoid's level")
    for q in (0, 6, 12):
        def data(rise):
            return F.plain(h, lambda i: F.payload(h, [[30 + rise] * (len(h.high) - 1)], 1,
                                                  [[q] * (len(h.noise) - 1)], flags(h, {4})),
                           A.FRAMES)
        ya = F.parts(6, data(0), A.FRAMES, same=True)[0]
        yb = F.parts(6, data(A.STEPS), A.FRAMES, same=True)[0]
        start = 2048 * A.READ
        hf = [(b - a) / (A.SCALE - 1) for a, b in zip(ya[start:start + 2048],
                                                      yb[start:start + 2048])]
        keys = sorted(h.source)
        g, fit = A.fit([A.basis(h, t, range(32)) for t in keys], hf)
        Q = F.ratio(q)
        r = {t: abs(v) ** 2 * A.energy(h, t, range(32)) * (1 + Q) / FM.reference(30)
             for t, v in zip(keys, g)}
        say("  floor %d: copies' |G|^2 E (1 + Q) / reference in the flagged band 20 to 22: %s,"
            " elsewhere %.5f to %.5f; Q = %.5f (misfit %.2g)"
            % (q, " ".join("%.5f" % r[t] for t in (20, 21)),
               min(v for t, v in r.items() if t not in (20, 21)),
               max(v for t, v in r.items() if t not in (20, 21)), Q, fit))


def limiter():
    """Sinusoids under the limiter (limit -3 dB, envelopes across the low-resolution bands):
    is the sinusoid held, and which band's copies give way to it?"""
    h = F.Setup(lg=0)
    nq = len(h.noise) - 1
    for sines, q in (({2}, 0), ({3}, 0), ({3}, 3), ({4}, 0), ({11}, 6)):
        for decoder in ("aac", "at"):
            fits, misfit = compare(h, LOUD, [q] * nq, sines, FM.am.A_LIMITS[0], decoder)
            say("  %s, sinusoid in band %d, floor %d (read with misfit %.2g): %s"
                % (decoder, min(sines), q, misfit, "; ".join(
                    "%s band, sinusoid %s: within %.2g" % (k[0], "held" if k[1] else "not held",
                                                           v) for k, v in fits.items())))


def timing():
    """Smoothing on, envelopes alternating, a sinusoid in frame 2 only: the output against
    the rule slot by slot, and against variants."""
    h = F.Setup(smooth=0)
    nh, nq = len(h.high) - 1, len(h.noise) - 1
    b, (va, vb) = 4, (10, 16)
    mid = (h.high[b] + h.high[b + 1]) // 2
    data = F.plain(h, lambda i: F.payload(h, [[va] * nh, [vb] * nh], 1, [[6] * nq] * 2,
                                          flags(h, {b}) if i == 2 else None), 5)
    y = F.parts(6, data, 5)[1]
    lv = [math.sqrt(FM.reference(va if l % 32 < 16 else vb, 2) / 2) for l in range(160)]
    smooth = FM.smoothed(lv, lv[0])
    on = [64 <= l < 96 for l in range(160)]
    variants = {
        "the rule": (smooth, lambda l: lv[l]),
        "the sinusoid smoothed": (smooth, lambda l: smooth[l]),
        "the noise starting from zero after it": (
            FM.smoothed([0.0 if on[l] else v for l, v in enumerate(lv)], lv[0]),
            lambda l: lv[l])}
    n = 64 * 128
    for name, (noise, sine) in variants.items():
        values = {}
        for l in range(128):
            for t in range(h.kx, h.k2):
                if t == mid and on[l]:
                    values[(t, l)] = sine(l) * turn(t, l)
                else:
                    values[(t, l)] = noise[l] * TABLE[F.index(h, t, l)]
        # From frame 1: frame 0's first slots are lifted a little by the energy floor
        # (aac-sbr-noise.md, "Smoothing").
        say("  sinusoid in frame 2 only, smoothing on: %s fits frames 1 to 3 within %.2g"
            % (name, FM.misfit(F.signal(values, n), y, 2048, n)))


def test_values(frame, band):
    return 30 + (5 * band + 3 * frame) % 13


def test_flags(frame, band):
    """The test stream's sinusoid flags (crates/pieria-aac/src/sbr/adjust/tests.rs)."""
    return (band + frame) % 4 == 0


def test_file():
    """ffmpeg's output for frames 4 and 5 of `sbr-qmf-core.aac`'s cores with SBR data: one
    envelope a frame across the low-resolution bands, noise bands 2 an octave, noise floors
    from 0 to 10, sinusoids moving from band to band, limiter bands 2 an octave, gains held to
    -3 dB, smoothing on."""
    h = F.Setup(nb=2, lb=2, lg=0, interp=1, smooth=0)
    nl, nh, nq = len(h.low) - 1, len(h.high) - 1, len(h.noise) - 1
    out = []
    for i in range(8):
        x = sp.core(1000 + i, rate_index=6, top=1024)
        env = [test_values(i, b) for b in range(nl)]
        fl = [FM.test_floors(i, 0, b) for b in range(nq)]
        sines = {b for b in range(nh) if test_flags(i, b)}
        sp.fill(x, (h.bits if i == 0 else "0") + F.payload(h, [env], 0, [fl], flags(h, sines)))
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), 6))
    y = sp.decode(b"".join(out), "aac")[0]
    path = os.path.join(HERE, "..", "..", "tests", "files", "sbr-sine-ffmpeg.f32")
    with open(path, "wb") as f:
        f.write(struct.pack("<%df" % 4096, *y[4 * 2048: 6 * 2048]))
    say("test stream written")


def main():
    say("where the sinusoid sits:")
    place()
    say("how loud:")
    levels()
    say("under the limiter:")
    limiter()
    say("over time:")
    timing()
    test_file()


if __name__ == "__main__":
    main()
