"""Measures SBR's QMF filter banks from two black-box decoders, ffmpeg's (`aac`) and Apple's
AudioToolbox (through `afconvert`), and writes the prototype window as Rust beside this
script: sbr_qmf.rs.

    python3 sbr_qmf_measure.py

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). The form of the banks, complex
modulated filter banks of 32 bands at the core's rate and 64 at the output's, is general
signal processing; the window and the offsets are measured, and the data shown to fit the
form exactly (docs/observations/aac-sbr-qmf.md). Standard library only.

How: SBR's output below the first subband it makes passes the core through both banks. Two
decodes of the same frames whose envelopes all differ by 5 steps differ only in SBR's high
band, scaled by 2^(5/2), so they give the low band alone. Each output sample of it is then a
fixed combination of core samples, one set of weights for each of the 64 output phases,
found by least squares. Dividing out the modulation leaves products of the two banks'
windows, which factor by a linear method.
"""

import math
import os
import struct
import random
import sys

import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
RATE = 6
FRAMES = 60
FIRST, LAST = 3, 55  # frames read, clear of the start and the end
# Each kernel is read from core sample t = 200 to 829 before the output's slot.
T0, NT = 200, 630
LAG = 48
# (start, stop, low bands): headers at a 24000 Hz core whose ranges start at subbands 11,
# 16, 24 and 31 (docs/observations/aac-sbr-bands.md).
HEADERS = [(3, 4, 7, 11), (8, 8, 6, 16), (13, 10, 5, 24), (15, 9, 3, 31)]


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


def build(hdr, nlow, base, sbr=True):
    """Frames whose cores are lines of 1 or -1 to the core's top (sbr_probe.core), each but
    the first new; with `sbr`, each with SBR data: two envelopes across frequency in 3 dB
    steps, every band at `base` (raw value, then the all-zeros codeword `0`), and one noise
    floor band at 16."""
    out = []
    env = (format(base, "06b") + "0" * (nlow - 1)) * 2
    data = sp.single(sp.fixfix(2, 0), "0000", "00", env, "10000" * 2)
    for i in range(FRAMES):
        x = sp.core(1000 + i, rate_index=RATE, top=1024)
        if sbr:
            sp.fill(x, (hdr if i == 0 else "0") + data)
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), RATE))
    return b"".join(out)


def low_band(start, stop, nlow, decoder):
    """SBR's output below its range: (c y_a - y_b) / (c - 1) from envelopes 5 steps apart."""
    hdr = sp.header(amp=1, start=start, stop=stop, extra1=(2, 1, 0), extra2=(2, 3, 1, 1))
    a = sp.decode(build(hdr, nlow, 14), decoder)[0]
    b = sp.decode(build(hdr, nlow, 19), decoder)[0]
    c = 2 ** 2.5
    return [(c * p - q) / (c - 1) for p, q in zip(a, b)]


def align(ref, other):
    """The shift that lines `other` up with `ref`, and the largest difference there."""
    lo, hi = 40000, 60000
    best = None
    for s in range(0, 4096):
        d = max(abs(ref[i] - other[i - s]) for i in range(lo, hi, 7))
        if best is None or d < best[0]:
            best = (d, s)
    s = best[1]
    return s, max(abs(ref[i] - other[i - s]) for i in range(lo, hi))


def cholesky_solver(gram):
    """Cholesky factor of a symmetric positive definite matrix (lists), for `solve`."""
    n = len(gram)
    low = [[0.0] * n for _ in range(n)]
    for i in range(n):
        row = low[i]
        for j in range(i + 1):
            other = low[j]
            s = gram[i][j] - sum(row[k] * other[k] for k in range(j))
            row[j] = math.sqrt(s) if i == j else s / other[j]
    return low


def solve(low, b):
    n = len(low)
    y = [0.0] * n
    for i in range(n):
        y[i] = (b[i] - sum(low[i][k] * y[k] for k in range(i))) / low[i][i]
    x = [0.0] * n
    for i in reversed(range(n)):
        x[i] = (y[i] - sum(low[k][i] * x[k] for k in range(i + 1, n))) / low[i][i]
    return x


