"""Measures SBR's inverse filtering from ffmpeg's output (docs/observations/aac-sbr-invf.md),
writes the chirp factors' constants to sbr_invf.rs, and writes the test streams of inverse
filtering with ffmpeg's output for them.

    python3 sbr_invf_measure.py

Inverse filtering whitens each copy's source subband before the copy: x(l) + c1 x(l - 1) +
c2 x(l - 2). The core here is the same lines in every frame (sbr_adjust.py), so from the third
frame on each source subband repeats every frame. The copies alone come from four decodes: the
stream and its twin with every core line negated cancel the noise (sbr_floor.py), and two
envelope levels 10 steps of 1.5 dB apart cancel the low band (sbr_adjust.py). In each frame,
the output samples that only that frame's slots reach are least squares of the synthesis bank's
taps carrying each target's source at lags 0, 1 and 2, with a complex weight each: the copy's
gain g, g c1 and g c2. A two-tap prediction worked out from the source's slots gives a0 and
a1, and c1 / a0 is each frame's chirp factor b, which c2 / a1 checks as b squared. Each noise
band steps through its own sequence of modes, so every mode follows every other; the targets
of a mode, the weights of the step from one frame's factor to the next, and the floor below
which a factor drops to 0 are read from the factors frame by frame.

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it takes about
a minute.
"""

import array
import cmath
import os
import random

import sbr_adjust as A
import sbr_decode_measure as dm
import sbr_floor as N
import sbr_patch
import sbr_probe as sp
from probe import Bits, adts, ics_long, ics_short, section
from syntax import BANDS

HERE = os.path.dirname(os.path.abspath(__file__))
# Each noise band's mode, frame by frame: every mode follows every other from the fourth frame
# on, each holds long enough to settle, and band 0's factor falls below the floor twice.
MODES = ["3333333000100000", "1111112222023331", "2222221333111032", "0011130131002103"]
FRAMES = len(MODES[0])
FIRST = 2      # the first frame whose slots repeat
LEVEL = 28     # the envelope value, in 1.5 dB steps
WINDOW = (-2, 38)  # the slots the prediction runs over, from the frame's first
CODE = N.CODE


def say(*parts):
    print(*parts, flush=True)


def payload(h, modes, rise):
    """One envelope across frequency at LEVEL + rise, noise floors of 30, and `modes`."""
    bands = len(h.high) - 1
    nq = len(h.noise) - 1
    env = A.envelope_bits([LEVEL + rise] * bands, 0)
    noise = format(30, "05b") + CODE[("noise", 1, "f")][0] * (nq - 1)
    invf = "".join(format(m, "02b") for m in modes)
    return sp.single(sp.fixfix(1, 1), "00", invf, env, noise)


def copies(h, modes, rise):
    """The low band and copies, noise cancelled, of a stream whose frame i takes modes[i]."""
    data = lambda i: (h.bits if i == 0 else "0") + payload(h, modes[i], rise)
    return N.parts(h.rate, data, len(modes), same=True)[0]


def high_band(h, modes):
    """The copies alone, scaled as at LEVEL."""
    a, b = copies(h, modes, 0), copies(h, modes, 10)
    return [(q - p) / (A.SCALE - 1) for p, q in zip(a, b)]


def core_slots(h, frames):
    """The core's subbands at every slot of `frames` frames."""
    x = sp.decode(N.stream(h.rate, None, frames, same=True), "aac", channels=1)[0]
    return sbr_patch.analysis(x, range(32 * frames))


def predictor(seq):
    """(a0, a1) minimising the sum of |x(n) + a0 x(n - 1) + a1 x(n - 2)|^2 over seq."""
    p = {}
    for i in range(3):
        for j in range(3):
            p[i, j] = sum(seq[n - i] * seq[n - j].conjugate() for n in range(2, len(seq)))
    det = p[1, 1] * p[2, 2] - p[1, 2] * p[2, 1]
    a1 = (p[0, 1] * p[1, 2] - p[0, 2] * p[1, 1]) / det
    a0 = -(p[0, 1] + a1 * p[2, 1]) / p[1, 1]
    return a0, a1


