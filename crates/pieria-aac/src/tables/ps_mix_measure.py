"""Measures how parametric stereo mixes the mono and decorrelated signals into two channels,
with crafted HE-AACv2 frames decoded by ffmpeg as a black box, and writes ps_mix.rs and the
mixing tests' files.

    python3 ps_mix_measure.py

docs/observations/aac-ps-mix.md records the method and the result. In short: with every band
at one IID and ICC value, each channel is a fixed mix of the mono output and the decorrelated
one (the left channel with ICC at its last value and IID off), so two least-squares weights per
channel give each value pair's mix. With the core's lines inside a few subbands and SBR's
envelopes at their least energy, a channel less a reference channel is a sum of those
subbands' slots, weighted by what the mixing did in each slot; least squares over the slots
reads how the weights move from envelope to envelope, how IPD and OPD turn them, and which
band's values each band follows when the counts differ.

Parametric stereo is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or
from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it
takes a few minutes.
"""

import array
import cmath
import math
import os
import random

import ps_decorrelate_measure as dc
import ps_hybrid_measure as hm
import ps_layout_measure as lm
import ps_probe as pp
import sbr_adjust
import sbr_patch
import sbr_probe as sp
from probe import adts

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = os.path.join(HERE, "..", "..", "tests", "files")
RATE = 8           # a 16000 Hz core: its 32 subbands are the output's 0 to 31
GG = 170
BANDS = (10, 20, 34)
PHASES = (5, 11, 17)
# SBR reaching subband 63, for the mixes and the tests.
WIDE = hm.header_at(RATE, start=15, stop=15, nb=1, lb=2, lg=3, interp=1, smooth=1)
# SBR from subband 32 at its least energy, for the slot readouts: the core's subbands carry the
# output.
NARROW = dc.HEADER


def say(*parts):
    print(*parts, flush=True)


# -- Frames --


def iid_kind(mode):
    return "IID_FINE" if mode >= 3 else "IID_COARSE"


def ps_bits(envs, iid=None, icc=None, header=True, borders=None, ext=None, extension=False):
    """One frame's parametric stereo bits: `envs` its envelopes' (IID values, ICC values),
    `iid` and `icc` the modes (None: off), a header if `header` (its extension flag
    `extension`), coded `borders` (None: class 0), and `ext` the extension's bits."""
    n = len(envs)
    field = n - 1 if borders else {0: 0, 1: 1, 2: 2, 4: 3}[n]
    if header:
        s = pp.header(iid, icc, int(extension), int(bool(borders)), field)
    else:
        s = "0" + str(int(bool(borders))) + format(field, "02b")
    if borders:
        s += "".join(format(b, "05b") for b in borders)
    if iid is not None:
        s += "".join(lm.steps(e[0], [0] * 34, False, iid_kind(iid)) for e in envs)
    if icc is not None:
        s += "".join(lm.steps(e[1], [0] * 34, False, "ICC") for e in envs)
    return s + (ext or "")


def phase_ext(envs):
    """The extension holding IPD and OPD for envelopes of (IPD values, OPD values)."""
    return pp.extension(lm.phases([(False, a, b) for a, b in envs], [0] * 17, [0] * 17))


def phases_off():
    """The extension with IPD and OPD turned off."""
    return pp.extension("00" + "0" + "0")


def stream(cores, frames, header):
    """ADTS frames of the cores, each with SBR data for `header` carrying that frame's
    parametric stereo bits (None: none). The cores are used up: make them again for another
    stream."""
    assert len(cores) == len(frames)
    out = []
    for i, (x, ps) in enumerate(zip(cores, frames)):
        bits = hm.sbr_bits(ps, header, i == 0, 0 if header is NARROW else 30,
                           30 if header is NARROW else 20)
        assert len(bits) < 8 * 260, "SBR data past a fill element"
        sp.fill(x, bits)
        x.put(7, 3)
        out.append(adts(x.bytes(), RATE))
    return b"".join(out)


def random_cores(n, seed, lines=range(1020), gains=None):
    rng = random.Random(seed)
    return [dc.core({i: rng.choice((-1, 1)) for i in lines}, gains[f] if gains else GG)
            for f in range(n)]


# -- The mixes --