def kernels(x, ys):
    """For each output y in `ys`, the weights K[j][t] with y(64 l + j) = sum over t of
    K[j][t] x(32 l + LAG - T0 - t), by least squares over slots of frames FIRST to LAST; and
    the largest residual."""
    slots = range(FIRST * 32, LAST * 32)
    cols = [[x[32 * l + LAG - T0 - t] for l in slots] for t in range(NT)]
    gram = [[sum(map(float.__mul__, cols[i], cols[j])) for j in range(i + 1)] + [0.0] *
            (NT - i - 1) for i in range(NT)]
    for i in range(NT):
        for j in range(i + 1, NT):
            gram[i][j] = gram[j][i]
    low = cholesky_solver(gram)
    out, worst = [], 0.0
    for y in ys:
        ks = []
        for j in range(64):
            rhs = [y[64 * l + j] for l in slots]
            k = solve(low, [sum(map(float.__mul__, c, rhs)) for c in cols])
            for idx, l in enumerate(slots):
                if idx % 97 == 0:
                    pred = sum(k[t] * cols[t][idx] for t in range(NT))
                    worst = max(worst, abs(pred - rhs[idx]))
            ks.append(k)
        out.append(ks)
    return out, worst


def modulation(u, kx):
    """The sum over the kx subbands passed of cos(pi (k + 1/2) u / 64)."""
    return sum(math.cos(math.pi * (k + 0.5) * u / 64) for k in range(kx))


# The phase of output phase j and core sample t (from the slot) that the modulation sees:
# found from where the full-band kernels vanish (docs/observations/aac-sbr-qmf.md).
U0 = 94


def products(ks_by_kx):
    """P[j][t] = K[j][t] / modulation, from the crossover whose modulation is largest there;
    None where every one is under 0.3 (u = 64 mod 128 has none at all)."""
    p = [[None] * NT for _ in range(64)]
    for j in range(64):
        for t in range(NT):
            u = 2 * (T0 + t) + j + U0
            best = max(((abs(modulation(u, kx)), modulation(u, kx), ks[j][t])
                        for kx, ks in ks_by_kx.items()), key=lambda v: v[0])
            if best[0] > 0.3:
                p[j][t] = best[2] / best[1]
    return p


def lu_solve(a, b):
    """Solves a x = b by Gaussian elimination with partial pivoting (lists)."""
    n = len(a)
    m = [row[:] + [v] for row, v in zip(a, b)]
    for c in range(n):
        piv = max(range(c, n), key=lambda r: abs(m[r][c]))
        m[c], m[piv] = m[piv], m[c]
        for r in range(c + 1, n):
            f = m[r][c] / m[c][c]
            if f:
                mr, mc = m[r], m[c]
                for k in range(c, n + 1):
                    mr[k] -= f * mc[k]
    x = [0.0] * n
    for r in reversed(range(n)):
        x[r] = (m[r][n] - sum(m[r][k] * x[k] for k in range(r + 1, n))) / m[r][r]
    return x