def basis(h, xs, f):
    """For frame f, the real columns (Re and -Im of each target's source at lag 0, 1, 2 through
    the synthesis bank) over the output samples only frame f's slots reach."""
    lo, hi = 64 * (32 * f + 9), 64 * (32 * f + 32)
    cols, keys = [], []
    for t in sorted(h.source):
        k = N.taps(t)
        for d in range(3):
            out = [0j] * (hi - lo)
            for l in range(32 * f, 32 * f + 32):
                v = xs[l - d][h.source[t]]
                base = 64 * l - lo
                for m in range(max(0, -base), min(640, hi - lo - base)):
                    out[base + m] += v * k[m]
            cols += [[c.real for c in out], [-c.imag for c in out]]
            keys.append((t, d))
    return cols, keys, (lo, hi)


def cholesky(gram):
    n = len(gram)
    low = [[0.0] * n for _ in range(n)]
    for i in range(n):
        for j in range(i + 1):
            s = gram[i][j] - sum(low[i][k] * low[j][k] for k in range(j))
            low[i][j] = s ** 0.5 if i == j else s / low[j][j]
    return low


def chol_solve(low, b):
    n = len(b)
    y = [0.0] * n
    for i in range(n):
        y[i] = (b[i] - sum(low[i][k] * y[k] for k in range(i))) / low[i][i]
    x = [0.0] * n
    for i in range(n - 1, -1, -1):
        x[i] = (y[i] - sum(low[k][i] * x[k] for k in range(i + 1, n))) / low[i][i]
    return x


def taps(h, modes):
    """Each target's c1 and c2 in each frame from FIRST on, {(t, f): (c1, c2)}; the core's
    slots; and the largest misfit of a frame's fit against the copies' peak."""
    y = high_band(h, modes)
    xs = core_slots(h, FRAMES + 1)
    cols, keys, (lo, hi) = basis(h, xs, FIRST)
    gram = [[sum(a * b for a, b in zip(ci, cj)) for cj in cols] for ci in cols]
    low = cholesky(gram)
    peak = max(abs(v) for v in y)
    out, misfit = {}, 0.0
    period = 64 * 32
    for f in range(FIRST, FRAMES):
        # The core repeats, so frame f's columns are frame FIRST's moved on.
        shift = (f - FIRST) * period
        ys = y[lo + shift:hi + shift]
        w = chol_solve(low, [sum(a * b for a, b in zip(c, ys)) for c in cols])
        model = [sum(wi * c[k] for wi, c in zip(w, cols)) for k in range(hi - lo)]
        misfit = max(misfit, max(abs(a - b) for a, b in zip(model, ys)) / peak)
        g = {key: complex(w[2 * i], w[2 * i + 1]) for i, key in enumerate(keys)}
        for t in sorted(h.source):
            out[t, f] = (g[t, 1] / g[t, 0], g[t, 2] / g[t, 0])
    return out, xs, misfit


def factors(h, fitted, xs, window=WINDOW):
    """Each target's chirp factor in each frame, {(t, f): (from c1, from c2)}, with the
    prediction worked out over `window`'s slots."""
    out = {}
    for (t, f), (c1, c2) in fitted.items():
        s = h.source[t]
        a0, a1 = predictor([xs[32 * f + n][s] for n in range(*window)])
        out[t, f] = (c1 / a0, cmath.sqrt(c2 / a1))
    return out


def windows(h, fitted, xs):
    """How far apart the targets of one band put a frame's factor (or its imaginary part
    from 0), for the prediction over each window near WINDOW: the two closest."""
    got = []
    for start in range(WINDOW[0] - 4, WINDOW[0] + 5):
        for end in range(WINDOW[1] - 4, WINDOW[1] + 5):
            measured = factors(h, fitted, xs, (start, end))
            _, spread = band_factors(h, measured)
            off = max(abs(b1.imag) for b1, _ in measured.values())
            got.append((max(spread, off), start, end))
    return sorted(got)[:2]


def band_factors(h, measured):
    """Each noise band's factor per frame (mean over its targets), and the largest spread
    between targets, imaginary parts and the c2 check."""
    nq = len(h.noise) - 1
    out = [[None] * FRAMES for _ in range(nq)]
    spread = 0.0
    for q in range(nq):
        for f in range(FIRST, FRAMES):
            vals = [measured[t, f] for t in h.source if N.band_of(h.noise, t) == q]
            mean = sum(v[0].real for v in vals) / len(vals)
            for b1, b2 in vals:
                spread = max(spread, abs(b1 - mean), abs(b2.real - mean) if mean > 1e-3 else 0)
            out[q][f] = mean
    return out, spread