def fit_pair(y, m, d, span):
    """Least squares a, b of y = a m + b d over span, and the largest misfit against y's
    peak."""
    mm = sum(m[i] * m[i] for i in span)
    md = sum(m[i] * d[i] for i in span)
    dd = sum(d[i] * d[i] for i in span)
    ym = sum(y[i] * m[i] for i in span)
    yd = sum(y[i] * d[i] for i in span)
    det = mm * dd - md * md
    a, b = (ym * dd - yd * md) / det, (yd * mm - ym * md) / det
    peak = max(abs(y[i]) for i in span)
    return (a, b), max(abs(a * m[i] + b * d[i] - y[i]) for i in span) / peak


def matrices():
    """Every IID and ICC value pair's mix, in both IID step sizes and both ICC families:
    each channel a m + b d, m the mono output, d the decorrelated one."""
    frames = 6
    span = range(2048 * 2, 2048 * (frames - 1))

    def cores():
        return random_cores(frames, 5100)

    def decode(ps):
        return dc.decode(stream(cores(), [ps] * frames, WIDE))

    mono = decode(None)[0]
    left7, right7 = decode(ps_bits([(None, [7] * 20)], icc=1))
    say("ICC 7 everywhere, IID off: left plus right %.1e of the left's peak" % (
        max(abs(left7[i] + right7[i]) for i in span) / max(abs(left7[i]) for i in span)))
    table, worst = {}, 0.0
    for fine in (False, True):
        top = 15 if fine else 7
        for family in (0, 1):
            for v in range(-top, top + 1):
                for c in range(8):
                    ps = ps_bits([([v] * 20, [c] * 20)], 4 if fine else 1, 1 + 3 * family)
                    ch = decode(ps)
                    fits = [fit_pair(y, mono, left7, span) for y in ch]
                    table[(fine, family, v, c)] = [f[0] for f in fits]
                    worst = max(worst, *(f[1] for f in fits))
    say("mixes: %d pairs, largest misfit %.1e of the channel's peak" % (len(table), worst))
    same = max(abs(x - y) for v in range(-7, 8) for c in range(8) for f in (0, 1)
               if fine_of(v) is not None
               for x, y in zip(sum(table[(False, f, v, c)], ()),
                               sum(table[(True, f, fine_of(v), c)], ())))
    say("coarse and fine values of the same level: mixes differ by %.1e" % same)
    for c in range(8):
        say("ICC %d at IID 0, family A: left %s, family B: left %s" % (
            c, fmt(table[(False, 0, 0, c)][0]), fmt(table[(False, 1, 0, c)][0])))
    return table


def fine_of(v):
    """The fine value of a coarse value's level (levels in aac-ps-syntax.md), if any."""
    coarse = [0, 2, 4, 7, 10, 14, 18, 25]
    fine = [0, 2, 4, 6, 8, 10, 13, 16, 19, 22, 25, 30, 35, 40, 45, 50]
    if coarse[abs(v)] not in fine:
        return None
    return fine.index(coarse[abs(v)]) * (1 if v >= 0 else -1)


def fmt(pair):
    return "(%.7f, %.7f)" % pair


# -- Slot readouts --


def tap4():
    import re
    with open(os.path.join(HERE, "ps_decorrelate.rs")) as f:
        return float(re.search(r"PS_HYBRID_P8_TAP_4: f64 = (-?[\d.]+)", f.read()).group(1))


class Readout:
    """A stream's core subbands at every slot, and each unit's (hybrid band or whole subband)
    share of the output per slot: real parts of its complex synthesis, and of i times it."""

    def __init__(self, cores):
        self.n = len(cores)
        x = dc.decode(dc.stream_plain(cores), channels=1)[0]
        assert len(x) == 1024 * self.n
        got = sbr_patch.analysis(x, range(32 * self.n))
        self.z = [got[s] for s in range(32 * self.n)]
        self.p = {"tap4": tap4()}
        self.cache = {}

    def units(self, nb, top=32):
        """(kind, index, subband, band) of each unit of nb's split with core subbands."""
        out = [("h", i, m[0], m[5]) for i, m in enumerate(dc.members(nb))]
        return out + [("s", k, k, dc.subband_band(nb, k)) for k in range(dc.first_whole(nb), top)]

    def vectors(self, nb, unit):
        """Per slot (start, real part vector, i-times vector) of one unit."""
        key = (nb, unit[:2])
        if key not in self.cache:
            kind, i, k, _ = unit
            seq = [s[k] for s in self.z]
            if kind == "h":
                seq = dc.hybrid_signal(self.p, dc.members(nb)[i], seq)
            re_ = dc.slot_vectors(seq, k)
            im_ = dc.slot_vectors([1j * v for v in seq], k)
            self.cache[key] = [(a, va, vb) for (a, va), (_, vb) in zip(re_, im_)]
        return self.cache[key]


