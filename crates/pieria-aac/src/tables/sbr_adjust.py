"""Reads the gain SBR gives each subband of its range, for one header and one set of envelope
values, from crafted frames (docs/observations/aac-sbr-adjust.md). Used by
sbr_adjust_measure.py; standard library only.

The core is the same lines of random sign in every frame, so after a few frames the decoders'
output repeats every frame. The high band alone comes from two decodes whose envelopes differ
by 10 steps of 1.5 dB (sbr_qmf_measure.py). Within one repeat, each target subband of the high
band is its source subband's sequence (aac-sbr-patches.md), scaled by one gain per envelope,
passed through the synthesis bank: a known signal for each (target, envelope) pair. The gains
are what weights those signals to the high band, solved by least squares over the frequency
bins of one repeat, where each signal is confined to a few subbands' width.
"""

import cmath
import math
import random

import sbr_freq_measure as bands
import sbr_patch
import sbr_patch_measure as pm
import sbr_probe as sp
from sbr_syntax import BOOKS

FRAMES = 8
READ = 6           # the output frame read: the decoders repeat themselves by then
STEPS = 10         # the second decode's envelopes are this many 1.5 dB steps higher
SCALE = 2 ** 2.5   # ... which scales the high band by this much
SEED = 4000
GOAL = [0, 0, 0, 21, 23, 32, 43, 46, 64, 64, 64, 64, 0]
CODE = {k: {v: c for c, v in book.items()} for k, book in BOOKS.items()}
# AudioToolbox's output starts this many samples later than ffmpeg's (aac-sbr-qmf.md).
SHIFT = {"aac": 0, "at": 962}


class Header:
    """One SBR header's fields, and the tables the measured rules give for it."""

    def __init__(self, rate, start, stop, xover=0, fs=2, alter=1, lb=2, lg=3, interp=1,
                 smooth=1):
        self.rate, self.lb, self.lg, self.interp, self.smooth = rate, lb, lg, interp, smooth
        self.key = (rate, start, stop, xover, fs, alter)
        tables = pm.high_table(rate, start, stop, xover, fs, alter)
        if tables is None:
            raise ValueError("the bands rules refuse this header")
        whole, self.high = tables
        self.low = bands.halve(self.high)
        self.kx, self.k2 = self.high[0], self.high[-1]
        made = pm.patches(whole, self.kx, GOAL[rate])
        if made is None or len(made) > 6:
            raise ValueError("ffmpeg refuses this header's copies")
        self.copies = pm.kept(made)
        self.source = pm.source_map(self.copies)
        self.bits = sp.header(amp=1, start=start, stop=stop, xover=xover,
                              extra1=(fs, alter, 0), extra2=(lb, lg, interp, smooth))

    def edges(self, freq_res):
        return self.high if freq_res else self.low


def envelope_bits(values, amp):
    """An envelope coded across frequency: the first value whole (7 bits in 1.5 dB steps, 6 in
    3 dB steps), then each step to the next band."""
    first = format(values[0], "07b" if amp == 0 else "06b")
    return first + "".join(CODE[("envelope", amp, "f")][b - a]
                           for a, b in zip(values, values[1:]))


def payload(header, envelopes, freq_res, rise=0):
    """SBR data for a FIXFIX grid of the given envelopes (each a list of band values, all
    raised by `rise` 1.5 dB steps), one noise band of floor 30 (the least noise ffmpeg
    takes) per noise envelope, inverse filtering off. One envelope is coded in 1.5 dB steps,
    more in 3 dB."""
    n = len(envelopes)
    amp = 0 if n == 1 else 1
    noises = 1 if n == 1 else 2
    step = rise if amp == 0 else rise // 2
    env = "".join(envelope_bits([v + step for v in e], amp) for e in envelopes)
    return sp.single(sp.fixfix(n, freq_res), "0" * (n + noises), "00",
                     env, format(30, "05b") * noises)


def stream(header, data, sbr=True):
    """FRAMES frames, every core the same; with `sbr`, each with the SBR data."""
    out = []
    for i in range(FRAMES):
        x = sp.core(SEED, rate_index=header.rate, top=1024)
        if sbr:
            sp.fill(x, (header.bits if i == 0 else "0") + data)
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), header.rate))
    return b"".join(out)


_SLOTS = {}


def core_slots(header):
    """The core's 32 subbands in each of the 32 slots of one frame, once it repeats."""
    if header.rate not in _SLOTS:
        x = sp.decode(stream(header, "", sbr=False), "aac", channels=1)[0]
        got = sbr_patch.analysis(x, range(32 * (READ - 1), 32 * READ))
        _SLOTS[header.rate] = [got[32 * (READ - 1) + l] for l in range(32)]
    return _SLOTS[header.rate]


def energy(header, t, seg):
    """The mean energy of target t's source over slots seg (a range within a frame)."""
    xs = core_slots(header)
    return sum(abs(xs[l][header.source[t]]) ** 2 for l in seg) / len(seg)


_BASIS = {}