def weights(bf):
    """The share of the way a factor moves to its target in one frame, rising and falling:
    over three frames of one band in one mode, (b2 - b1) / (b1 - b0) = 1 - w. Each from the
    widest such steps."""
    found = {}
    for q, modes in enumerate(MODES):
        for f in range(FIRST + 2, FRAMES):
            if len(set(modes[f - 2:f + 1])) != 1:
                continue
            b0, b1, b2 = bf[q][f - 2], bf[q][f - 1], bf[q][f]
            if min(b0, b1, b2) < 1e-3 or abs(b1 - b0) < 1e-2:
                continue
            way = "rising" if b1 > b0 else "falling"
            w = 1 - (b2 - b1) / (b1 - b0)
            if way not in found or abs(b1 - b0) > found[way][1]:
                found[way] = (w, abs(b1 - b0), q, f)
    return found


def targets(bf, rising, falling):
    """Each (mode, last mode)'s target from every frame whose factor didn't drop to 0, with
    the weight its direction takes; and the frames where the factor dropped to 0, with what
    it would have been."""
    got, dropped = {}, []
    for q, modes in enumerate(MODES):
        for f in range(FIRST + 1, FRAMES):
            m, p = int(modes[f]), int(modes[f - 1])
            b0, b1 = bf[q][f - 1], bf[q][f]
            if abs(b1) < 1e-5:
                dropped.append((q, f, m, p, b0))
                continue
            up = (b1 - (1 - rising) * b0) / rising
            down = (b1 - (1 - falling) * b0) / falling
            ok = [t for t, valid in ((up, up >= b0), (down, down < b0)) if valid]
            if len(ok) != 1:
                raise SystemExit("band %d frame %d: direction unclear" % (q, f))
            got.setdefault((m, p), []).append(ok[0])
    return got, dropped


def reachable(table, rising, falling, floor, depth=10):
    """Every factor a stream can reach in `depth` frames from 0, before the floor drops it."""
    states, seen = {(0.0, 0)}, set()
    for _ in range(depth):
        nxt = set()
        for b, p in states:
            for m in range(4):
                t = table[m][p]
                v = (falling if t < b else rising) * t + (1 - (falling if t < b else rising)) * b
                seen.add(v)
                nxt.add((round(0.0 if v < floor else v, 9), m))
        states = nxt
    return seen


def write_table(table, rising, falling, floor, gap):
    rows = "".join("\n    [" + ", ".join("%.4f" % v for v in row) + "]," for row in table)
    text = """//! SBR's inverse filtering: the constants of its chirp factors. Measured from ffmpeg's decoder
//! by `sbr_invf_measure.py`, which wrote this file (`docs/observations/aac-sbr-invf.md`).

/// The chirp factor a noise band heads for, by its inverse filtering mode (row) and the mode
/// its last frame read (column).
pub const SBR_CHIRP_TARGETS: [[f32; 4]; 4] = [%s
];

/// The share of the way to a lower target a chirp factor moves in one frame.
pub const SBR_CHIRP_FALLING: f32 = %.5f;

/// The share of the way to a target at or above it a chirp factor moves in one frame.
pub const SBR_CHIRP_RISING: f32 = %.5f;

/// A chirp factor below this becomes 0. No factor a stream can reach lies between %.7f
/// and %.7f, so any floor between them gives the same output; this is their midpoint.
pub const SBR_CHIRP_FLOOR: f32 = %.4f;
""" % (rows, falling, rising, gap[0], gap[1], floor)
    with open(os.path.join(HERE, "sbr_invf.rs"), "w") as f:
        f.write(text)


