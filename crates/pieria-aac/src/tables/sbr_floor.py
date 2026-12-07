"""Reads SBR's noise from crafted frames (docs/observations/aac-sbr-noise.md). Used by
sbr_floor_measure.py; standard library only.

SBR's noise doesn't depend on the core. Decoding a stream and the same stream with every line
of the core negated gives y1 = L + H + N and y2 = -L - H + N, the low band L, the copies H and
the noise N: (y1 + y2) / 2 is the noise alone, exactly, and (y1 - y2) / 2 the rest.

Through the synthesis bank (sbr_qmf_measure.py), a complex value c in subband t at slot l adds
Re(c K_t(m)) to output sample 64 l + m, m below 640, K_t the bank's taps for t. So the noise's
values in a few subbands are what weights those taps to the output: least squares, banded,
since each slot reaches only the next nine.
"""

import cmath
import math
import random

import sbr_adjust as A
import sbr_freq_measure as bands
import sbr_patch
import sbr_probe as sp
from probe import Bits, ics_long, section
from sbr_syntax import BOOKS
from syntax import BANDS

PER_OCTAVE = [0.25, 1.0, 2.0, 3.0]  # noise floor bands an octave, by noise_bands (sbr_frequencies.rs)
CODE = {k: {v: c for c, v in book.items()} for k, book in BOOKS.items()}
SEED = 3000
AT_SHIFT = 962  # AudioToolbox's output starts this many samples later (aac-sbr-qmf.md)


class Setup(A.Header):
    """An SBR header with its noise floor bands; the fields as sbr_adjust.Header's, plus
    noise_bands `nb`."""

    def __init__(self, rate=6, start=8, stop=8, nb=0, xover=0, fs=2, alter=1, lb=0, lg=3,
                 interp=1, smooth=1):
        super().__init__(rate, start, stop, xover, fs, alter, lb, lg, interp, smooth)
        self.nb = nb
        self.noise = bands.noise_edges(self.low, self.kx, self.k2, PER_OCTAVE[nb])
        self.bits = sp.header(amp=1, start=start, stop=stop, xover=xover,
                              extra1=(fs, alter, nb), extra2=(lb, lg, interp, smooth))
        self.width = self.k2 - self.kx


def payload(h, envelopes, freq_res, floors, harm=None):
    """SBR data for a FIXFIX grid of the given envelopes (lists of band values; one envelope
    is coded in 1.5 dB steps, more in 3 dB), noise floors (a list of values per noise band
    for each noise envelope: one with one envelope, else two), inverse filtering off."""
    n = len(envelopes)
    amp = 0 if n == 1 else 1
    env = "".join(A.envelope_bits(e, amp) for e in envelopes)
    noise = "".join(format(q[0], "05b") + "".join(CODE[("noise", 1, "f")][b - a]
                                                   for a, b in zip(q, q[1:])) for q in floors)
    return sp.single(sp.fixfix(n, freq_res), "0" * (n + len(floors)), "00" * len(floors[0]),
                     env, noise, harm)


def core(seed, rate, gg=140, negate=False):
    """sbr_probe.core's lines over the whole spectrum, with every sign flipped if `negate`."""
    edges = BANDS["LONG"][rate]
    max_sfb = max(i for i, e in enumerate(edges) if e <= 1024)
    rng = random.Random(seed)
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, max_sfb)
    section(x, 1, max_sfb)
    for _ in range(max_sfb):
        x.raw(sp.SF_ZERO)
    x.raw("000")
    for _ in range(edges[max_sfb] // 4):
        v = tuple(rng.choice((-1, 1)) for _ in range(4))
        x.raw(sp.BOOK1[tuple(-a for a in v) if negate else v])
    return x


def stream(rate, data, frames, gg=140, negate=False, same=False):
    """ADTS frames with SBR data data(i) (all its bits, header flag first; no fill element if
    data is None); every frame's core new from its own seed, or with `same` the one core
    sbr_adjust.py repeats."""
    out = []
    for i in range(frames):
        x = core(A.SEED if same else SEED + i, rate, gg, negate)
        if data is not None:
            sp.fill(x, data(i))
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), rate))
    return b"".join(out)


def parts(rate, data, frames, decoder="aac", gg=140, same=False):
    """(low band and copies, noise) of a stream, from it and its negated twin; None if the
    decoder refused. AudioToolbox's output is moved to line up with ffmpeg's, its first
    samples zero."""
    ys = []
    for negate in (False, True):
        y = sp.decode(stream(rate, data, frames, gg, negate, same), decoder)
        if not y:
            return None
        y = y[0]
        if decoder == "at":
            y = ([0.0] * AT_SHIFT + y)[:len(y)]
        ys.append(y)
    return [(a - b) / 2 for a, b in zip(*ys)], [(a + b) / 2 for a, b in zip(*ys)]


def plain(h, data, frames):
    """Every frame's data with the header in the first."""
    return lambda i: (h.bits if i == 0 else "0") + data(i)


# -- The synthesis bank's taps, and signals made of them. --

_K = {}


