"""Measures MP3's synthesis from two black-box decoders, ffmpeg's and Apple's AudioToolbox:
the polyphase filter bank's window, the inverse MDCT's windows, and the alias reduction
coefficients. Writes synthesis.rs beside this script.

    python3 measure_synthesis.py

docs/observations/mp3-synthesis.md says why and how. In short: crafted granules hold a single
value of 1 at one line (table 1's codes, from measure_huffman.py). Lines that no alias
reduction touches give, through a 36-point inverse MDCT and a 32-band cosine-modulated filter
bank, outputs that are bilinear in the MDCT window and the filter bank's window; alternating
least squares solves both. The filter bank window's entries then land on multiples of 2^-16
and the MDCT window on a sine. Standard library only.
"""

import math
import os
import sys

from lab import DECODERS, Granule, bitstring, run_probes
from model import Model, long_window, mdct_basis, short_order, sine

HERE = os.path.dirname(os.path.abspath(__file__))
GAIN = 200
# The gain's zero point (mp3-synthesis.md): at 210 the window's entries land on 2^-16 steps.
ZERO_GAIN = 210
LSB = 1 / 32768
PURE = (list(range(10)) + [18 * s + m for s in range(1, 31) for m in (8, 9)] +
        [18 * 31 + m for m in range(8, 18)])


def say(*args):
    print(*args, file=sys.stderr)