def chirps():
    """Measures the chirp factors and writes sbr_invf.rs."""
    h = N.Setup(rate=6, start=8, stop=8, nb=3)
    modes = [[int(s[f]) for s in MODES] for f in range(FRAMES)]
    fitted, xs, misfit = taps(h, modes)
    bf, spread = band_factors(h, factors(h, fitted, xs))
    say("copies fitted within %.1e of their peak; targets of a band agree within %.1e"
        % (misfit, spread))
    (best, a, b), (second, c, d) = windows(h, fitted, xs)
    say("prediction over slots %d to %d: targets agree within %.1e; next best %d to %d: %.1e"
        % (a, b, best, c, d, second))
    if (a, b) != WINDOW:
        raise SystemExit("the prediction's slots aren't the ones expected")
    for q, row in enumerate(bf):
        say("band %d modes %s factors %s" % (q, MODES[q], " ".join(
            "%.7f" % v for v in row[FIRST:])))
    found = weights(bf)
    for way, (w, step, q, f) in sorted(found.items()):
        say("%s: %.7f of the way (band %d, frames %d to %d, steps of %.4f)"
            % (way, w, q, f - 2, f, step))
    rising, falling = round(found["rising"][0], 5), round(found["falling"][0], 5)
    got, dropped = targets(bf, rising, falling)
    table = [[None] * 4 for _ in range(4)]
    for (m, p), vals in sorted(got.items()):
        table[m][p] = round(sum(vals) / len(vals), 4) + 0.0  # no negative zero
        say("mode %d after %d: target %.7f (%d frames, spread %.1e)"
            % (m, p, sum(vals) / len(vals), len(vals), max(vals) - min(vals)))
    for m, p in ((m, p) for m in range(4) for p in range(4) if table[m][p] is None):
        # A target only ever seen through a factor that dropped to 0.
        before = [b0 for _, _, mm, pp, b0 in dropped if (mm, pp) == (m, p)]
        table[m][p] = 0.0
        say("mode %d after %d: seen only dropping to 0, from %s" % (m, p, before))
    low = []
    for q, f, m, p, b0 in dropped:
        t = table[m][p]
        w = falling if t < b0 else rising
        low.append(w * t + (1 - w) * b0)
    kept = [v for row in bf for v in row[FIRST:] if v > 1e-5]
    gap = (max(low), min(kept))
    floor = round((gap[0] + gap[1]) / 2, 4)
    reach = reachable(table, rising, falling, floor)
    below = max(v for v in reach if v < floor)
    above = min(v for v in reach if v >= floor)
    say("dropped to 0: %s; smallest kept %.7f; reachable: none from %.7f to %.7f"
        % (" ".join("%.7f" % v for v in sorted(low)), gap[1], below, above))
    if below > gap[0] + 1e-6 or above < gap[1] - 1e-6:
        raise SystemExit("a reachable factor lies between the dropped and the kept")
    write_table(table, rising, falling, floor, (below, above))
    say("wrote sbr_invf.rs")


# -- The test streams, decoded whole by the decoder's tests. --

def modes(c, values):
    """Channel c's fields with these inverse filtering modes."""
    c["invf"] = "".join(format(m, "02b") for m in values)
    return c


def floors(h, n, a=8, b=14):
    return [[a] * h.nq, [b] * h.nq][: 1 if n == 1 else 2]


def mode_frames():
    """One channel whose four noise bands step through MODES' sequences (every mode after
    every other, and factors dropping to 0), over grids of every class, frames reaching
    past 32 and gaps, with sinusoids."""
    h = dm.Header(nb=3)
    grids = [dm.grid(0, 1), dm.grid(1, 2, vb1=1, s1=[1], ptr=0),
             dm.grid(3, 3, vb0=1, vb1=3, s0=[0], s1=[1], ptr=2), dm.grid(2, 2, vb0=3, s0=[2]),
             dm.grid(0, 2), dm.grid(1, 3, vb1=2, s1=[0, 1], ptr=1), dm.grid(0, 4),
             dm.grid(2, 3, vb0=1, s0=[1, 0], ptr=3)]
    sines = [1 if b in (2, 9) else 0 for b in range(h.nh)]
    out = []
    for f in range(FRAMES):
        g = grids[f % len(grids)]
        n = dm.envelopes_of(g)
        c = dm.channel(h, g, dm.values(h, n, f), floors(h, n, 6 + f % 5),
                       sines=sines if f % 3 == 1 else None)
        out.append(dm.mono(modes(c, [int(s[f]) for s in MODES]), h.bits if f == 0 else None))
    return out