def factor(p, c0, taps=10):
    """Splits the products into the analysis window a (320) and the synthesis window s (640)
    with t = c0 + 32 q + rho (rho < 32) and P[j][t] = sum over d of a(32 (q - d) + rho)
    s(64 d + j): for each phase j and rho, a convolution of rho's polyphase of a and j's of
    s. Every pair of rhos complete for a phase gives linear equations in a; the smallest
    eigenvector of their normal matrix is a, and each phase's s follows by least squares.
    Returns (a, s, largest misfit)."""
    nc = 2 * taps - 1

    def conv(j, rho):
        out = []
        for q in range(nc):
            t = c0 + 32 * q + rho - T0
            if t < 0 or t >= NT:
                out.append(0.0)
            elif p[j][t] is None:
                return None
            else:
                out.append(p[j][t])
        return out

    n = 32 * taps
    normal = [[0.0] * n for _ in range(n)]
    for j in range(64):
        cs = {rho: conv(j, rho) for rho in range(32)}
        good = [rho for rho in range(32) if cs[rho] is not None]
        ref = good[0]
        for rho in good[1:]:
            # cs[ref] * A_rho - cs[rho] * A_ref = 0, coefficient by coefficient
            for k in range(nc + taps - 1):
                row = {}
                for i in range(taps):
                    if 0 <= k - i < nc:
                        row[rho * taps + i] = row.get(rho * taps + i, 0.0) + cs[ref][k - i]
                        row[ref * taps + i] = row.get(ref * taps + i, 0.0) - cs[rho][k - i]
                items = list(row.items())
                for ia, va in items:
                    line = normal[ia]
                    for ib, vb in items:
                        line[ib] += va * vb
    # The smallest eigenvector, by inverse iteration with a small shift.
    shift = 1e-12 * max(normal[i][i] for i in range(n))
    shifted = [[v - (shift if i == j else 0.0) for j, v in enumerate(row)]
               for i, row in enumerate(normal)]
    vec = [1.0] * n
    for _ in range(6):
        vec = lu_solve(shifted, vec)
        norm = math.sqrt(sum(v * v for v in vec))
        vec = [v / norm for v in vec]
    a = [0.0] * 320
    for rho in range(32):
        for q in range(taps):
            a[32 * q + rho] = vec[rho * taps + q]
    s = [0.0] * 640
    worst = 0.0
    for j in range(64):
        rows, rhs = [], []
        for rho in range(32):
            c = conv(j, rho)
            if c is None:
                continue
            for q in range(nc):
                rows.append([a[32 * (q - d) + rho] if 0 <= q - d < taps else 0.0
                             for d in range(taps)])
                rhs.append(c[q])
        gram = [[sum(r[i] * r[k] for r in rows) for k in range(taps)] for i in range(taps)]
        sj = lu_solve(gram, [sum(r[i] * v for r, v in zip(rows, rhs)) for i in range(taps)])
        for r, v in zip(rows, rhs):
            worst = max(worst, abs(sum(x * y for x, y in zip(r, sj)) - v))
        for d in range(taps):
            s[64 * d + j] = sj[d]
    return a, s, worst


def fold(m):
    return m if m <= 320 else 640 - m


def form(a, s):
    """How the two windows relate: the sign and offset with a(n) = sign s(2 n + offset) that
    fit best, and how far each window's halves are from mirror images about 320."""
    peak = max(abs(v) for v in s)
    fits = []
    for off in range(-3, 4):
        pairs = [(a[n], s[2 * n + off]) for n in range(320) if 0 <= 2 * n + off < 640]
        c = sum(x * y for x, y in pairs) / sum(y * y for _, y in pairs)
        fits.append((max(abs(x - c * y) for x, y in pairs) / peak / abs(c), off, c))
    mirror = max(abs(s[m] - s[640 - m]) for m in range(1, 640)) / peak
    return min(fits), mirror


def fit(p, c0, sign, off, h, rounds=12):
    """Refines the half window h (s(m) = h(fold(m)), a(n) = sign h(fold(2 n + off))) to the
    products by Levenberg-Marquardt. Returns (h, largest misfit)."""
    obs = []
    for j in range(64):
        for t in range(NT):
            if p[j][t] is None:
                continue
            terms = []
            for d in range(10):
                n = T0 + t - c0 - 32 * d
                m = 64 * d + j
                if 0 <= n < 320 and m < 640 and 0 <= 2 * n + off <= 640:
                    terms.append((fold(2 * n + off), fold(m)))
            obs.append((p[j][t], terms))

    def misfits(h):
        return [sign * sum(h[i] * h[k] for i, k in terms) - v for v, terms in obs]

    r = misfits(h)
    cost = sum(v * v for v in r)
    lam = 1e-3
    for _ in range(rounds):
        jtj = [[0.0] * 321 for _ in range(321)]
        g = [0.0] * 321
        for (v, terms), e in zip(obs, r):
            row = {}
            for i, k in terms:
                row[i] = row.get(i, 0.0) + sign * h[k]
                row[k] = row.get(k, 0.0) + sign * h[i]
            items = list(row.items())
            for ia, va in items:
                g[ia] += va * e
                line = jtj[ia]
                for ib, vb in items:
                    line[ib] += va * vb
        for _ in range(20):
            damped = [[v + (lam * (jtj[i][i] + 1e-30) if i == k else 0.0)
                       for k, v in enumerate(row)] for i, row in enumerate(jtj)]
            step = lu_solve(damped, [-v for v in g])
            trial = [x + y for x, y in zip(h, step)]
            r2 = misfits(trial)
            c2 = sum(v * v for v in r2)
            if c2 < cost:
                h, r, cost, lam = trial, r2, c2, lam / 3
                break
            lam *= 4
    return h, max(abs(v) for v in r)