def taps(t):
    """K_t(m), m below 640."""
    if t not in _K:
        _, s, _, _, beta = sbr_patch.BANK
        _K[t] = [s[m] * cmath.exp(1j * math.pi * (t + 0.5) * (m + beta) / 64)
                 for m in range(640)]
    return _K[t]


def signal(values, n):
    """The output, n samples from the stream's start, of complex values {(t, l): c}."""
    out = [0.0] * n
    for (t, l), c in values.items():
        k = taps(t)
        base = 64 * l
        for m in range(max(0, -base), min(640, n - base)):
            out[base + m] += (c * k[m]).real
    return out


def solve(gram, rhs):
    """Gaussian elimination with partial pivoting, real."""
    n = len(rhs)
    m = [list(r) + [v] for r, v in zip(gram, rhs)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: abs(m[r][c]))
        m[c], m[p] = m[p], m[c]
        for r in range(c + 1, n):
            f = m[r][c] / m[c][c]
            if f:
                m[r] = [a - f * b for a, b in zip(m[r], m[c])]
    out = [0.0] * n
    for c in range(n - 1, -1, -1):
        out[c] = (m[c][n] - sum(m[c][k] * out[k] for k in range(c + 1, n))) / m[c][c]
    return out


def weights(columns, y, lo, hi):
    """Least squares weights of real columns (lists as long as y) for y[lo:hi], and the largest
    misfit against y's peak there."""
    cs = [c[lo:hi] for c in columns]
    ys = y[lo:hi]
    gram = [[sum(a * b for a, b in zip(ci, cj)) for cj in cs] for ci in cs]
    w = solve(gram, [sum(a * b for a, b in zip(ci, ys)) for ci in cs])
    model = [sum(wi * c[k] for wi, c in zip(w, cs)) for k in range(hi - lo)]
    return w, max(abs(a - b) for a, b in zip(model, ys)) / max(abs(v) for v in ys)


def fit_table(h, y, subbands, n_slots, level):
    """The 512-entry noise table that, read by `index` from the stream's start at `level` in
    each of `subbands`, best gives the output y over its first 64 n_slots samples (nothing
    comes before slot 0): least squares over the table's 1024 real and imaginary parts."""
    n = 64 * n_slots
    cols = {}

    def column(t, part):
        if (t, part) not in cols:
            cols[(t, part)] = [(v if part == 0 else 1j * v).real * level for v in taps(t)]
        return cols[(t, part)]

    cache = {}

    def inner(ta, pa, la, tb, pb, lb):
        d = lb - la
        cut = min(640, n - 64 * la)
        key = (ta, pa, tb, pb, d, cut)
        if key not in cache:
            u, v = column(ta, pa), column(tb, pb)
            cache[key] = sum(u[m] * v[m - 64 * d] for m in range(64 * d, cut))
        return cache[key]

    gram = [[0.0] * 1024 for _ in range(1024)]
    rhs = [0.0] * 1024
    for la in range(n_slots):
        for ta in subbands:
            ja = index(h, ta, la)
            for pa in (0, 1):
                u = column(ta, pa)
                rhs[2 * ja + pa] += sum(u[m] * y[64 * la + m]
                                        for m in range(min(640, n - 64 * la)))
                for lb in range(la, min(n_slots, la + 10)):
                    for tb in subbands:
                        jb = index(h, tb, lb)
                        for pb in (0, 1):
                            if (lb, tb, pb) < (la, ta, pa):
                                continue
                            g = inner(ta, pa, la, tb, pb, lb)
                            gram[2 * ja + pa][2 * jb + pb] += g
                            if (lb, tb, pb) != (la, ta, pa):
                                gram[2 * jb + pb][2 * ja + pa] += g
    w = solve(gram, rhs)
    return [complex(w[2 * j], w[2 * j + 1]) for j in range(512)]


# -- The noise model. --

def index(h, t, l, origin=0):
    """Where subband t at slot l (counted from `origin`, the stream's start or the last
    reset) reads the noise table: each slot moves on by the range's width."""
    return (h.width * (l - origin) + t - h.kx) % 512


def noise_column(h, table, ts, slots, n, origin=0):
    """The output of unit-level noise in subbands ts over the slots given."""
    return signal({(t, l): table[index(h, t, l, origin)] for t in ts for l in slots}, n)


def band_of(edges, t):
    return max(i for i in range(len(edges) - 1) if edges[i] <= t)


def ratio(q):
    """Q for noise floor value q (aac-sbr-noise.md)."""
    return 2.0 ** (6 - q)


def core_energy(h, gg, slots):
    """The mean energy of each copied target's source over slots of one frame, for the
    repeating core at global gain gg."""
    if gg == 140:
        xs = A.core_slots(h)
    else:
        x = sp.decode(stream(h.rate, None, A.FRAMES, gg, same=True), "aac",
                      channels=1)[0]
        got = sbr_patch.analysis(x, range(32 * (A.READ - 1), 32 * A.READ))
        xs = [got[32 * (A.READ - 1) + l] for l in range(32)]
    return {t: sum(abs(xs[l][h.source[t]]) ** 2 for l in slots) / len(slots) for t in h.source}