def change_frames():
    """One channel through header changes: fewer noise bands and back (the bands left out
    keep their factors and modes), a frame refused for its levels (its modes count) and one
    refused for its grid (its modes don't), a header moving the range's start up, and a
    frame without SBR data (nothing starts again)."""
    four, one, up = dm.Header(nb=3), dm.Header(nb=1), dm.Header(nb=3, start=9)

    def frame(h, values, g=None, hdr=False, env=None):
        g = g or dm.grid(0, 2)
        n = dm.envelopes_of(g)
        c = dm.channel(h, g, env or dm.values(h, n, len(values)), floors(h, n))
        return dm.mono(modes(c, values), h.bits if hdr else None)

    low = [[30] * one.nh, [0] + [-1] * (one.nh - 1)]
    pointer = dm.grid(1, 4, vb1=1, s1=[0, 0, 0], ptr=6)
    return [
        frame(four, [3, 1, 2, 0], hdr=True),
        frame(four, [3, 1, 2, 1], dm.grid(1, 2, vb1=1, s1=[1])),
        frame(one, [0], hdr=True),
        frame(one, [1]),
        frame(one, [0], env=low),
        frame(one, [1], hdr=True),
        frame(four, [1, 0, 0, 2], hdr=True),
        frame(four, [0, 0, 3, 3], pointer),
        frame(four, [0, 1, 3, 0], hdr=True),
        frame(up, [3, 3, 1, 0], hdr=True),
        None,
        frame(up, [1, 2, 1, 3], hdr=True),
        frame(up, [1, 2, 0, 3]),
    ]


def pair_frames():
    """A pair, coded apart (each channel its own modes) and coupled (one set for both), with
    a coupled frame refused for its levels (its modes count for both)."""
    h = dm.Header(nb=2, lb=1)
    sines = [1 if b in (4, 11) else 0 for b in range(h.nh)]

    def apart(f, m0, m1, hdr=False):
        cs = []
        for side, (g, m) in enumerate(((dm.grid(1, 2, vb1=1, s1=[0], ptr=1), m0),
                                       (dm.grid(0, 2), m1))):
            c = dm.channel(h, g, dm.values(h, 2, f + 5 * side), floors(h, 2, 7 + side),
                           sines=sines if side else None)
            cs.append(modes(c, m))
        return dm.pair(cs[0], cs[1], h.bits if hdr else None)

    def coupled(f, m, hdr=False, bad=False):
        g = dm.grid(3, 2, vb0=1, vb1=1, s0=[1], ptr=0)
        env = dm.values(h, 2, f)
        if bad:
            env[1] = [0] + [-1] * (h.nh - 1)
        c0 = modes(dm.channel(h, g, env, floors(h, 2, 5, 9), sines=sines), m)
        balances = [[6 + (b % 5) - 2 for b in range(h.nh)] for _ in range(2)]
        noise = [[3 + (b + f) % 7 for b in range(h.nq)] for _ in range(2)]
        return dm.coupled(c0, balances, noise, hdr=h.bits if hdr else None)

    return [apart(0, [3, 0, 2], [1, 2, 3], hdr=True), apart(1, [3, 1, 2], [0, 2, 1]),
            coupled(2, [2, 1, 0]), coupled(3, [0, 1, 3]), apart(4, [1, 3, 3], [2, 0, 3]),
            coupled(5, [0, 1, 1], bad=True), coupled(6, [1, 0, 2], hdr=True),
            apart(7, [2, 2, 0], [0, 3, 1])]


def cut(payload):
    """`payload`'s bits as far as the fill element can end on a whole byte (the extension
    type's 4 bits come first), or None."""
    return payload if (4 + len(payload)) % 8 == 0 else None


# Grids of many lengths, to find frames whose data ends on a whole byte where wanted.
GRIDS = [dm.grid(0, 1), dm.grid(0, 2), dm.grid(0, 4), dm.grid(1, 1, vb1=1), dm.grid(2, 1, vb0=1),
         dm.grid(3, 1, vb0=1, vb1=1), dm.grid(1, 2, vb1=1, s1=[1]), dm.grid(2, 2, vb0=1, s0=[0]),
         dm.grid(3, 2, vb0=1, vb1=1, s0=[0]), dm.grid(1, 3, vb1=1, s1=[0, 1], ptr=1),
         dm.grid(2, 3, vb0=1, s0=[0, 0]), dm.grid(3, 3, vb0=1, vb1=1, s0=[0], s1=[0]),
         dm.grid(1, 4, vb1=1, s1=[0, 0, 0]), dm.grid(3, 4, vb0=1, vb1=1, s0=[0], s1=[0, 0])]