def line_probe(k, block_type=0, mixed=0):
    """Value 1 at line k: table 1's zero pair up to it, then its one-value code
    (measure_huffman.py: '1' is (0, 0), '010' is (1, 0), '0010' is (0, 1))."""
    bits = bitstring("1" * (k // 2) + ("010" if k % 2 == 0 else "0010"))
    if block_type == 0:
        return [Granule(bits, big_values=k // 2 + 1, tables=(1, 1, 1), global_gain=GAIN)]
    return [Granule(bits, big_values=k // 2 + 1, tables=(1, 1), block_type=block_type,
                    mixed=mixed, global_gain=GAIN)]


def lines(block_type=0, mixed=0, which=range(576), rate=44100):
    """Each line's output. A start block (type 1) is followed by a silent short block, a short
    block by a silent stop block and a mixed block by a silent mixed block, as encoders'
    streams have them: where they aren't, AudioToolbox windows the overlap into the next
    granule by that granule's type (mp3-synthesis.md)."""
    extra = None
    if block_type in (1, 2):
        following = Granule(block_type=2, mixed=1) if mixed else Granule(block_type=block_type + 1)
        extra = lambda i: (None, 0, [following])
    out = run_probes([line_probe(k, block_type, mixed) for k in which], rate=rate, extra=extra)
    return {d: {k: list(out[d][i][0]) for i, k in enumerate(which)} for d in DECODERS}


def sigma(s):
    """Odd subbands' odd slots are negated (the fit with it is exact, without it isn't)."""
    return [(-1 if (s % 2 and t % 2) else 1) for t in range(36)]


def coefficients(k, inversion=True):
    s, m = divmod(k, 18)
    c = mdct_basis(m, 18)
    if inversion:
        c = [a * b for a, b in zip(c, sigma(s))]
    return s, c


def h_step(data, w, phase, inversion):
    taps = [0.0] * 512
    for r in range(32):
        M = [[0.0] * 16 for _ in range(16)]
        b = [0.0] * 16
        for k, x in data.items():
            s, c = coefficients(k, inversion)
            S = [w[t] * c[t] for t in range(36)]
            A = {d: sum(S[t] * S[t + d] for t in range(max(0, -d), min(36, 36 - d)))
                 for d in range(-15, 16)}
            C = [math.cos(math.pi / 32 * (s + 0.5) * (r + 32 * i + phase)) for i in range(16)]
            for i in range(16):
                for j in range(16):
                    M[i][j] += C[i] * C[j] * A[i - j]
                acc = 0.0
                for t in range(36):
                    n = 32 * (t + i) + r
                    if n < len(x):
                        acc += x[n] * S[t]
                b[i] += acc * C[i]
        # Where (r + 32 i + phase) is an odd multiple of 32, the cosine is zero for every
        # subband: those taps never reach the output, nothing measures them, and they stay 0.
        seen = [i for i in range(16) if abs(M[i][i]) > 1e-12]
        values = solve([[M[i][j] for j in seen] for i in seen], [b[i] for i in seen])
        for i, v in zip(seen, values):
            taps[r + 32 * i] = v
    return taps


def w_step(data, taps, phase, inversion):
    items = []
    for k, x in data.items():
        s, c = coefficients(k, inversion)
        items.append((s, c, 0, x))
    return window_fit(items, taps, phase)


def window_fit(items, taps, phase=16):
    """Least-squares window values: each item is (subband, the window's per-slot coefficient
    before windowing, the first slot, output), the output being the window times the
    coefficients, through the filter bank."""
    n = len(items[0][1])
    G = [[0.0] * n for _ in range(n)]
    b = [0.0] * n
    responses = {}
    for s, c, first, x in items:
        if s not in responses:
            g = [taps[i] * math.cos(math.pi / 32 * (s + 0.5) * (i + phase)) for i in range(512)]
            R = {d: sum(g[i] * g[i + 32 * d] for i in range(512 - 32 * d)) for d in range(16)}
            responses[s] = (g, R)
        g, R = responses[s]
        for t in range(n):
            for u in range(n):
                d = abs(u - t)
                if d < 16:
                    G[t][u] += c[t] * c[u] * R[d]
            base = 32 * (t + first)
            b[t] += c[t] * sum(x[base + i] * g[i] for i in range(512) if base + i < len(x))
    return solve(G, b)


def solve(M, b):
    from lab import solve as gauss
    return gauss(M, b)


def residual(data, w, taps, phase, inversion):
    worst = 0.0
    for k, x in data.items():
        s, c = coefficients(k, inversion)
        out = [0.0] * (len(x) + 512)
        g = [taps[n] * math.cos(math.pi / 32 * (s + 0.5) * (n + phase)) for n in range(512)]
        for t in range(36):
            v = w[t] * c[t]
            for n in range(512):
                out[32 * t + n] += v * g[n]
        worst = max(worst, max(abs(a - b) for a, b in zip(out, x)))
    return worst


def fit(data, phase=16, inversion=True, iterations=14, w=None):
    w = w or [1.0] * 36
    taps = None
    for i in range(iterations):
        taps = h_step(data, w, phase, inversion)
        w = w_step(data, taps, phase, inversion)
        pb = sum(w[t] ** 2 + w[t + 18] ** 2 for t in range(18)) / 18
        scale = math.sqrt(pb) * (1 if w[17] > 0 else -1)
        w = [v / scale for v in w]
        taps = [v * scale for v in taps]
    return w, taps


def lsb(a, b):
    return max(abs(x - y) for x, y in zip(a, b)) / LSB


def main():
    pure = lines(which=PURE)
    w, taps = fit(pure["mp3float"])
    say("filter bank and window fit to ffmpeg's output: residual %.2e"
        % residual(pure["mp3float"], w, taps, 16, True))
    for phase, inversion in ((0, True), (8, True), (24, True), (32, True), (16, False)):
        w2, t2 = fit(pure["mp3float"], phase, inversion, iterations=5)
        say("  the form with phase %d%s instead: residual %.2e" % (
            phase, "" if inversion else " and no inversion",
            residual(pure["mp3float"], w2, t2, phase, inversion)))
    w_at, taps_at = fit(pure["mp3_at"], iterations=4, w=w)
    say("the same fit to AudioToolbox's output: window within %.1e and filter bank window "
        "within %.1e of ffmpeg's" % (max(abs(a - b) for a, b in zip(w, w_at)),
                                     max(abs(a - b) for a, b in zip(taps, taps_at))))
    scale = 2 ** ((ZERO_GAIN - GAIN) / 4) * 65536
    steps = [v * scale for v in taps]
    worst = max(abs(v - round(v)) for v in steps)
    say("filter bank window times 2^16 (gain zero point %d): every entry within %.3f of an "
        "integer" % (ZERO_GAIN, worst))
    if worst > 0.1:
        raise ValueError("the filter bank window isn't on 2^-16 steps")
    integers = [round(v) for v in steps]
    dev = max(abs(a - b) for a, b in zip(w, sine(36)))
    say("long window: within %.1e of sin(pi (t + 1/2) / 36)" % dev)
    if dev > 1e-5:
        raise ValueError("the long window isn't a sine")
    alias = measure_alias(integers)
    write(integers, alias)
    check_blocks()


def response_model(integers):
    return Model([v / 65536 for v in integers])


def measure_alias(integers):
    model = response_model(integers)
    model.alias = [0.0] * 8
    amp = 2 ** ((GAIN - ZERO_GAIN) / 4)
    which = [18 * i + j for i in range(1, 32) for j in range(8)]
    which += [18 * i - 1 - j for i in range(1, 32) for j in range(8)]
    data = lines(which=which)
    found = {j: [] for j in range(8)}
    for k in which:
        i, j = (k + 17) // 18, None
        if k % 18 < 8:
            i, j = k // 18, k % 18
            partner = 18 * i - 1 - j
        else:
            i = k // 18 + 1
            j = 18 * i - 1 - k
            partner = 18 * i + j
        own = [0.0] * 576
        own[k] = amp
        other = [0.0] * 576
        other[partner] = amp
        basis = [model.granule(own), model.granule(other)]
        for d in DECODERS:
            from lab import least_squares
            (a, b), _ = least_squares(basis, data[d][k])
            # The lower line's value goes to the upper line with -ca, the upper's to the
            # lower with +ca (mp3-synthesis.md): c = ca / cs, signed as the lower line sees it.
            c = (b / a) if k < partner else (-b / a)
            found[j].append((d, c, a * a + b * b))
    alias = []
    for j in range(8):
        ff = [c for d, c, _ in found[j] if d == "mp3float"]
        at = [c for d, c, _ in found[j] if d == "mp3_at"]
        value = round(sum(ff) / len(ff), 4)
        spread = max(abs(c - value) for c in ff)
        spread_at = max(abs(c - value) for c in at)
        norm = max(abs(n - 1) for _, _, n in found[j] if True)
        say("alias %d: c = %.4f; ffmpeg's %d measurements within %.1e, AudioToolbox's within "
            "%.1e; cs^2 + ca^2 within %.1e of 1" % (j, value, len(ff), spread, spread_at, norm))
        if spread > 1e-6 or spread_at > 2e-3:
            raise ValueError("alias coefficient %d doesn't land on four decimals" % j)
        alias.append(value)
    return alias


def short_atom(model, s, win, m, window=None):
    """PCM of one short-block coefficient: window `win` of subband s, coefficient m."""
    window = window or sine(12)
    basis = mdct_basis(m, 6)
    buf = [0.0] * 36
    for t in range(12):
        buf[6 + 6 * win + t] = window[t] * basis[t]
    if s % 2:
        buf = [-v if t % 2 else v for t, v in enumerate(buf)]
    return model.synth({s: buf})


def fits(model, target, s, win, m):
    from lab import least_squares
    atom = short_atom(model, s, win, m)
    (a,), res = least_squares([atom], target)
    return a, res


def short_widths(model, data, amp, first=0):
    """Reads the short blocks' band widths from where each line lands: lines go band by band,
    each band's three windows in turn, each window's lines in frequency order. Each line's
    landing place is one of three: the next frequency in the same window, the band's first
    frequency in the next window, or the next band's first frequency in window 0."""
    widths = []
    f0, f, win = first // 3, first // 3 - 1, 0
    width = None
    landed = []
    for k in range(first, 576):
        x = data[k]
        options = []
        if width is None or f + 1 < f0 + width:
            options.append((f + 1, win))
        if win < 2 and (width is None or f + 1 == f0 + width):
            options.append((f0, win + 1))
        if win == 2 and f + 1 == f0 + width:
            options.append((f0 + width, 0))
        for g, w in options:
            if g >= 192:
                continue
            a, res = fits(model, x, g // 6, w, g % 6)
            if res < 2e-6 and abs(a - amp) < 1e-5:
                break
        else:
            raise ValueError("short line %d lands on none of %s" % (k, options))
        if w != win and w == 1:
            width = f - f0 + 1
        if (g, w) == (f0 + (width or 0), 0) and w == 0 and win == 2:
            widths.append(width)
            f0, width = g, None
        f, win = g, w
        landed.append((k, g, w))
    widths.append(width if width is not None else f - f0 + 1)
    return widths


def check_blocks():
    model = Model()
    amp = 2 ** ((GAIN - ZERO_GAIN) / 4)
    for block_type in (0, 1, 3):
        data = lines(block_type)
        if block_type:
            items = []
            for k in PURE:
                s, c = coefficients(k)
                items.append((s, c, 0, data["mp3float"][k]))
            found = [v / amp for v in window_fit(items, model.taps)]
            dev = max(abs(a - b) for a, b in zip(found, long_window(block_type)))
            say("block type %d window: within %.1e of the form in mp3-synthesis.md"
                % (block_type, dev))
            if dev > 1e-5:
                raise ValueError("block type %d window" % block_type)
        report(model, data, amp, block_type, False, None)
    data = lines(2)
    widths = short_widths(model, data["mp3float"], amp)
    say("short blocks at 44.1 kHz: lines go band by band, window by window; band widths %s"
        % widths)
    items = []
    for k, (s, win, m) in [(k, key) for key, k in
                           ((key, k) for key, k in short_order(widths, 0).items())]:
        basis = mdct_basis(m, 6)
        c = [basis[t] * (-1 if (s % 2 and (6 + 6 * win + t) % 2) else 1) for t in range(12)]
        items.append((s, c, 6 + 6 * win, data["mp3float"][k]))
    found = [v / amp for v in window_fit(items[::7], model.taps)]
    dev = max(abs(a - b) for a, b in zip(found, sine(12)))
    say("short window: within %.1e of sin(pi (t + 1/2) / 12)" % dev)
    if dev > 1e-5:
        raise ValueError("short window")
    report(model, data, amp, 2, False, widths)
    report(model, lines(2, 1), amp, 2, True, widths)


def report(model, data, amp, block_type, mixed, widths):
    worst = {d: 0.0 for d in DECODERS}
    for k in range(576):
        spectrum = [0.0] * 576
        spectrum[k] = amp
        predicted = model.granule(spectrum, block_type, mixed, widths)
        for d in DECODERS:
            worst[d] = max(worst[d], max(abs(a - b) for a, b in zip(predicted, data[d][k])))
    say("block type %d%s, all 576 lines: the model is within %.1e of ffmpeg's output and %.2f "
        "steps of 2^-15 of AudioToolbox's" % (block_type, " mixed" if mixed else "",
                                              worst["mp3float"], worst["mp3_at"] / LSB))
    if worst["mp3float"] > 2e-6 or worst["mp3_at"] > 2 * LSB:
        raise ValueError("the model doesn't match")


def write(integers, alias):
    rows = ["    " + ", ".join("%d" % v for v in integers[i:i + 16]) + ","
            for i in range(0, 512, 16)]
    text = """//! MP3's synthesis constants, measured from two black-box decoders by
//! `measure_synthesis.py`, which wrote this file (`docs/observations/mp3-synthesis.md`).

/// The polyphase filter bank's window, times 2^16: tap n weighs the subband samples of the
/// slot n / 32 back, through the cosine of subband s at (s + 1/2)(n + 16) pi / 32.
#[rustfmt::skip]
pub(crate) static SYNTHESIS_WINDOW: [i32; 512] = [
%s
];

/// The alias reduction butterflies' c, by distance from the subband edge: cs = 1 / sqrt(1 +
/// c^2), ca = c cs.
pub(crate) static ALIAS: [f64; 8] = [%s];
""" % ("\n".join(rows), ", ".join("%.4f" % c for c in alias))
    with open(os.path.join(HERE, "synthesis.rs"), "w") as f:
        f.write(text)


if __name__ == "__main__":
    main()
