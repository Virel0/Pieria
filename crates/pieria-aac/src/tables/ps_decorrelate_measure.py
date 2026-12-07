"""Measures how parametric stereo decorrelates the mono signal, with crafted HE-AACv2 frames
decoded by ffmpeg as a black box, and writes ps_decorrelate.rs and the decorrelation tests'
files.

    python3 ps_decorrelate_measure.py

docs/observations/aac-ps-decorrelate.md records the method and the result. In short: with ICC at
its last value in one parameter band and its first everywhere else, ffmpeg's output less the
mono output is, in that band alone, the decorrelated signal less the mono one. A core line that
holds the same value every frame decodes to a pure tone, so each band's energy holds still and
every hybrid band and subband is a fixed filter; one repeat of the output gives the filter at
the tone's frequency. A core whose loudness steps from frame to frame shows the transient gain.

Parametric stereo is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or
from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it
takes a few minutes.
"""

import array
import cmath
import math
import os
import random
import subprocess

import ps_hybrid_measure as hm
import ps_layout_measure as lm
import ps_probe as pp
import sbr_adjust
import sbr_patch
import sbr_probe as sp
from probe import Bits, adts, ics_long, section
from syntax import BANDS

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = os.path.join(HERE, "..", "..", "tests", "files")
RATE = 8           # a 16000 Hz core: its 32 subbands are the output's 0 to 31
FRAMES = 8
READ = 6           # the frame whose repeat is read
GG = 170
MODES = {10: 0, 20: 1, 34: 2}
# SBR from subband 32 (start 15, stop 14), its envelopes at 0, the least energy, so the core's
# subbands carry almost all of the output.
HEADER = hm.header_at(RATE, start=15, stop=14, nb=1, lb=2, lg=3, interp=1, smooth=1)
# The structure the exploratory fits found (docs/observations/aac-ps-decorrelate.md): a delay of
# 2 slots, then three all-pass links of 3, 4 and 5 slots.
PRE = 2
LINKS = (3, 4, 5)


def say(*parts):
    print(*parts, flush=True)


# -- Streams --


