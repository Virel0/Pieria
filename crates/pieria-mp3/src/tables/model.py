"""The synthesis model the measuring scripts read line values through: the inverse MDCT and the
cosine-modulated filter bank, with the window and alias coefficients measure_synthesis.py wrote
to synthesis.rs. docs/observations/mp3-synthesis.md records how each was measured. Standard
library only."""

import math
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
WINDOW = 2304


def read_synthesis():
    text = open(os.path.join(HERE, "synthesis.rs")).read()
    body = text.split("SYNTHESIS_WINDOW", 1)[1].split("= [", 1)[1].split("];", 1)[0]
    taps = [int(x) / 65536 for x in re.findall(r"-?\d+", body)]
    body = text.split("ALIAS", 1)[1].split("= [", 1)[1].split("];", 1)[0]
    alias = [float(x) for x in re.findall(r"-?\d+\.\d+", body)]
    assert len(taps) == 512 and len(alias) == 8
    return taps, alias


def mdct_basis(m, n):
    """Inverse MDCT of coefficient m over 2n outputs."""
    return [math.cos(math.pi / (4 * n) * (2 * t + 1 + n) * (2 * m + 1)) for t in range(2 * n)]


def sine(n):
    return [math.sin(math.pi / n * (t + 0.5)) for t in range(n)]


def long_window(block_type):
    """The 36-sample window of each long block type (mp3-synthesis.md)."""
    rise, short = sine(36), sine(12)
    if block_type == 1:
        return rise[:18] + [1.0] * 6 + short[6:] + [0.0] * 6
    if block_type == 3:
        return [0.0] * 6 + short[:6] + [1.0] * 6 + rise[18:]
    return rise


class Model:
    def __init__(self, taps=None):
        if taps is None:
            taps, self.alias = read_synthesis()
        self.taps = taps
        self.cache = {}

    def subband_response(self, s):
        """PCM of one subband sample of 1 in subband s at slot 0."""
        if s not in self.cache:
            self.cache[s] = [self.taps[n] * math.cos(math.pi / 32 * (s + 0.5) * (n + 16))
                             for n in range(512)]
        return self.cache[s]

    def synth(self, slots, out=None):
        """slots: {subband: [sample per slot]} -> WINDOW samples."""
        out = out if out is not None else [0.0] * (WINDOW + 512)
        for s, seq in slots.items():
            g = self.subband_response(s)
            for t, v in enumerate(seq):
                if v:
                    base = 32 * t
                    for n in range(512):
                        out[base + n] += v * g[n]
        return out[:WINDOW]

    def granule(self, spectrum, block_type=0, mixed=False, short_widths=None):
        """PCM of one granule's 576 dequantized lines (in the decoders' order), the granules
        before and after silent. Short blocks store their lines band by band, each band's
        three windows in turn (`short_widths`, mp3-synthesis.md)."""
        slots = {}
        order = short_order(short_widths, 36 if mixed else 0) if block_type == 2 else {}
        lines = list(spectrum)
        long_subbands = 32 if block_type != 2 else (2 if mixed else 0)
        if block_type != 2 or mixed:
            for i in range(1, long_subbands):
                for j in range(8):
                    lo, hi = 18 * i - 1 - j, 18 * i + j
                    cs = 1 / math.sqrt(1 + self.alias[j] ** 2)
                    ca = self.alias[j] * cs
                    a, b = lines[lo], lines[hi]
                    lines[lo], lines[hi] = a * cs - b * ca, b * cs + a * ca
        for s in range(32):
            buf = [0.0] * 36
            if s < long_subbands:
                window = long_window(0 if block_type == 2 else block_type)
                for m in range(18):
                    v = lines[18 * s + m]
                    if v:
                        basis = mdct_basis(m, 18)
                        for t in range(36):
                            buf[t] += v * window[t] * basis[t]
            else:
                window = sine(12)
                for win in range(3):
                    for m in range(6):
                        v = lines[order[(s, win, m)]]
                        if v:
                            basis = mdct_basis(m, 6)
                            for t in range(12):
                                buf[6 + 6 * win + t] += v * window[t] * basis[t]
            if any(buf):
                if s % 2:
                    buf = [-v if t % 2 else v for t, v in enumerate(buf)]
                slots[s] = buf
        return self.synth(slots)


def short_order(widths, first_line):
    """(subband, window, coefficient) -> line index, for short blocks whose bands have the
    given widths (in each window), from `first_line` on."""
    order = {}
    k, f = 0, 0
    for width in widths:
        for win in range(3):
            for i in range(width):
                if k >= first_line:
                    order[((f + i) // 6, win, (f + i) % 6)] = k
                k += 1
        f += width
    return order


class Reader:
    """Reads the values of chosen lines of a probe granule from its output, by least squares
    against the model's response of each line."""

    def __init__(self, model, lines, block_type=0, mixed=False, short_widths=None, scale=1.0):
        self.lines = list(lines)
        basis = []
        for k in self.lines:
            spectrum = [0.0] * 576
            spectrum[k] = scale
            basis.append(model.granule(spectrum, block_type, mixed, short_widths))
        n = len(basis)
        gram = [[sum(a * b for a, b in zip(basis[i], basis[j])) for j in range(n)]
                for i in range(n)]
        inverse = invert(gram)
        self.dual = [[sum(inverse[i][j] * basis[j][t] for j in range(n)) for t in range(WINDOW)]
                     for i in range(n)]
        self.basis = basis

    def read(self, output):
        values = [sum(d * x for d, x in zip(row, output)) for row in self.dual]
        fit = [0.0] * WINDOW
        for v, b in zip(values, self.basis):
            for t in range(WINDOW):
                fit[t] += v * b[t]
        residual = max(abs(a - b) for a, b in zip(fit, output))
        return values, residual


def invert(m):
    n = len(m)
    a = [list(row) + [1.0 if i == j else 0.0 for j in range(n)] for i, row in enumerate(m)]
    for col in range(n):
        pivot = max(range(col, n), key=lambda r: abs(a[r][col]))
        a[col], a[pivot] = a[pivot], a[col]
        p = a[col][col]
        a[col] = [v / p for v in a[col]]
        for r in range(n):
            if r != col and a[r][col]:
                f = a[r][col]
                a[r] = [v - f * w for v, w in zip(a[r], a[col])]
    return [row[n:] for row in a]