def predict(h, sign, off, c0, kx, j, t):
    u = 2 * (T0 + t) + j + U0
    total = 0.0
    for d in range(10):
        n = T0 + t - c0 - 32 * d
        m = 64 * d + j
        if 0 <= n < 320 and m < 640 and 0 <= 2 * n + off <= 640:
            total += h[fold(2 * n + off)] * h[fold(m)]
    return sign * total * modulation(u, kx)


# The analysis bank reads core samples 32 l - ANALYSIS_LAG - n for slot l: DELAY - LAG.
def analysis(x, a, slots):
    """X[l][k] for k < 32 with no phase offset: the sum over n of a(n) x(32 l - lag - n)
    e^(i pi (k + 1/2) n / 32), lag the delay less LAG."""
    lag = DELAY_FOUND[0] - LAG
    rot = [[complex(math.cos(math.pi * (k + 0.5) * n / 32), math.sin(math.pi * (k + 0.5) * n / 32))
            for n in range(320)] for k in range(32)]
    out = {}
    for l in slots:
        seg = [a[n] * x[32 * l - lag - n] if 0 <= 32 * l - lag - n < len(x) else 0.0
               for n in range(320)]
        out[l] = [sum(r * v for r, v in zip(rot[k], seg)) for k in range(32)]
    return out


DELAY_FOUND = [0]


def subband_output(xs, ks, kt, s, l0, l1, beta):
    """The output of slots l0 to l1 from subband ks's samples placed at subband kt."""
    out = []
    for l in range(l0, l1):
        for j in range(64):
            acc = 0j
            for d in range(10):
                m = 64 * d + j
                acc += xs[l - d][ks] * s[m] * complex(
                    math.cos(math.pi * (kt + 0.5) * (m + beta) / 64),
                    math.sin(math.pi * (kt + 0.5) * (m + beta) / 64))
            out.append(acc)
    return out