def synthesis(seq, t):
    """One repeat of the synthesis bank's output for subband t carrying the repeating
    sequence seq (32 slots), as complex samples whose real part is the output; then its
    frequency bins."""
    _, s, _, _, beta = sbr_patch.BANK
    taps = [[s[64 * d + j] * cmath.exp(1j * math.pi * (t + 0.5) * (64 * d + j + beta) / 64)
             for j in range(64)] for d in range(10)]
    out = []
    for l in range(32):
        row = [0j] * 64
        for d in range(10):
            v = seq[(l - d) % 32]
            if v:
                row = [r + v * w for r, w in zip(row, taps[d])]
        out.extend(row)
    return sp.fft(out)


def basis(header, t, seg, weights=None):
    """The frequency bins of target t's source over slots seg, through the synthesis bank;
    `weights` scales each slot."""
    key = (header.rate, t, header.source[t], tuple(seg), weights)
    if key not in _BASIS:
        xs = core_slots(header)
        seq = [0j] * 32
        for l in seg:
            seq[l] = xs[l][header.source[t]] * (weights[l] if weights else 1.0)
        bins = synthesis(seq, t)
        peak = max(abs(v) for v in bins[1:1024])
        _BASIS[key] = {k: v for k, v in enumerate(bins[1:1024], 1) if abs(v) > 1e-9 * peak}
    return _BASIS[key]


def high_band(header, data_a, data_b, decoder):
    """One repeat of the high band alone, from two decodes; None if a decoder refused or the
    high band is silent."""
    ya = sp.decode(stream(header, data_a), decoder)
    yb = sp.decode(stream(header, data_b), decoder)
    if not ya or not yb:
        return None
    start = 2048 * READ - SHIFT[decoder]
    a, b = ya[0][start:start + 2048], yb[0][start:start + 2048]
    if len(a) < 2048 or len(b) < 2048:
        return None
    y = [(q - p) / (SCALE - 1) for p, q in zip(a, b)]
    return y if any(y) else None


def solve(rows, rhs):
    """Gaussian elimination with partial pivoting, complex."""
    n = len(rows)
    m = [list(r) + [v] for r, v in zip(rows, rhs)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: abs(m[r][c]))
        m[c], m[p] = m[p], m[c]
        if abs(m[c][c]) == 0:
            raise ValueError("singular")
        for r in range(c + 1, n):
            f = m[r][c] / m[c][c]
            if f:
                m[r] = [a - f * b for a, b in zip(m[r], m[c])]
    out = [0j] * n
    for c in range(n - 1, -1, -1):
        out[c] = (m[c][n] - sum(m[c][k] * out[k] for k in range(c + 1, n))) / m[c][c]
    return out


def fit(columns, y):
    """Least squares weights of the columns (dicts of bins) for the high band y (one repeat
    of samples), over the positive-frequency bins, where the real output's bins are half
    the complex signals'. Returns the weights and the largest misfit against the peak bin."""
    yb = sp.fft([complex(v) for v in y])
    n = len(columns)
    gram = [[0j] * n for _ in range(n)]
    rhs = [0j] * n
    for i, a in enumerate(columns):
        rhs[i] = sum(v.conjugate() * yb[k] for k, v in a.items()) / 2
        for j in range(i, n):
            b = columns[j]
            small, big = (a, b) if len(a) < len(b) else (b, a)
            g = sum(small[k].conjugate() * big[k] if small is a else
                    big[k].conjugate() * small[k] for k in small if k in big) / 4
            gram[i][j], gram[j][i] = g, g.conjugate()
    w = solve(gram, rhs)
    model = [0j] * 1024
    for wi, a in zip(w, columns):
        for k, v in a.items():
            model[k] += wi * v / 2
    peak = max(abs(yb[k]) for k in range(1, 1024))
    return w, max(abs(model[k] - yb[k]) for k in range(1, 1024)) / peak


def gains(header, envelopes, freq_res, decoder="aac"):
    """The gain of each copied target in each envelope, read from the decoder's output:
    ({(t, envelope): complex gain}, largest misfit), or None if the decoder refused."""
    y = high_band(header, payload(header, envelopes, freq_res),
                  payload(header, envelopes, freq_res, STEPS), decoder)
    if y is None:
        return None
    segs = segments(len(envelopes))
    keys = [(t, i) for t in sorted(header.source) for i in range(len(segs))]
    w, misfit = fit([basis(header, t, segs[i]) for t, i in keys], y)
    return dict(zip(keys, w)), misfit


def segments(n):
    """The slots of each of n FIXFIX envelopes (aac-sbr-adjust.md, "Where envelopes start")."""
    return [range(32 * i // n, 32 * (i + 1) // n) for i in range(n)]


def reference(value, amp):
    """The energy an envelope value asks for: 2^(v/2 - 31) in 1.5 dB steps, 2^(v - 31) in 3."""
    return 2.0 ** (value / 2 - 31) if amp == 0 else 2.0 ** (value - 31)


def random_values(header, freq_res, rng, low=20, high=36):
    return [rng.randint(low, high) for _ in range(len(header.edges(freq_res)) - 1)]


def band_of(edges, t):
    return max(i for i in range(len(edges) - 1) if edges[i] <= t)


def rng_for(key):
    return random.Random(sum(v * 31 ** i for i, v in enumerate(key)))