def column(parts, length):
    """A dense column from (weight, start, vector) parts."""
    out = [0.0] * length
    for w, start, vec in parts:
        if w:
            for i, v in enumerate(vec):
                if start + i < length:
                    out[start + i] += w * v
    return out


def segments_dot(a, b, span):
    """Dot product over span of two columns of (start, vector) segments."""
    total = 0.0
    for sa, va in a:
        for sb, vb in b:
            lo = max(sa, sb, span.start)
            hi = min(sa + len(va), sb + len(vb), span.stop)
            for i in range(lo, hi):
                total += va[i - sa] * vb[i - sb]
    return total


def lsq(cols, y, span):
    """Least squares weights of columns (lists of (start, vector) segments) for y over span,
    and the largest misfit against y's peak there."""
    n = len(cols)
    gram = [[0.0] * n for _ in range(n)]
    for i in range(n):
        for j in range(i, n):
            gram[i][j] = gram[j][i] = segments_dot(cols[i], cols[j], span)
    rhs = [segments_dot(c, [(0, y)], span) for c in cols]
    top = max(gram[i][i] for i in range(n))
    for i in range(n):
        gram[i][i] += 1e-12 * top   # slots without output stay at 0 instead of singular
    w = [v.real for v in sbr_adjust.solve(gram, rhs)]
    model = [0.0] * len(y)
    for wi, c in zip(w, cols):
        for start, vec in c:
            for i, v in enumerate(vec):
                if start + i < len(y):
                    model[start + i] += wi * v
    peak = max(abs(y[i]) for i in span)
    return w, max(abs(model[i] - y[i]) for i in span) / peak


def low_cores(n, seed, gains=None):
    """Cores of random lines inside subbands 3 and 4, new each frame."""
    return random_cores(n, seed, range(2 * 16 * 3 + 6, 2 * 16 * 5 - 6), gains)


def slot_sum(r, units, nb, slots, weight, imag=False):
    """(start, vector) segments: each slot's share of the units, times weight(slot)."""
    out = []
    for u in units:
        for s, (start, va, vb) in enumerate(r.vectors(nb, u)):
            if s in slots and weight(s):
                out.append((start, [weight(s) * v for v in (vb if imag else va)]))
    return out


def combined(r, nb, units):
    """Per slot (start, real vector, i-times vector) summed over units."""
    out = []
    for parts in zip(*(r.vectors(nb, u) for u in units)):
        start = parts[0][0]
        va = [sum(v) for v in zip(*(p[1] for p in parts))]
        vb = [sum(v) for v in zip(*(p[2] for p in parts))]
        out.append((start, va, vb))
    return out


def ramp(s):
    """Slot s's share of its frame's envelope: (s + 1) / 32."""
    return (s % 32 + 1) / 32


def smoothing():
    """How IPD and OPD are smoothed from envelope to envelope: OPD steps from 0 to 2 in every
    phase band at frame 4; each frame's last slot turns the left channel by a phasor read by
    least squares, the slots between moving linearly between them."""
    frames, step = 10, 4

    def bits(v):
        return [ps_bits([([0] * 20, [0] * 20)], iid=1, icc=1, header=i == 0, extension=True,
                        ext=phase_ext([([0] * 11, [v if i >= step else 0] * 11)]))
                for i in range(frames)]
    r = Readout(low_cores(frames, 5300))
    left = dc.decode(stream(low_cores(frames, 5300), bits(2), NARROW))[0]
    ref = dc.decode(stream(low_cores(frames, 5300), bits(0), NARROW))[0]
    comb = combined(r, 20, [("s", k, k, None) for k in range(6)])
    y = [a - b for a, b in zip(left, ref)]
    for s, (start, va, _) in enumerate(comb):
        if s >= 32 * step:
            w = 1.0 - ((1 - ramp(s)) if s < 32 * (step + 1) else 0.0)
            for i, v in enumerate(va):
                if start + i < len(y):
                    y[start + i] += w * v
    cols = []
    for f in range(step, frames - 1):
        for imag in (False, True):
            col = []
            for s, (start, va, vb) in enumerate(comb):
                w = ramp(s) if s // 32 == f else (1 - ramp(s)) if s // 32 == f + 1 else 0
                if w:
                    col.append((start, [w * v for v in (vb if imag else va)]))
            cols.append(col)
    w, miss = lsq(cols, y, range(2048 * step, 2048 * (frames - 1)))
    ends = [complex(a, b) for a, b in zip(w[0::2], w[1::2])]
    for f, e in zip(range(step, frames - 1), ends):
        say("OPD 0 then 2: frame %d ends at %.6f, turned %.6f eighths" % (
            f, abs(e), cmath.phase(e) / (math.pi / 4)))
    r1, r2 = math.tan(cmath.phase(ends[0])), math.tan(cmath.phase(ends[1]))
    w0 = r1 * (r2 + 1) / (1 + r1)
    weights = (w0, r2 - w0, 1.0)
    say("smoothing weights (current, last, the one before): %.6f %.6f %.6f, misfit %.1e" % (
        weights + (miss,)))
    return weights