def front(c):
    """A channel's grid, delta directions and modes."""
    return c["grid"] + c["dt"] + c["invf"]


def short_frames():
    """Fill elements that end early: one channel's inside its modes and inside its grid, a
    pair's coded apart and coupled right after the last mode. ffmpeg reads on past them."""
    h = dm.Header(nb=2)

    def one(values, g=None, hdr=False):
        g = g or dm.grid(0, 2)
        n = dm.envelopes_of(g)
        return modes(dm.channel(h, g, dm.values(h, n, 1), floors(h, n)), values), (
            h.bits if hdr else None)

    def mono(values, hdr=False):
        return dm.mono(*one(values, hdr=hdr))

    def ended(where):
        for g in GRIDS:
            c, _ = one([0, 0, 0], g)
            whole = "00" + front(c)
            got = cut(whole[:2 + len(g) - 1] if where == "grid" else whole[:-4])
            if got:
                return got
        raise SystemExit("no grid ends the data on a whole byte")

    return [mono([2, 2, 2], True), mono([2, 2, 2]), mono([2, 2, 2]), ended("modes"),
            mono([1, 1, 1], True), mono([0, 0, 0]), mono([2, 2, 2]), ended("grid"),
            mono([1, 1, 1], True), mono([2, 2, 2])]


def short_pair_frames():
    """A pair whose fill elements end right after the last mode, coded apart and coupled."""
    h = dm.Header(nb=2)

    def chan(values, g=None, f=0):
        g = g or dm.grid(0, 2)
        n = dm.envelopes_of(g)
        return modes(dm.channel(h, g, dm.values(h, n, f), floors(h, n)), values)

    def apart(m0, m1, hdr=False):
        return dm.pair(chan(m0), chan(m1, f=3), h.bits if hdr else None)

    def coupled(m, hdr=False, g=None):
        c0 = chan(m, g)
        n = c0["n"]
        noise = [[3] * h.nq for _ in range(1 if n == 1 else 2)]
        return dm.coupled(c0, [[6] * h.nh] * n, noise, hdr=h.bits if hdr else None)

    def ended(kind):
        for g0 in GRIDS:
            for g1 in GRIDS:
                c0, c1 = chan([0, 0, 0], g0), chan([0, 0, 0], g1)
                if kind == "apart":
                    data = "000" + c0["grid"] + c1["grid"] + c0["dt"] + c1["dt"] + c0["invf"] + \
                        c1["invf"]
                else:
                    n = c0["n"]
                    data = "001" + c0["grid"] + c0["dt"] + "0" * (n + (1 if n == 1 else 2)) + \
                        c0["invf"]
                if cut(data):
                    return data
        raise SystemExit("no grid ends the data on a whole byte")

    return [apart([2, 2, 2], [2, 2, 2], True), apart([2, 2, 2], [2, 2, 2]),
            coupled([2, 2, 2]), ended("apart"), apart([1, 1, 1], [1, 1, 1], True),
            coupled([1, 0, 1]), coupled([2, 2, 2]), ended("coupled"), coupled([1, 1, 1], True),
            apart([0, 1, 2], [2, 1, 0])]