def phase_split(h, sign, off):
    """How the modulation's offset splits between the banks, which the low band can't show:
    SBR copies subbands up, and a copy from ks to kt turns by -pi (kt - ks) alpha / 32, alpha
    the analysis bank's offset. With a core that repeats every frame, one envelope a frame,
    the least noise and no inverse filtering, each subband's gain is constant, so the high band
    is a sum of copies, each with a complex gain whose angle reads alpha."""
    hdr = sp.header(amp=1, start=8, stop=8, extra1=(2, 1, 0), extra2=(2, 3, 1, 1))

    def frames(base, sbr=True):
        data = sp.single("00000", "00", "00", format(base, "07b") + "00" * 5,
                         format(30, "05b"))
        out = []
        for i in range(40):
            x = sp.core(7, rate_index=RATE, top=1024)
            if sbr:
                sp.fill(x, (hdr if i == 0 else "0") + data)
            x.put(7, 3)
            out.append(sp.adts(x.bytes(), RATE))
        return b"".join(out)

    x = sp.decode(frames(28, False), "aac", channels=1)[0]
    ya = sp.decode(frames(28), "aac")[0]
    yb = sp.decode(frames(38), "aac")[0]
    c = 2 ** 2.5
    s = [h[fold(m)] for m in range(640)]
    a = [sign * h[fold(2 * n + off)] for n in range(320)]
    l0, l1 = 20 * 32, 22 * 32
    xs = analysis(x, a, range(l0 - 10, l1))
    target = [(yb[i] - ya[i]) / (c - 1) for i in range(64 * l0, 64 * l1)]
    # Pieria's band rules put SBR's range at subbands 16 to 40 for this header.
    chosen = {}
    for kt in range(16, 41):
        best = None
        for ks in range(1, 16):
            b = subband_output(xs, ks, kt, s, l0, l1, 2)
            score = abs(sum(v * complex(bb.real, -bb.imag) for v, bb in zip(target, b)))
            score /= math.sqrt(sum(abs(bb) ** 2 for bb in b))
            if best is None or score > best[0]:
                best = (score, ks, b)
        chosen[kt] = best[1:]
    cols = []
    for kt in range(16, 41):
        b = chosen[kt][1]
        cols += [[v.real for v in b], [-v.imag for v in b]]
    n = len(cols)
    gram = [[sum(map(float.__mul__, cols[i], cols[k])) for k in range(n)] for i in range(n)]
    g = lu_solve(gram, [sum(map(float.__mul__, col, target)) for col in cols])
    misfit = max(abs(sum(g[i] * cols[i][t] for i in range(n)) - target[t])
                 for t in range(0, len(target), 3))
    alphas = []
    for i, kt in enumerate(range(16, 41)):
        shift = kt - chosen[kt][0]
        angle = math.atan2(g[2 * i + 1], g[2 * i])
        say("  subband %d copied from %d, gain %.4f, turned %.4f pi" %
            (kt, chosen[kt][0], math.hypot(g[2 * i], g[2 * i + 1]), angle / math.pi))
        alphas.append(-32 * angle / (math.pi * shift))
    say("high band from copies: largest misfit %.2g of a peak %.2g" %
        (misfit, max(abs(v) for v in target)))
    return alphas


def rust(h, sign, off, lag, alpha, beta):
    out = ["//! SBR's QMF filter banks: the prototype window and how the two banks use it.",
           "//! Measured from ffmpeg's and Apple's AudioToolbox decoders by "
           "`sbr_qmf_measure.py`, which wrote",
           "//! this file (`docs/observations/aac-sbr-qmf.md`).", "",
           "/// The first half of the synthesis bank's 641-tap window, s(0) to s(320); s(m) is",
           "/// s(640 - m) past the middle.",
           "#[rustfmt::skip]",
           "pub static SBR_QMF_WINDOW: [f64; 321] = ["]
    for i in range(0, 321, 6):
        out.append("    " + " ".join("%.9e," % v for v in h[i:i + 6]))
    out += ["];", "",
            "/// The analysis bank's window a(n) is this sign times s(2 n +",
            "/// `SBR_QMF_ANALYSIS_OFFSET`).",
            "pub const SBR_QMF_ANALYSIS_SIGN: f32 = %r;" % float(sign), "",
            "/// See `SBR_QMF_ANALYSIS_SIGN`.",
            "pub const SBR_QMF_ANALYSIS_OFFSET: usize = %d;" % off, "",
            "/// Slot l of the analysis bank reads core samples 32 l - this - n, n from 0 to 319,",
            "/// counting the frame of slot 0 from its first sample.",
            "pub const SBR_QMF_ANALYSIS_LAG: usize = %d;" % lag, "",
            "/// Subband k's analysis tap n turns by pi (k + 1/2) (n + this) / 32.",
            "pub const SBR_QMF_ANALYSIS_PHASE: f64 = %r;" % alpha, "",
            "/// Subband k's synthesis tap m turns by pi (k + 1/2) (m + this) / 64.",
            "pub const SBR_QMF_SYNTHESIS_PHASE: f64 = %r;" % beta, ""]
    return "\n".join(out)