def gains_of(table, values):
    return [table[(False, 0, v, 0)][0][0] for v in values]


def envelope_slots(plan):
    """Per frame (class 1, borders, n): the envelopes' (first slot, last slot, index)."""
    cls, borders, n = plan
    if cls:
        out, first = [], 0
        for e, b in enumerate(borders):
            out.append((first, b, e))
            first = b + 1
        if borders[-1] < 31:
            out.append((first, 31, n - 1))
        return out
    if n == 0:
        return [(0, 31, None)]
    return [(32 * e // n, 32 * (e + 1) // n - 1, e) for e in range(n)]


def borders(table):
    """How the mix moves from envelope to envelope: per-slot gains of IID alone read by least
    squares, against linear steps that reach each envelope's value at its last slot."""
    plans = [((0, None, 1), [3]), ((0, None, 2), [-2, 5]), ((1, [9, 9, 20], 3), [1, -4, 6]),
             ((0, None, 0), []), ((1, [31], 1), [0]), ((0, None, 1), [2])]
    frames, read = len(plans), 5
    # The values in bands 0 to 13 (subbands 0 to 8) only: the subbands above, SBR's
    # included, keep a gain of 1.
    bits = [ps_bits([([v] * 14 + [0] * 6, None) for v in vals], iid=1, header=i == 0,
                    borders=plan[1])
            for i, (plan, vals) in enumerate(plans)]
    r = Readout(low_cores(frames, 5400))
    left = dc.decode(stream(low_cores(frames, 5400), bits, NARROW))[0]
    mono = dc.decode(stream(low_cores(frames, 5400), [None] * frames, NARROW))[0]
    comb = combined(r, 20, [("s", k, k, None) for k in range(9)])
    y = [a - b for a, b in zip(left, mono)]
    for s, (start, va, _) in enumerate(comb[:32 * read]):
        for i, v in enumerate(va):
            y[start + i] += v
    cols = [[(start, va)] for start, va, _ in comb[:32 * read]]
    got, miss = lsq(cols, y, range(0, 2048 * read))

    def model(late=0, start_gain=0.0):
        out, prev, last = [], start_gain, None
        for plan, vals in plans[:read]:
            g = gains_of(table, vals)
            for first, end, e in envelope_slots(plan):
                target = g[e] if e is not None else last
                for s in range(first, end + 1):
                    out.append(prev + (target - prev) * min(1.0, (s - first + 1 - late) / (end - first + 1)))
                prev = last = target
        return out
    energy = [sum(v * v for v in va) for _, va, _ in comb[:32 * read]]
    keep = [s for s, e in enumerate(energy) if e > 1e-3 * max(energy)]
    for name, m in (("linear steps reaching each value at its last slot", model()),
                    ("the same, one slot later", model(late=1)),
                    ("starting from a gain of 1 instead of 0", model(start_gain=1.0))):
        say("IID alone, %d slots read (misfit %.1e): %s: largest difference %.1e" % (
            len(keep), miss, name, max(abs(got[s] - m[s]) for s in keep)))


def band_columns(r, nb, span_frames, weight=None, imag=False, units=None):
    """Per parameter band of nb's grid, the summed share of its units (core subbands only),
    each slot times weight(slot) (default 1), as one dense segment; bands without units are
    left out. Returns {band: [(0, vector)]}."""
    length = 2048 * r.n
    parts = {}
    for u in units or r.units(nb):
        for s, (start, va, vb) in enumerate(r.vectors(nb, u)):
            w = 1.0 if weight is None else weight(s)
            if w and s // 32 in span_frames:
                parts.setdefault(u[3], []).append((w, start, vb if imag else va))
    return {b: [(0, column(p, length))] for b, p in sorted(parts.items())}


def full_cores(n, seed):
    """Cores of random lines up to subband 29, new each frame."""
    return random_cores(n, seed, range(2 * 16 * 30 - 4))


def value_map(table):
    """Which 20-band IID value each band of the 34-band grid takes when IID has 20 bands and
    ICC 34: IID 7 in one band at a time, each 34-band's gain read by least squares."""
    frames = 6
    r = Readout(full_cores(frames, 5500))
    mono = dc.decode(stream(full_cores(frames, 5500), [None] * frames, NARROW))[0]
    cols = band_columns(r, 34, range(frames))
    bands = list(cols)
    span = range(2048 * 2, 2048 * (frames - 1))
    level = {v: gains_of(table, [v])[0] for v in range(-7, 8)}
    found = {}
    for j, v in [(j, 7) for j in range(20)] + [(0, -7)]:
        iid = [v if b == j else 0 for b in range(20)]
        bits = [ps_bits([(iid, [0] * 34)], iid=1, icc=2, header=i == 0) for i in range(frames)]
        left = dc.decode(stream(full_cores(frames, 5500), bits, NARROW))[0]
        w, miss = lsq([cols[b] for b in bands], [a - b for a, b in zip(left, mono)], span)
        for b, x in zip(bands, w):
            value = min(level, key=lambda u: abs(level[u] - 1 - x))
            if value:
                found.setdefault((b, v), []).append((j, value, abs(level[value] - 1 - x)))
    say("20-band IID values on the 34-band grid (34-band: 20-bands and the value a 7 in each "
        "gives):")
    out = {}
    for b in bands:
        got = found.get((b, 7), [])
        out[b] = [j for j, _, _ in got]
        say("  %d: %s, worst %.1e" % (b, ", ".join("%d -> %d" % (j, u) for j, u, _ in got),
                                       max((e for *_, e in got), default=0)))
    say("a -7 in 20-band 0: 34-bands %s" % ", ".join(
        "%d -> %d" % (b, u) for (b, v), got in sorted(found.items()) if v == -7 for _, u, _ in got))
    return out


def remap(table, old, new):
    """How the last mixes carry over a change between the 20- and 34-band grids: IID 7 in one
    band of the old grid, then IID 0 in the new; in the new grid's first frame each band moves
    from its carried mix to 1, read by least squares, as a share of the old band's."""
    frames, at = 7, 4
    modes = {20: 1, 34: 2}
    r = Readout(full_cores(frames, 5600))
    mono = dc.decode(stream(full_cores(frames, 5600), [None] * frames, NARROW))[0]
    cols = band_columns(r, new, {at}, weight=lambda s: 1 - ramp(s))
    bands = list(cols)
    span = range(2048 * at, 2048 * (at + 2))
    g7 = gains_of(table, [7])[0]
    shares = {}
    for j in range(old):
        def bits(i):
            if i < at:
                iid = [7 if b == j else 0 for b in range(old)]
                return ps_bits([(iid, None)], iid=modes[old], header=i == 0)
            return ps_bits([([0] * new, None)], iid=modes[new], header=i == at)
        left = dc.decode(stream(full_cores(frames, 5600), [bits(i) for i in range(frames)],
                                NARROW))[0]
        y = [a - b for a, b in zip(left, mono)]
        # the old grid's last frame, whose slots reach into the new one's samples
        for u in r.units(old):
            if u[3] == j:
                for s, (start, va, _) in enumerate(r.vectors(old, u)):
                    if s // 32 == at - 1:
                        for i, v in enumerate(va):
                            y[start + i] -= (g7 - 1) * v
        w, miss = lsq([cols[b] for b in bands], y, span)
        for b, x in zip(bands, w):
            if abs(x) > 1e-3:
                shares.setdefault(b, []).append((j, x / (g7 - 1)))
    say("mixes carried from the %d-band grid to the %d-band one (band: old bands and shares):" % (
        old, new))
    for b in bands:
        say("  %d: %s" % (b, ", ".join("%d x %.6f" % s for s in shares.get(b, []))))
    return shares


def conj_bands(nb):
    """Which hybrid bands move from the conjugate of their last mix to the new one in every
    envelope: steady IPD 3 in every phase band; each hybrid band of a phase band taken either
    way, keeping the way that fits ffmpeg's right channel better."""
    frames, mode = 7, {20: 1, 34: 2}[nb]
    nph = PHASES[mode]
    r = Readout(full_cores(frames, 5700))
    mono = dc.decode(stream(full_cores(frames, 5700), [None] * frames, NARROW))[1]
    bits = [ps_bits([([0] * nb, [0] * nb)], iid=mode, icc=mode, header=i == 0, extension=True,
                    ext=phase_ext([([3] * nph, [0] * nph)])) for i in range(frames)]
    right = dc.decode(stream(full_cores(frames, 5700), bits, NARROW))[1]
    y = [a - b for a, b in zip(right, mono)]
    p = cmath.exp(-3j * math.pi / 4)
    # steady from frame 3's first slot on: past the reach of frame 2's slots
    span = range(2048 * 3 + 640, 2048 * (frames - 1))
    length = 2048 * frames
    units = [u for u in r.units(nb) if u[3] < nph]
    plain, conj = {}, {}
    for u in units:
        vec = r.vectors(nb, u)
        plain[u] = column([(p.real - 1, a, va) for a, va, _ in vec] +
                          [(p.imag, a, vb) for a, _, vb in vec], length)
        conj[u] = column([(p.real - 1, a, va) for a, va, _ in vec] +
                         [(p.imag * (2 * ramp(s) - 1), a, vb) for s, (a, _, vb) in enumerate(vec)],
                         length)
    peak = max(abs(y[i]) for i in span)

    def misfit(chosen):
        model = [0.0] * length
        for u in units:
            for i, v in enumerate(conj[u] if u in chosen else plain[u]):
                model[i] += v
        return max(abs(model[i] - y[i]) for i in span) / peak
    chosen = set()
    best = misfit(chosen)
    say("%d bands, IPD 3 everywhere: no hybrid band from the conjugate, misfit %.1e" % (nb, best))
    changed = True
    while changed:
        changed = False
        for u in units:
            if u[0] == "h":
                m = misfit(chosen ^ {u})
                if m < best:
                    chosen ^= {u}
                    best, changed = m, True
    out = sorted(u[1] for u in chosen)
    say("%d bands: hybrid bands %s from the conjugate, misfit %.1e" % (nb, out, best))
    return out


def phase_values(conj):
    """How 17 IPD values sit on the 20-band grid (IID off after a 34-band IID mode): IPD 5 in
    one band; the turn of the 20-bands it reaches, read by least squares (the hybrid bands in
    `conj` moving from the conjugate)."""
    frames = 9
    r = Readout(full_cores(frames, 5800))
    mono = dc.decode(stream(full_cores(frames, 5800), [None] * frames, NARROW))[1]
    span = range(2048 * 4 + 640, 2048 * (frames - 1))
    units = [u for u in r.units(20) if u[3] < 11]
    plain = [u for u in units if not (u[0] == "h" and u[1] in conj)]
    re_cols = band_columns(r, 20, range(frames), units=units)
    im_cols = band_columns(r, 20, range(frames), imag=True, units=plain)
    turned = band_columns(r, 20, range(frames), imag=True, weight=lambda s: 2 * ramp(s) - 1,
                          units=[u for u in units if u not in plain])
    for b, col in turned.items():
        im_cols[b] = im_cols.get(b, []) + col
    bands = list(re_cols)
    for j in (1, 4, 12, 16):
        ipd = [5 if b == j else 0 for b in range(17)]

        def bits(i):
            if i == 0:
                return ps_bits([([0] * 34, [0] * 20)], iid=2, icc=1, extension=True,
                               ext=phase_ext([([0] * 17, [0] * 17)]))
            return ps_bits([(None, [0] * 20)], icc=1, header=i == 1, extension=True,
                           ext=phase_ext([(ipd, [0] * 17)]))
        right = dc.decode(stream(full_cores(frames, 5800), [bits(i) for i in range(frames)],
                                 NARROW))[1]
        cols = [re_cols[b] for b in bands] + [im_cols[b] for b in bands]
        w, miss = lsq(cols, [a - b for a, b in zip(right, mono)], span)
        turns = {b: complex(1 + w[i], w[len(bands) + i]) for i, b in enumerate(bands)}
        say("IPD 5 in raw band %d: %s (misfit %.1e)" % (j, ", ".join(
            "20-band %d turned %.3f" % (b, -cmath.phase(t) / (math.pi / 4))
            for b, t in turns.items() if abs(t - 1) > 1e-3), miss))


# -- The tests' files --


TEST_FRAMES = 12
TEST_GAINS = [150, 150, 125, 150, 140, 150, 160, 150, 135, 150, 145, 150]
DECIMATE = 4


def walk(rng, n, lo, hi, wrap=False):
    v, out = rng.randint(lo, hi), []
    for _ in range(n):
        v += rng.choice((-1, 0, 0, 1))
        out.append(v % 8 if wrap else min(hi, max(lo, v)))
    return out


def sequence(rng, plan):
    """Parametric stereo bits per frame from a plan of (modes or None for no header, borders or
    envelope count, what the extension holds), random values; 'none' frames carry no data,
    'refuse' frames an IID value out of range."""
    out, modes, last_iid = [], None, 1
    for step in plan:
        if step == "none":
            out.append(None)
            continue
        if step == "refuse":
            out.append("0" + "001" + "0" + lm.B["PS_IID_COARSE_FREQUENCY"][8] + "0" * 40)
            continue
        head, shape, ext = step
        if head is not None:
            modes = head
        iid, icc, extension = modes
        last_iid = iid if iid is not None else last_iid
        borders = shape if isinstance(shape, list) else None
        n = len(shape) if borders else shape
        envs = [(walk(rng, BANDS[iid % 3], -(15 if iid >= 3 else 7), 15 if iid >= 3 else 7)
                 if iid is not None else None,
                 walk(rng, BANDS[icc % 3], 0, 7) if icc is not None else None) for _ in range(n)]
        nph = PHASES[last_iid % 3]
        block = None
        if ext == "read":
            block = phase_ext([(walk(rng, nph, 0, 7, True), walk(rng, nph, 0, 7, True))
                               for _ in range(n)])
        elif ext == "off":
            block = phases_off()
        out.append(ps_bits(envs, iid, icc, head is not None, borders, block, extension))
    return out


PLANS = {
    "a": [((1, 1, True), 2, "read"), (None, [5, 5, 20], "read"), (None, 0, "read"), (None, 1, "read"),
          "refuse", (None, 1, None), ((4, 4, True), 4, "read"), (None, 1, "off"),
          ((0, 1, False), 2, None), ((1, 1, True), [31], "read"), (None, 1, "read"), (None, 2, "read")],
    "b": [((2, 2, True), 1, "read"), (None, [10, 25], "read"), ((1, 1, True), 2, "read"),
          ((2, 1, True), 1, "read"), ((None, 1, True), 2, "read"), ((5, 5, True), 4, "read"),
          (None, 0, "read"), ((0, 3, True), 2, "read"), ((1, 2, True), 1, "read"),
          ((2, 0, True), [3, 3, 30], "read"), ((1, 1, True), 1, "off"), (None, 2, "read")],
    "c": [((1, 1, True), 2, "read"), (None, 1, "read"), ((2, 2, False), 1, None), (None, 2, None),
          ((0, 1, True), 1, "read"), (None, 1, "read"), ((1, 1, False), 2, None), (None, 1, None),
          ((1, None, True), 2, "read"), (None, 1, "read"), ((4, None, True), 1, "read"),
          (None, 2, "read")],
}


def test_files():
    """The mixing tests' files: frames without parametric stereo, a 16000 Hz core of random
    lines drawn per frame at stepping loudness, SBR reaching subband 63; for each plan, its
    parametric stereo bits per frame and every fourth sample of ffmpeg's two channels for the
    same frames with them, every frame but the last."""
    def cores():
        return random_cores(TEST_FRAMES, 6100, gains=TEST_GAINS)
    with open(os.path.join(FILES, "ps-mix-mono.aac"), "wb") as f:
        f.write(stream(cores(), [None] * TEST_FRAMES, WIDE))
    for name, plan in PLANS.items():
        bits = sequence(random.Random(name), plan)
        left, right = dc.decode(stream(cores(), bits, WIDE))
        assert len(left) == 2048 * TEST_FRAMES
        lines = []
        for b in bits:
            if b is None:
                lines.append("-")
                continue
            body = "10" + b
            body += "0" * (-len(body) % 8)
            payload = body[2:] + "00"
            lines.append("%d %s" % (len(body) - 2, "".join(
                "%02x" % int(payload[i:i + 8], 2) for i in range(0, len(payload), 8))))
        with open(os.path.join(FILES, "ps-mix-%s.txt" % name), "w") as f:
            f.write("\n".join(lines) + "\n")
        span = range(0, 2048 * (TEST_FRAMES - 1), DECIMATE)
        with open(os.path.join(FILES, "ps-mix-%s-ffmpeg.f32" % name), "wb") as f:
            f.write(array.array("f", (c[i] for i in span for c in (left, right))).tobytes())
        say("test plan %s: %d frames, peak %.3f" % (name, TEST_FRAMES, max(
            abs(v) for c in (left, right) for v in c)))


# -- The table --


def shares_table(shares, size, extra):
    """Each band's sources as (band, weight in twelfths), from measured shares; `extra` gives
    the bands this script can't read."""
    rows = []
    for b in range(size):
        got = shares.get(b) or extra[b]
        row = []
        for j, share in got:
            w = round(share * 12)
            assert abs(share * 12 - w) < 1e-3, (b, j, share)
            row.append((j, w))
        rows.append(row)
    return rows


def rust_table(table, weights, to34, to20, conj20, conj34):
    out = ["//! How parametric stereo mixes the mono and decorrelated signals into two channels:",
           "//! each IID and ICC value pair's mix, how IPD and OPD are smoothed, how values and",
           "//! mixes move between the 20- and 34-band grids, and which hybrid bands move from",
           "//! the conjugate of their last mix. Measured from ffmpeg's decoder by",
           "//! `ps_mix_measure.py`, which wrote this file (`docs/observations/aac-ps-mix.md`).",
           ""]
    for fine, name, top in ((False, "COARSE", 7), (True, "FINE", 15)):
        out += ["/// Each IID value's (from -%d) and ICC value's mix in %s steps, for ICC modes 0 to 2"
                % (top, name.lower()),
                "/// and 3 to 5: the left channel's shares of the mono and decorrelated signals,",
                "/// then the right's.",
                "#[rustfmt::skip]",
                "pub static PS_MIX_%s: [[[[f64; 4]; 8]; %d]; 2] = [" % (name, 2 * top + 1)]
        for family in (0, 1):
            out.append("    [")
            for v in range(-top, top + 1):
                cells = []
                for c in range(8):
                    (a, b), (cc, d) = table[(fine, family, v, c)]
                    cells.append("[%.9f, %.9f, %.9f, %.9f]" % (a, b, cc, d))
                out.append("        [%s]," % ", ".join(cells))
            out.append("    ],")
        out += ["];", ""]
    out += ["/// The smoothing of IPD and OPD: the weights of an envelope's phasor, the last",
            "/// envelope's and the one before it.",
            "pub static PS_MIX_SMOOTHING: [f64; 3] = [%.6f, %.6f, %.6f];" % weights, "",
            "/// Each band of the 34-band grid's sources on the 20-band grid: (band, weight in",
            "/// twelfths).",
            "#[rustfmt::skip]",
            "pub static PS_MIX_TO_34: [[(u8, u8); 2]; 34] = %s;" % rust_rows(to34, 2), "",
            "/// Each band of the 20-band grid's sources on the 34-band grid: (band, weight in",
            "/// twelfths).",
            "#[rustfmt::skip]",
            "pub static PS_MIX_TO_20: [[(u8, u8); 4]; 20] = %s;" % rust_rows(to20, 4), "",
            "/// The hybrid bands of the 10- and 20-band split that move from the conjugate.",
            "pub static PS_MIX_CONJUGATE_20: [u8; %d] = %s;" % (len(conj20), conj20), "",
            "/// The hybrid bands of the 34-band split that move from the conjugate.",
            "pub static PS_MIX_CONJUGATE_34: [u8; %d] = %s;" % (len(conj34), conj34)]
    with open(os.path.join(HERE, "ps_mix.rs"), "w") as f:
        f.write("\n".join(out) + "\n")


def rust_rows(rows, width):
    return "[%s]" % ", ".join("[%s]" % ", ".join("(%d, %d)" % (row + [(0, 0)] * width)[i]
                                                 for i in range(width)) for row in rows)


# Bands that hold no core subband in these streams (subbands 33 up), so no readout reaches
# them: the scratch fit on Pieria's own subbands, which the tests check.
UNREAD_TO_34 = {31: [(18, 1.0)], 32: [(19, 1.0)], 33: [(19, 1.0)]}
UNREAD_TO_20 = {19: [(32, 0.5), (33, 0.5)]}


def main():
    table = matrices()
    weights = smoothing()
    borders(table)
    value_map(table)
    to34 = shares_table(remap(table, 20, 34), 34, UNREAD_TO_34)
    to20 = shares_table(remap(table, 34, 20), 20, UNREAD_TO_20)
    conj20, conj34 = conj_bands(20), conj_bands(34)
    phase_values(conj20)
    rust_table(table, weights, to34, to20, conj20, conj34)
    test_files()
    say("wrote ps_mix.rs and the test files")


if __name__ == "__main__":
    main()