def long_core(seed, gg=140, seq=0, lines=True):
    """A long-window core frame: lines of 1 or -1 at global gain gg, or none."""
    edges = BANDS["LONG"][dm.RATE]
    top = max(i for i, e in enumerate(edges) if e <= 1024) if lines else 0
    rng = random.Random(seed)
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, top, seq)
    if top:
        section(x, 1, top)
        for _ in range(top):
            x.raw(sp.SF_ZERO)
    x.raw("000")
    for _ in range(edges[top] // 4 if top else 0):
        x.raw(sp.BOOK1[tuple(rng.choice((-1, 1)) for _ in range(4))])
    return x


def short_core(seed, window, gg=140):
    """Eight short windows, all silent but `window`, whose lines are 1 or -1."""
    edges = BANDS["SHORT"][dm.RATE]
    top = max(i for i, e in enumerate(edges) if e <= 128)
    rng = random.Random(seed)
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_short(x, gg, top, 0)
    for w in range(8):
        section(x, 1 if w == window else 0, top, True)
    for _ in range(top):
        x.raw(sp.SF_ZERO)
    x.raw("000")
    for _ in range(edges[top] // 4):
        x.raw(sp.BOOK1[tuple(rng.choice((-1, 1)) for _ in range(4))])
    return x


def onset_frames(onsets=((116, 7), (114, 11))):
    """For each (gain, seed) of `onsets`: a core quiet at that global gain for two frames, then
    silent but for its fourth short window, drawn from the seed, then loud again. The source
    subbands start in the onset frame's last slots, and predictions over those slots come out
    large, some just below 4 and some just above. The onset frame's grid runs to slot 38."""
    h = dm.Header(nb=2, lg=3, smooth=1)
    cores = [long_core(1), long_core(2)]
    for gain, seed in onsets:
        cores += [long_core(seed + 3, gain), long_core(seed + 4, gain, seq=1), short_core(seed, 3),
                  long_core(seed + 5, seq=3), long_core(seed + 6)]
    out = []
    for f, x in enumerate(cores):
        onset = (f - 2) % 5 == 2
        g = dm.grid(3, 2, vb1=3, s0=[1]) if onset else dm.grid(0, 2)
        c = dm.channel(h, g, [[24 + b % 4 for b in range(h.nh)]] * 2, floors(h, 2, 14, 14))
        sp.fill(x, dm.mono(modes(c, [3] * h.nq), h.bits if f == 0 else None))
        out.append(x)
    return out


def quiet_frames():
    """A core so quiet that its covariances fall below what 32-bit floats hold."""
    h = dm.Header(nb=2, lg=3, smooth=1)
    out = []
    for f in range(6):
        x = long_core(dm.SEED + f, 40)
        c = dm.channel(h, dm.grid(0, 2), [[b % 3 for b in range(h.nh)]] * 2, floors(h, 2, 14, 14))
        sp.fill(x, dm.mono(modes(c, [3] * h.nq), h.bits if f == 0 else None))
        out.append(x)
    return out


def write_cores(name, cores, expected):
    """Like sbr_decode_measure.write, for single-channel frames whose cores are made here."""
    data = b"".join(adts(x.put(7, 3).bytes(), dm.RATE, 1) for x in cores)
    out, said = dm.ffmpeg(data)
    if len(out[0]) != 2048 * len(cores) or said != expected:
        raise SystemExit("%s: ffmpeg gave %d samples, said %r" % (name, len(out[0]), said))
    with open(os.path.join(dm.FILES, "sbr-decode-%s.aac" % name), "wb") as f:
        f.write(data)
    samples = array.array("f", out[0])
    with open(os.path.join(dm.FILES, "sbr-decode-%s-ffmpeg.f32" % name), "wb") as f:
        f.write(samples.tobytes())
    say("%s: %d frames, 1 channel(s), peak %.3g, ffmpeg said %r"
        % (name, len(cores), max(abs(v) for v in samples), said))


def streams():
    dm.write("invf", mode_frames(), 1, [])
    dm.write("invf-changes", change_frames(), 1, [
        "env_facs_q 255 is invalid",
        "Invalid bitstream, bs_pointer points to a middle noise border outside the time "
        "borders table: 6", "No quantized data read for sbr_dequant."])
    dm.write("invf-pair", pair_frames(), 2, ["env_facs_q 255 is invalid"])
    dm.write("invf-short", short_frames(), 1, [
        "Expected to read 3 SBR bytes actually read 5.", "    Last message repeated 1 times"])
    dm.write("invf-short-pair", short_pair_frames(), 2, [
        "Expected to read 5 SBR bytes actually read 7.",
        "Expected to read 6 SBR bytes actually read 8."])
    write_cores("invf-onset", onset_frames(), [])
    write_cores("invf-quiet", quiet_frames(), [])


def main():
    chirps()
    streams()


if __name__ == "__main__":
    main()