def test_files():
    """For crates/pieria-aac/src/sbr/qmf/tests.rs: eight frames of cores alone (an AAC LC
    stream), and ffmpeg's output for frames 4 and 5 of the same stream with SBR in its first
    frame only, which passes the core through both banks whole, as 32-bit floats."""
    files = os.path.join(HERE, "..", "..", "tests", "files")
    with open(os.path.join(files, "sbr-qmf-core.aac"), "wb") as f:
        f.write(build("", 1, 14, sbr=False)[: sum(frame_lengths(build("", 1, 14, sbr=False))[:8])])
    hdr = sp.header(amp=1, start=8, stop=8, extra1=(2, 1, 0), extra2=(2, 3, 1, 1))
    data = build(hdr, 6, 14, sbr=True)
    first = frame_lengths(data)[0]
    rest = build("", 1, 14, sbr=False)
    y = sp.decode(data[:first] + rest[frame_lengths(rest)[0]:], "aac")[0]
    with open(os.path.join(files, "sbr-qmf-ffmpeg.f32"), "wb") as f:
        f.write(struct.pack("<%df" % 4096, *y[4 * 2048: 6 * 2048]))


def frame_lengths(data):
    """The lengths of an ADTS stream's frames."""
    out, at = [], 0
    while at < len(data):
        n = ((data[at + 3] & 3) << 11) | (data[at + 4] << 3) | (data[at + 5] >> 5)
        out.append(n)
        at += n
    return out


def main():
    x = sp.decode(build("", 1, 14, sbr=False), "aac", channels=1)[0]
    lows = {}
    for start, stop, nlow, kx in HEADERS:
        ff = low_band(start, stop, nlow, "aac")
        shift, diff = align(ff, low_band(start, stop, nlow, "at"))
        say("range from subband", kx, ": AudioToolbox's low band", shift,
            "samples earlier, largest difference from ffmpeg's", "%.2g" % diff,
            "of a peak", "%.2g" % max(abs(v) for v in ff))
        lows[kx] = ff
    found, worst = kernels(x, [lows[kx] for kx in sorted(lows)])
    ks = dict(zip(sorted(lows), found))
    say("kernels: largest misfit", "%.2g" % worst)
    p = products(ks)
    best = None
    for c0 in range(206, 215):
        a, s, misfit = factor(p, c0)
        say("factoring with delay", c0, ": largest misfit", "%.2g" % misfit)
        if best is None or misfit < best[0]:
            best = (misfit, c0, a, s)
    _, c0, a, s = best
    DELAY_FOUND[0] = c0
    (dev, off, c), mirror = form(a, s)
    sign = 1 if c > 0 else -1
    say("analysis window = %+.5f s(2n + %d), within %.2g; s mirrored about 320 within %.2g"
        % (c, off, dev, mirror))
    scale = math.sqrt(abs(c))
    h = [scale * (s[m] + s[640 - m]) / 2 if 0 < m < 320 else scale * s[m] for m in range(321)]
    if h[320] < 0:
        h = [-v for v in h]
    h, misfit = fit(p, c0, sign, off, h)
    say("one mirrored window, the analysis window from it: largest misfit", "%.2g" % misfit)
    for kx, k in ks.items():
        err = max(abs(predict(h, sign, off, c0, kx, j, t) - k[j][t])
                  for j in range(64) for t in range(NT))
        say("range from subband", kx, ": kernels predicted within", "%.2g" % err)
    say("window sum of squares", "%.9f" % (2 * sum(v * v for v in h) - h[320] ** 2))
    alphas = phase_split(h, sign, off)
    alpha = round(sum(alphas) / len(alphas), 2)
    say("analysis offset from each copy: %.4f to %.4f" % (min(alphas), max(alphas)))
    if max(abs(v - alpha) for v in alphas) > 0.01:
        sys.exit("the copies' turns don't agree on one offset")
    # The low band fixes 2 alpha + beta: tap n of slot l - d and tap m = 64 d + j meet at core
    # sample t = n + c0 + 32 d, where the modulation turns by U0 + 2 t + j, so 2 alpha + beta
    # is U0 + 2 c0, modulo 256, the modulation's period.
    beta = (U0 + 2 * c0) % 256 - 2 * alpha
    say("analysis offset %.2f, synthesis offset %.2f" % (alpha, beta))
    with open(os.path.join(HERE, "sbr_qmf.rs"), "w") as f:
        f.write(rust(h, sign, off, c0 - LAG, alpha, beta))
    test_files()


if __name__ == "__main__":
    main()