def core(lines, gg=GG, rate=RATE):
    """A mono core whose line i holds lines[i] (-1, 0 or 1), the rest 0."""
    edges = BANDS["LONG"][rate]
    top = min(i for i, e in enumerate(edges) if e >= (max(lines) + 1 if lines else 4))
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, top)
    section(x, 1, top)
    for _ in range(top):
        x.raw(sp.SF_ZERO)
    x.raw("000")
    for q in range(edges[top] // 4):
        x.raw(sp.BOOK1[tuple(int(lines.get(4 * q + i, 0)) for i in range(4))])
    return x


def icc(nb, values):
    """Parametric stereo bits: a header with ICC alone in nb bands, one envelope of `values`."""
    return pp.header(icc=MODES[nb]) + lm.steps(values, [0] * 34, False, "ICC")


def isolate(nb, band):
    """ICC at its last value (7) in `band`, at its first everywhere else (None: everywhere)."""
    return icc(nb, [7 if b == band else 0 for b in range(nb)])


def stream(cores, ps, header=HEADER, rate=RATE, envelope=0, noise=30):
    """ADTS frames of the cores given, each with SBR data for `header` carrying `ps` (None:
    no parametric stereo; else the same bits every frame)."""
    out = []
    for i, x in enumerate(cores):
        x = x() if callable(x) else x
        sp.fill(x, hm.sbr_bits(ps, header, i == 0, envelope, noise))
        x.put(7, 3)
        out.append(adts(x.bytes(), rate))
    return b"".join(out)


def stream_plain(cores, rate=RATE):
    """The cores alone, no SBR: ffmpeg decodes them at the core's rate."""
    out = []
    for x in cores:
        x = x() if callable(x) else x
        x.put(7, 3)
        out.append(adts(x.bytes(), rate))
    return b"".join(out)


_DECODED = {}


def decode(data, channels=2, keep=False):
    """ffmpeg's output as float lists per channel; kept for later calls if `keep`."""
    if data not in _DECODED:
        path = os.path.join(pp.TMP, "dc.aac")
        with open(path, "wb") as f:
            f.write(data)
        p = subprocess.run([pp.FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", "aac",
                            "-f", "aac", "-i", path, "-f", "f32le", "-"], capture_output=True)
        a = array.array("f")
        a.frombytes(p.stdout[: len(p.stdout) // 4 * 4])
        out = [list(a[c::channels]) for c in range(channels)]
        if not keep:
            return out
        _DECODED[data] = out
    return _DECODED[data]


# -- The banks --


def dft32(seq):
    """seq's coefficients c[m]: seq[l] = sum of c[m] e^(2 pi i m l / 32)."""
    return [sum(v * cmath.exp(-2j * math.pi * m * l / 32) for l, v in enumerate(seq)) / 32
            for m in range(32)]


def bin_of(samples, j):
    """Bin j of the discrete Fourier transform of `samples`."""
    n = len(samples)
    return sum(v * cmath.exp(-2j * math.pi * j * i / n) for i, v in enumerate(samples))


_UNIT = {}


def unit(t, m, i):
    """Bin i of one repeat of the synthesis bank's complex output for subband t carrying
    e^(2 pi i m l / 32): non-zero only where i = m modulo 32, 32 times the bank's taps summed
    with their turns (sbr_adjust.synthesis's bank)."""
    key = (t, m, i)
    if key not in _UNIT:
        if (i - m) % 32:
            _UNIT[key] = 0j
        else:
            _, s, _, _, beta = sbr_patch.BANK
            acc = 0j
            for j in range(64):
                k = 0j
                for d in range(10):
                    k += (s[64 * d + j] * cmath.exp(1j * math.pi * (t + 0.5) * (64 * d + j + beta)
                                                    / 64) * cmath.exp(-2j * math.pi * m * d / 32))
                acc += k * cmath.exp(-2j * math.pi * i * j / 2048)
            _UNIT[key] = 32 * acc
    return _UNIT[key]


def real_bin(coeffs, t, j):
    """Bin j of one repeat of the real output of subband t carrying the repeating sequence whose
    coefficients are `coeffs`: half the complex output's bin j plus the conjugate of its bin
    -j, the real part being the output."""
    a = coeffs[j % 32] * unit(t, j % 32, j)
    b = coeffs[(-j) % 32] * unit(t, (-j) % 32, (2048 - j) % 2048)
    return (a + b.conjugate()) / 2


def tone(j):
    """The cores of a tone at output bin j, the same every frame."""
    return [core({2 * j: 1}) for _ in range(FRAMES)]


_TONES = {}


def tone_reading(nb, band, j):
    """For a tone at bin j: bin j of one repeat of the output with ICC 7 in `band` less the
    output with ICC 0 everywhere, each core subband's coefficients over that repeat, and the
    size of bin j of the output with ICC 0, to scale misfits by."""
    s = 2048 * READ
    if (nb, j) not in _TONES:
        left0 = decode(stream(tone(j), isolate(nb, None)))[0][s:s + 2048]
        x = decode(stream_plain(tone(j)), channels=1)[0]
        got = sbr_patch.analysis(x, range(32 * (READ - 1), 32 * READ))
        coeffs = [dft32([got[32 * (READ - 1) + l][k] for l in range(32)]) for k in range(32)]
        _TONES[(nb, j)] = (bin_of(left0, j), coeffs)
    b0, coeffs = _TONES[(nb, j)]
    left7 = decode(stream(tone(j), isolate(nb, band)))[0][s:s + 2048]
    return bin_of(left7, j) - b0, coeffs, abs(b0)


# -- The model --


def prototypes():
    """The hybrid prototypes ps_hybrid_measure.py measured (ps_hybrid.rs)."""
    import re
    with open(os.path.join(HERE, "ps_hybrid.rs")) as f:
        text = f.read()
    body = text.split("PS_HYBRID_PROTOTYPES")[1].split("= [", 1)[1].split("];")[0]
    return [[float(v) for v in row.split(",") if v.strip()]
            for row in re.findall(r"\[([^\[\]]+)\]", body)]


PROTOTYPES = prototypes()
PROTO_INDEX = {"P2": 0, "P4": 1, "P8": 2, "P8B": 3, "P12": 4}


def members(nb):
    """Each hybrid band of the split nb bands use, in the split's order: (subband, q, Q,
    prototype, kind, the parameter band it follows in nb bands)."""
    out = []
    for k, Q, proto, kind, bands in hm.SPLITS[nb]:
        for q in range(Q):
            out.append((k, q, Q, proto, kind, bands[q]))
    return out


def first_whole(nb):
    return 5 if nb == 34 else 3


def subband_band(nb, k):
    """The parameter band whole subband k follows (ps_hybrid.rs's maps)."""
    return hm_maps()[nb][k - first_whole(nb)]


_MAPS = {}


def hm_maps():
    if not _MAPS:
        import re
        with open(os.path.join(HERE, "ps_hybrid.rs")) as f:
            text = f.read()
        for nb in (10, 20, 34):
            body = text.split("PS_SUBBAND_BANDS_%d" % nb)[1].split("=", 1)[1].split(";")[0]
            _MAPS[nb] = [int(v) for v in re.findall(r"\d+", body)]
    return _MAPS


def hybrid_response(member, w, tap4):
    """A hybrid band's filter at slot frequency w: its prototype turned (ps_hybrid.rs), with
    the 8-band prototype's tap 4 at `tap4`."""
    k, q, Q, proto, kind, _ = member
    p = list(PROTOTYPES[PROTO_INDEX[proto]])
    if proto == "P8":
        p[4] = tap4
    return sum(p[abs(d)] * hm.turn(Q, q, kind, d) * cmath.exp(-1j * w * d) for d in range(-6, 7))


def chain(p, x, decay, w):
    """The all-pass chain at slot frequency w for a channel centred at x subbands: a delay of
    PRE slots turned by -pi x f0, then links (q z^-m - a)/(1 - a q z^-m) with q = e^(-i pi x
    f_m), a = A_m * decay."""
    c = -math.pi * x
    h = cmath.exp(1j * (c * p["f"][0] - PRE * w))
    for m, a, f in zip(LINKS, p["A"], p["f"][1:]):
        z = cmath.exp(1j * (c * f - m * w))
        h *= (z - a * decay) / (1 - a * decay * z)
    return h


def whole_response(p, nb, k, w):
    """Whole subband k's filter at slot frequency w."""
    if k <= p["last_allpass"]:
        return chain(p, k + 0.5, 1 - p["slope"] * (k - p.get("first", first_whole(nb))), w)
    return cmath.exp(-1j * w * (p["delay"] if k < p["short_from"] else p["short"]))


def predicted(p, nb, band, j, coeffs, xs):
    """The isolated band's share of bin j: each of its hybrid bands and whole subbands through
    its filter less itself, synthesized. xs: each hybrid band's centre, in the split's order
    (None: left out)."""
    per = {}
    for i, mem in enumerate(members(nb)):
        if mem[5] != band or xs[i] is None:
            continue
        k = mem[0]
        s = per.setdefault(k, [0j] * 32)
        for m in (j % 32, (-j) % 32):
            w = 2 * math.pi * m / 32
            s[m] += (chain(p, xs[i], 1.0, w) - 1) * hybrid_response(mem, w, p["tap4"]) * coeffs[k][m]
    for k in range(first_whole(nb), 32):
        if subband_band(nb, k) != band:
            continue
        s = per.setdefault(k, [0j] * 32)
        for m in (j % 32, (-j) % 32):
            w = 2 * math.pi * m / 32
            s[m] += (whole_response(p, nb, k, w) - 1) * coeffs[k][m]
    return sum(real_bin(s, k, j) for k, s in per.items())


def lm_fit(resid, p0, rounds=60, step=1e-7):
    """Levenberg-Marquardt over real parameters: resid(p) is a list of complex misfits."""
    def flat(r):
        return [v for c in r for v in (c.real, c.imag)]
    p = list(p0)
    r = flat(resid(p))
    cost = sum(v * v for v in r)
    lam = 1e-3
    for _ in range(rounds):
        cols = []
        for i in range(len(p)):
            q = list(p)
            q[i] += step
            cols.append([(a - b) / step for a, b in zip(flat(resid(q)), r)])
        n = len(p)
        jtj = [[sum(a * b for a, b in zip(cols[i], cols[k])) for k in range(n)] for i in range(n)]
        jtr = [sum(a * b for a, b in zip(cols[i], r)) for i in range(n)]
        while True:
            m = [[jtj[i][k] + (lam * (jtj[i][i] + 1e-12) if i == k else 0) for k in range(n)]
                 for i in range(n)]
            try:
                d = [v.real for v in sbr_adjust.solve(m, [-v for v in jtr])]
            except ValueError:
                d = [0.0] * n
            q = [a + b for a, b in zip(p, d)]
            r2 = flat(resid(q))
            c2 = sum(v * v for v in r2)
            if c2 < cost:
                done = cost - c2 < 1e-14 * cost
                p, r, cost, lam = q, r2, c2, lam * 0.3
                if done:
                    return p, cost
                break
            lam *= 10
            if lam > 1e14:
                return p, cost
    return p, cost


# -- Whole subbands --


def free_chain(v, w):
    """A chain with free values: a turn v[0], then links with coefficients v[1], v[3], v[5]
    and turns v[2], v[4], v[6]."""
    h = cmath.exp(1j * (v[0] - PRE * w))
    for i, m in enumerate(LINKS):
        a, t = v[1 + 2 * i], v[2 + 2 * i]
        z = cmath.exp(1j * (t - m * w))
        h *= (z - a) / (1 - a * z)
    return h


def explore(k, rng, tries=30):
    """Subband k (its band holding no other) fitted alone with free values, from random
    starts: the best fit's values."""
    band = subband_band(20, k)
    reads = [(j, *tone_reading(20, band, j)) for j in range(16 * k + 3, 16 * k + 14)]

    def resid(v):
        out = []
        for j, d, coeffs, scale in reads:
            s = [0j] * 32
            for m in (j % 32, (-j) % 32):
                s[m] = (free_chain(v, 2 * math.pi * m / 32) - 1) * coeffs[k][m]
            out.append((real_bin(s, k, j) - d) / scale)
        return out
    best = None
    for _ in range(tries):
        v0 = [rng.uniform(-math.pi, math.pi)]
        for _ in LINKS:
            v0 += [rng.uniform(0.0, 0.9), rng.uniform(-math.pi, math.pi)]
        v, cost = lm_fit(resid, v0, 40)
        if best is None or cost < best[1]:
            best = (v, cost)
    v = best[0]
    # The same link with -a and its turn half a turn on is the same filter, negated.
    turns = [v[0]]
    coefs = []
    for i in range(len(LINKS)):
        a, t = v[1 + 2 * i], v[2 + 2 * i]
        if a < 0:
            a, t = -a, t + math.pi
            turns[0] += math.pi
        coefs.append(a)
        turns.append(t)
    return coefs, turns, math.sqrt(best[1] / len(reads))


def per_subband_line(ks, values):
    """The step per subband of turns read in subbands ks, in units of pi, and how far the
    turns sit from -pi f (k + 0.5)."""
    steps = []
    for a, b, ka, kb in zip(values, values[1:], ks, ks[1:]):
        d = (b - a) / (kb - ka)
        steps.append(math.remainder(d, 2 * math.pi))
    f = (-sum(steps) / len(steps) / math.pi) % 2
    off = max(abs(math.remainder(v + math.pi * f * (k + 0.5), 2 * math.pi))
              for k, v in zip(ks, values))
    return f, off


def whole_readings(nb, ks, offsets=(-6, -4, -1, 1, 3, 5)):
    out = []
    for k in ks:
        for o in offsets:
            j = 16 * k + 8 + o
            out.append((subband_band(nb, k), j, *tone_reading(nb, subband_band(nb, k), j)))
    return out


def misfit(p, nb, reads, xs=None):
    return [(predicted(p, nb, b, j, c, xs or []) - d) / scale for b, j, d, c, scale in reads]


def whole_subbands():
    """The all-pass chain of the whole subbands: explored per subband, then fitted over every
    subband at once."""
    rng = random.Random(4200)
    ks = list(range(3, 9))
    found = [explore(k, rng) for k in ks]
    for k, (coefs, turns, rms) in zip(ks, found):
        say("subband %d alone: misfit %.1e, coefficients %s" % (
            k, rms, " ".join("%.4f" % a for a in coefs)))
    fs = []
    for i in range(1 + len(LINKS)):
        f, off = per_subband_line(ks, [t[1][i] for t in found])
        fs.append(f)
        say("turn %d: %.4f pi per subband, %.1e from -pi f (k + 0.5)" % (i, f, off))
    slopes, starts = [], []
    for i in range(len(LINKS)):
        a = [t[0][i] for t in found]
        n = len(ks)
        mk, ma = sum(ks) / n, sum(a) / n
        b = sum((k - mk) * (v - ma) for k, v in zip(ks, a)) / sum((k - mk) ** 2 for k in ks)
        start = ma + b * (ks[0] - mk)
        starts.append(start)
        slopes.append(-b / start)
    p = dict(f=fs, A=starts, slope=sum(slopes) / len(slopes), tap4=0.0, last_allpass=22,
             delay=14, short_from=35, short=1)
    reads = whole_readings(20, range(3, 23))
    keys = ["f0", "f3", "f4", "f5", "A3", "A4", "A5", "slope"]

    def unpack(v):
        q = dict(p)
        q["f"], q["A"], q["slope"] = v[0:4], v[4:7], v[7]
        return q
    v0 = p["f"] + p["A"] + [p["slope"]]
    v, _ = lm_fit(lambda v: misfit(unpack(v), 20, reads), v0, 60)
    p = unpack(v)
    worst = max(map(abs, misfit(p, 20, reads)))
    say("all subbands 3 to 22, %d tones: misfit %.1e; %s" % (
        len(reads), worst, ", ".join("%s %.10f" % kv for kv in zip(keys, v))))
    reads34 = whole_readings(34, range(6, 23), (-5, -1, 3))
    for first in (5, 3):
        say("34 bands, subbands 6 to 22, coefficients counted from subband %d: misfit %.1e" % (
            first, max(map(abs, misfit(dict(p, first=first), 34, reads34)))))
    return p


def delays(p):
    """The subbands from 23 up within the core's range: the delay that fits them, and where the
    all-pass chain ends."""
    reads = whole_readings(20, range(23, 32), (-5, -3, 1, 3))
    fits = sorted((max(map(abs, misfit(dict(p, delay=d), 20, reads))), d) for d in range(32))
    say("subbands 23 to 31: a delay of %d slots, misfit %.1e; next best %d, %.1e" % (
        fits[0][1], fits[0][0], fits[1][1], fits[1][0]))
    p = dict(p, delay=fits[0][1])
    edge = whole_readings(34, (21, 22, 23), (-5, -3, 1, 3))
    for last in (21, 22, 23):
        say("34 bands, subbands 21 to 23, the chain ending at subband %d: misfit %.1e" % (
            last, max(map(abs, misfit(dict(p, last_allpass=last), 34, edge)))))
    return p


def high_delays(p):
    """Subbands from 32 up are SBR's own, so no core line reaches them alone; a core of random
    lines, the same every frame, fills them, and in a band of whole subbands that all delay
    alike, the output with ICC 7 against ICC 0 is the delay's turn at every bin inside it.
    Noise-like content moves the transient gain a little, so the readings hold to about 1e-3;
    a wrong delay misses by far more."""
    rng = random.Random(4300)
    lines = {i: rng.choice((-1, 1)) for i in range(1020)}
    header = hm.header_at(RATE, start=15, stop=15, nb=1, lb=2, lg=3, interp=1, smooth=1)
    found = {}
    s = 2048 * READ
    for band in (30, 31, 32, 33):
        cores = [core(lines) for _ in range(FRAMES)]
        left7 = decode(stream(cores, isolate(34, band), header, envelope=30))[0][s:s + 2048]
        cores = [core(lines) for _ in range(FRAMES)]
        left0 = decode(stream(cores, isolate(34, None), header, envelope=30))[0][s:s + 2048]
        b7, b0 = sp.fft([complex(v) for v in left7]), sp.fft([complex(v) for v in left0])
        for k in range(30, 64):
            if band != subband_band(34, k):
                continue
            js = range(16 * k + 4, 16 * k + 13)
            fits = sorted((max(abs(b7[j] / b0[j] - cmath.exp(-2j * math.pi * j * d / 32))
                               for j in js), d) for d in range(32))
            found[k] = fits[0][1]
            if k in (30, 33, 34, 35, 36, 40, 41, 63):
                say("subband %d: a delay of %d slots, misfit %.1e; next best %d, %.1e" % (
                    k, fits[0][1], fits[0][0], fits[1][1], fits[1][0]))
    short_from = min(k for k, d in found.items() if d != p["delay"])
    short = found[short_from]
    if any(d != (p["delay"] if k < short_from else short) for k, d in found.items()):
        raise ValueError("delays not in two runs: %r" % found)
    say("subbands 30 to 34 delay %d slots, 35 to 63 delay %d" % (p["delay"], short))
    return dict(p, short_from=short_from, short=short)


# -- Hybrid bands --


def hybrid_tones(nb, band):
    """Tones whose bin a hybrid band of `band` passes, at most 10."""
    mems = [m for m in members(nb) if m[5] == band]
    score = []
    for j in range(2, 90):
        if j % 16 == 0:
            continue
        s = 0.0
        for mem in mems:
            if abs(j - (16 * mem[0] + 8)) < 20:
                for m, weight in ((j % 32, 1.0), ((-j) % 32, 0.3)):
                    s = max(s, weight * abs(hybrid_response(mem, 2 * math.pi * m / 32, 0.0)))
        score.append((s, j))
    picks = []
    for s, j in sorted(score, reverse=True):
        if s > 0.2:
            picks.append(j)
        if len(picks) == 10:
            break
    return sorted(picks)


CANDIDATES = [n / 24 for n in range(-48, 145)]


def with_best_tap4(p, nb, reads, xs):
    """The misfits where the 8-band prototype's tap 4 is free, and that tap: the misfits are
    affine in it, so the best value follows by least squares."""
    r0 = misfit(dict(p, tap4=0.0), nb, reads, xs)
    r1 = misfit(dict(p, tap4=1.0), nb, reads, xs)
    num = sum((b - a).conjugate() * a for a, b in zip(r0, r1)).real
    den = sum(abs(b - a) ** 2 for a, b in zip(r0, r1))
    t = -num / den if den > 1e-30 else 0.0
    return [a + t * (b - a) for a, b in zip(r0, r1)], t


def hybrid_centres(p, nb, free_tap4=False):
    """Each hybrid band's centre, a multiple of 1/24 of a subband from 1 below its subband to 2
    above: each first alone, on the tones it passes most; a pair then over every pair of
    values; then each in turn with the others in place, three times over. With `free_tap4`,
    the 8-band prototype's tap 4 is fitted along."""
    mems = members(nb)
    xs = [None] * len(mems)
    worst = 0.0
    for band in sorted({m[5] for m in mems}):
        idx = [i for i, m in enumerate(mems) if m[5] == band]
        reads = [(band, j, *tone_reading(nb, band, j)) for j in hybrid_tones(nb, band)]

        def errors(rs):
            if free_tap4:
                return with_best_tap4(p, nb, rs, xs)[0]
            return misfit(p, nb, rs, xs)

        def span(mem):
            return [n / 24 for n in range(24 * (mem[0] - 1), 24 * (mem[0] + 2) + 1)]

        def search(i, rs):
            best = None
            for c in span(mems[i]):
                xs[i] = c
                e = sum(abs(v) ** 2 for v in errors(rs))
                if best is None or e < best[0]:
                    best = (e, c)
            xs[i] = best[1]
        for i in idx:
            own = [r for r in reads if abs(hybrid_response(
                mems[i], 2 * math.pi * (r[1] % 32) / 32, 0.0)) > 0.8]
            saved = {k: xs[k] for k in idx if k != i}
            for k in saved:
                xs[k] = None
            search(i, own or reads)
            for k, v in saved.items():
                xs[k] = v
        if len(idx) == 2:
            a, b = idx
            best = None
            for ca in span(mems[a]):
                xs[a] = ca
                search(b, reads)
                e = sum(abs(v) ** 2 for v in errors(reads))
                if best is None or e < best[0]:
                    best = (e, ca, xs[b])
            xs[a], xs[b] = best[1], best[2]
        for _ in range(3):
            for i in idx:
                search(i, reads)
        e = max(map(abs, errors(reads)))
        worst = max(worst, e)
        say("%d bands, band %d: %s, misfit %.1e" % (nb, band, ", ".join(
            "subband %d's %d at %d/24" % (mems[i][0], mems[i][1], round(xs[i] * 24))
            for i in idx), e))
    return xs, worst


def tap4(p, xs):
    """The 8-band prototype's tap 4: it cancels in each pair of hybrid bands that follow one
    band through one filter, but not where the pair's centres differ (bands 0 and 1 of the
    20-band setups)."""
    reads = [(b, j, *tone_reading(20, b, j)) for b in (0, 1) for j in hybrid_tones(20, b)]
    e, t = with_best_tap4(p, 20, reads, xs)
    say("8-band prototype's tap 4: %.10f, misfit %.1e (at 0: %.1e)" % (
        t, max(map(abs, e)), max(map(abs, misfit(dict(p, tap4=0.0), 20, reads, xs)))))
    return dict(p, tap4=t)


# -- Transients, in time --


STEP_FRAMES = 16
STEPS = [180, 180, 150, 0, 180, 165, 180, 0, 0, 170, 150, 180, 160, 0, 175, 180]


def step_cores(lines_range, seed):
    """Cores of random lines in `lines_range`, new each frame, their loudness stepping by
    STEPS (0: a silent frame)."""
    rng = random.Random(seed)
    out = []
    for gg in STEPS:
        lines = {i: rng.choice((-1, 1)) for i in lines_range}
        out.append(core(lines if gg else {}, gg or GG))
    return out


def run_steps(nb, band, lines_range, seed):
    """ffmpeg's left output with ICC 7 in `band` less with ICC 0 everywhere, for stepping
    cores, and the core's subbands at every output slot: analysis slot n is output slot n."""
    def cores():
        return step_cores(lines_range, seed)
    left7 = decode(stream(cores(), isolate(nb, band)))[0]
    left0 = decode(stream(cores(), isolate(nb, None)))[0]
    x = decode(stream_plain(cores()), channels=1)[0]
    got = sbr_patch.analysis(x, range(32 * STEP_FRAMES))
    return [a - b for a, b in zip(left7, left0)], [got[n] for n in range(32 * STEP_FRAMES)]


_TAPS = {}


def synth_taps(t):
    if t not in _TAPS:
        _, s, _, _, beta = sbr_patch.BANK
        _TAPS[t] = [[s[64 * d + j] * cmath.exp(1j * math.pi * (t + 0.5) * (64 * d + j + beta) / 64)
                     for j in range(64)] for d in range(10)]
    return _TAPS[t]


def slot_vectors(seq, t):
    """Each slot's share of the real output of subband t carrying seq: (first sample, 640
    samples)."""
    taps = synth_taps(t)
    out = []
    for n, v in enumerate(seq):
        out.append((64 * n, [(v * taps[d][j]).real for d in range(10) for j in range(64)]))
    return out


def gains(power, a, b, g):
    """The transient gain at each slot from the band's power: a peak that decays by a per
    slot, the peak's excess over the power and the power both smoothed by b, the gain the
    smoothed power over g times the smoothed excess where that is the smaller."""
    peak = excess = smooth = 0.0
    out = []
    for e in power:
        peak = max(a * peak, e)
        excess += b * (peak - e - excess)
        smooth += b * (e - smooth)
        out.append(smooth / (g * excess) if g * excess > smooth else 1.0)
    return out


def allpass(p, nb, k, seq):
    """Whole subband k's filter run over seq from silence, in time."""
    if k > p["last_allpass"]:
        d = p["delay"] if k < p["short_from"] else p["short"]
        return [0j] * d + seq[:len(seq) - d]
    return run_chain(p, k + 0.5, 1 - p["slope"] * (k - first_whole(nb)), seq)


def run_chain(p, x, decay, seq):
    c = -math.pi * x
    y = [0j] * PRE + [v * cmath.exp(1j * c * p["f"][0]) for v in seq[:len(seq) - PRE]]
    for m, a0, f in zip(LINKS, p["A"], p["f"][1:]):
        a, q = a0 * decay, cmath.exp(1j * c * f)
        w = [0j] * len(y)
        out = [0j] * len(y)
        for n, v in enumerate(y):
            back = w[n - m] if n >= m else 0j
            w[n] = v + a * q * back
            out[n] = q * back - a * w[n]
        y = out
    return y


def compare(delta, parts, span):
    """The largest misfit over samples `span` of sum(g[n] * slot vectors) against delta,
    against delta's peak. parts: (per-slot weights, slot vectors) pairs."""
    out = [0.0] * len(delta)
    for weights, vecs in parts:
        for wgt, (start, vec) in zip(weights, vecs):
            if wgt and start < span.stop:
                for i, v in enumerate(vec):
                    if start + i < len(out):
                        out[start + i] += wgt * v
    peak = max(abs(delta[i]) for i in span)
    return max(abs(out[i] - delta[i]) for i in span) / peak


SPAN = range(2048 * 2, 2048 * (STEP_FRAMES - 1))


def transients(p):
    """The transient gain's constants from one band of one subband (subband 8, band 13 of the
    20-band setups) under stepping loudness; then where the gain applies."""
    k = 8
    delta, z = run_steps(20, 13, range(2 * 16 * k + 4, 2 * 16 * (k + 1) - 4), 4400)
    seq = [s[k] for s in z]
    power = [abs(v) ** 2 for v in seq]
    filtered = slot_vectors(allpass(p, 20, k, seq), k)
    minus = (([-1.0] * len(seq)), slot_vectors(seq, k))

    def miss(v):
        return compare(delta, [(gains(power, *v), filtered), minus], SPAN)
    say("transients: with no gain, misfit %.1e" % miss((0.0, 0.5, 1e9)))
    best = min(((miss((a, b, g)), (a, b, g)) for a in (0.5, 0.6, 0.7, 0.8, 0.9)
                for b in (0.1, 0.2, 0.3, 0.4) for g in (1.0, 1.5, 2.0, 3.0)), key=lambda t: t[0])

    def resid(v):
        g = gains(power, *v)
        out = [0.0] * len(delta)
        for weights, vecs in ((g, filtered), minus):
            for wgt, (start, vec) in zip(weights, vecs):
                for i, x in enumerate(vec):
                    if start + i < len(out):
                        out[start + i] += wgt * x
        return [complex(out[i] - delta[i]) for i in SPAN]
    v, _ = lm_fit(resid, list(best[1]), 30, 1e-6)
    say("transients: decay %.10f, smoothing %.10f, ratio %.10f, misfit %.1e" % (
        v[0], v[1], v[2], miss(v)))
    before = slot_vectors(allpass(p, 20, k, [g * s for g, s in zip(gains(power, *v), seq)]), k)
    say("the gain applied before the filter instead: misfit %.1e" % compare(
        delta, [([1.0] * len(seq), before), minus], SPAN))
    return dict(p, decay=v[0], smoothing=v[1], ratio=v[2])


def hybrid_signal(p, mem, seq):
    """A hybrid band's signal from its subband's: the turned prototype over 6 slots either
    side, in time."""
    k, q, Q, proto, kind, _ = mem
    taps = list(PROTOTYPES[PROTO_INDEX[proto]])
    if proto == "P8":
        taps[4] = p["tap4"]
    g = {d: taps[abs(d)] * hm.turn(Q, q, kind, d) for d in range(-6, 7)}
    n = len(seq)
    return [sum(g[d] * seq[i - d] for d in g if 0 <= i - d < n) for i in range(n)]


def grouped(p, nb, z, groups, xs):
    """The isolated band's share of the output, per slot vectors: each unit (a sum of hybrid
    bands, ("h", [indices]), or a whole subband, ("s", k)) through its filter, scaled by the
    gain of its group's power, less itself. groups: lists of units."""
    mems = members(nb)
    parts = []
    for units in groups:
        sigs = []
        for kind, which in units:
            if kind == "h":
                hs = [hybrid_signal(p, mems[i], [s[mems[i][0]] for s in z]) for i in which]
                sig = [sum(v) for v in zip(*hs)]
                sigs.append((mems[which[0]][0], sig,
                             run_chain(p, xs[which[0]], 1.0, sig)))
            else:
                sig = [s[which] for s in z]
                sigs.append((which, sig, allpass(p, nb, which, sig)))
        power = [sum(abs(s[1][n]) ** 2 for s in sigs) for n in range(len(z))]
        g = gains(power, p["decay"], p["smoothing"], p["ratio"])
        for k, sig, out in sigs:
            parts.append((g, slot_vectors(out, k)))
            parts.append(([-1.0] * len(z), slot_vectors(sig, k)))
    return parts


def power_groups(p, xs20, xs34):
    """Which signals share a transient gain: in the 20-band split, a pair of hybrid bands that
    follow one band through one filter as their sum; in the 10-band setups, the 20 bands'
    groups; in the 34-band setups, the 34 bands'."""
    delta, z = run_steps(20, 3, range(22, 32), 4500)
    for name, groups in (("summed first", [[("h", [3, 4])]]),
                         ("each alone", [[("h", [3]), ("h", [4])]])):
        say("20 bands, band 3's two hybrid bands, power %s: misfit %.1e" % (
            name, compare(delta, grouped(p, 20, z, groups, xs20), SPAN)))
    delta, z = run_steps(10, 7, range(2 * 16 * 9 + 4, 2 * 16 * 14 - 4), 4600)
    for name, groups in (("in the 20 bands' groups", [[("s", 9), ("s", 10)],
                                                       [("s", 11), ("s", 12), ("s", 13)]]),
                         ("in the 10 bands' group", [[("s", k) for k in range(9, 14)]])):
        say("10 bands, band 7 (subbands 9 to 13), power %s: misfit %.1e" % (
            name, compare(delta, grouped(p, 10, z, groups, xs20), SPAN)))
    delta, z = run_steps(34, 23, range(2 * 16 * 13 + 4, 2 * 16 * 15 - 4), 4700)
    for name, groups in (("in the 34 bands' group", [[("s", 13), ("s", 14)]]),
                         ("in the 20 bands' groups", [[("s", 13)], [("s", 14)]])):
        say("34 bands, band 23 (subbands 13 and 14), power %s: misfit %.1e" % (
            name, compare(delta, grouped(p, 34, z, groups, xs34), SPAN)))


def alternatives(p):
    """Chains a little different from the one found, refitted: each should miss by far more."""
    global PRE, LINKS
    reads = whole_readings(20, range(3, 23), (-6, -1, 3))
    found = (PRE, LINKS)
    for pre, links in ((1, (3, 4, 5)), (3, (3, 4, 5)), (2, (2, 3, 4)), (2, (4, 5, 6)),
                       (2, (3, 5, 4))):
        PRE, LINKS = pre, links

        def unpack(v):
            return dict(p, f=v[0:4], A=v[4:7], slope=v[7])
        v, _ = lm_fit(lambda v: misfit(unpack(v), 20, reads),
                      list(p["f"]) + list(p["A"]) + [p["slope"]], 30)
        say("a delay of %d, links of %s slots, refitted: misfit %.1e" % (
            pre, "/".join(map(str, links)), max(map(abs, misfit(unpack(v), 20, reads)))))
    PRE, LINKS = found


def rust_table(p, xs20, xs34):
    out = ["//! How parametric stereo decorrelates the mono signal: the all-pass chain of each",
           "//! hybrid band and low subband, the delays above it, and the transient gain. Measured",
           "//! from ffmpeg's decoder by `ps_decorrelate_measure.py`, which wrote this file",
           "//! (`docs/observations/aac-ps-decorrelate.md`).", "",
           "/// The delay, in slots, before the all-pass links.",
           "pub const PS_DECORRELATE_DELAY: usize = %d;" % PRE, "",
           "/// The turn of that delay, in units of -pi per subband of the centre's frequency.",
           "pub const PS_DECORRELATE_TURN: f64 = %.10f;" % p["f"][0], "",
           "/// Each all-pass link: its delay in slots, its coefficient in the lowest subband that",
           "/// isn't split (and in every hybrid band), and its turn, in units of -pi per subband",
           "/// of the centre's frequency.",
           "pub static PS_DECORRELATE_LINKS: [(usize, f64, f64); %d] = [" % len(LINKS)]
    for m, a, f in zip(LINKS, p["A"], p["f"][1:]):
        out.append("    (%d, %.10f, %.10f)," % (m, a, f))
    out += ["];", "",
            "/// The share of the links' coefficients lost per subband above the lowest one that",
            "/// isn't split.",
            "pub const PS_DECORRELATE_SLOPE: f64 = %.10f;" % p["slope"], "",
            "/// The last subband the all-pass chain runs in.",
            "pub const PS_DECORRELATE_LAST_ALLPASS: usize = %d;" % p["last_allpass"], "",
            "/// The delay, in slots, of the subbands above the chain, up to `PS_DECORRELATE_SHORT_FROM`.",
            "pub const PS_DECORRELATE_LONG: usize = %d;" % p["delay"], "",
            "/// The first subband with the short delay.",
            "pub const PS_DECORRELATE_SHORT_FROM: usize = %d;" % p["short_from"], "",
            "/// The short delay, in slots.",
            "pub const PS_DECORRELATE_SHORT: usize = %d;" % p["short"], ""]
    for nb, xs in ((20, xs20), (34, xs34)):
        out.append("/// Each hybrid band's centre in the %s-band split, in 24ths of a subband, in the "
                   "split's" % ("10- and 20" if nb == 20 else "34"))
        out.append("/// order.")
        out.append("#[rustfmt::skip]")
        out.append("pub static PS_DECORRELATE_CENTRES_%d: [i16; %d] = %s;" % (
            nb, len(xs), [round(x * 24) for x in xs]))
        out.append("")
    out += ["/// Tap 4 of the 8-band hybrid prototype, which `PS_HYBRID_PROTOTYPES` holds as 0:",
            "/// only bands that pair it with different filters show it.",
            "pub const PS_HYBRID_P8_TAP_4: f64 = %.10f;" % p["tap4"], "",
            "/// The transient gain's peak decay per slot, its smoothing, and the ratio of the",
            "/// smoothed peak excess to the smoothed power past which it gains less than 1.",
            "pub const PS_TRANSIENT: (f64, f64, f64) = (%.10f, %.10f, %.10f);" % (
                p["decay"], p["smoothing"], p["ratio"])]
    with open(os.path.join(HERE, "ps_decorrelate.rs"), "w") as f:
        f.write("\n".join(out) + "\n")


TEST_FRAMES = 6
COMPARED = range(2, TEST_FRAMES - 1)
TEST_HEADER = dict(start=15, stop=15, nb=1, lb=2, lg=3, interp=1, smooth=1)
TEST_GAINS = [150, 150, 125, 150, 140, 150]


def test_files():
    """The decorrelation tests' files: frames without parametric stereo, a 16000 Hz core of
    random lines drawn per frame at stepping loudness, SBR reaching subband 63; for 10, 20 and
    34 bands, the same frames with ICC 7 in every band, and ffmpeg's left output for them in
    the frames the tests compare (the right is its negative)."""
    header = hm.header_at(RATE, **TEST_HEADER)

    def cores():
        rng = random.Random(4800)
        return [core({i: rng.choice((-1, 1)) for i in range(1020)}, gg) for gg in TEST_GAINS]
    data = stream(cores(), None, header, envelope=30, noise=20)
    with open(os.path.join(FILES, "ps-decorrelate-mono.aac"), "wb") as f:
        f.write(data)
    for nb in (10, 20, 34):
        data = stream(cores(), icc(nb, [7] * nb), header, envelope=30, noise=20)
        with open(os.path.join(FILES, "ps-decorrelate-%d.aac" % nb), "wb") as f:
            f.write(data)
        left, right = decode(data)
        span = range(2048 * COMPARED.start, 2048 * COMPARED.stop)
        say("%d bands: left plus right at most %.1e of the left's peak" % (
            nb, max(abs(left[i] + right[i]) for i in span) / max(abs(left[i]) for i in span)))
        with open(os.path.join(FILES, "ps-decorrelate-%d-ffmpeg.f32" % nb), "wb") as f:
            f.write(array.array("f", (left[i] for i in span)).tobytes())


def premise():
    """What isolating a band rests on: ICC 0 everywhere gives the mono output, and ICC 7
    everywhere gives a left channel that is the right's negative."""
    s = range(2048 * 2, 2048 * (FRAMES - 1))
    mono = decode(stream(tone(100), None))[0]
    zero = decode(stream(tone(100), isolate(20, None)))[0]
    say("ICC 0 everywhere against no parametric stereo: %.1e of the peak" % (
        max(abs(zero[i] - mono[i]) for i in s) / max(abs(mono[i]) for i in s)))
    left, right = decode(stream(tone(100), icc(20, [7] * 20)))
    say("ICC 7 everywhere: left plus right %.1e of the left's peak" % (
        max(abs(left[i] + right[i]) for i in s) / max(abs(left[i]) for i in s)))


def main():
    premise()
    p = whole_subbands()
    alternatives(p)
    p = delays(p)
    p = high_delays(p)
    xs20, _ = hybrid_centres(p, 20, free_tap4=True)
    p = tap4(p, xs20)
    xs34, worst = hybrid_centres(p, 34)
    p = transients(p)
    power_groups(p, xs20, xs34)
    rust_table(p, xs20, xs34)
    test_files()
    say("wrote ps_decorrelate.rs and the test files")


if __name__ == "__main__":
    main()
