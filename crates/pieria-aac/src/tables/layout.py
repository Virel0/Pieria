"""Scale factor bands, windows, the quantizer and TNS's tables, measured with crafted frames
(used by measure.py; docs/observations/aac-tables.md)."""

import math

from probe import (Bits, DECODERS, RATES, carrier, ics_long, ics_short, lines, mono, section,
                   silent_sce, unit, window_sine)

ONES = "1" * 600


def band_frame(b, gg, short=False):
    """Band b alone holds book 1's all-ones codeword (every value 1 or -1) over its width."""
    x = Bits()
    x.put(0, 3).put(0, 4)
    if short:
        # Window 2 alone, in eight groups of one window.
        ics_short(x, gg, b + 1)
        for g in range(8):
            if g == 2:
                if b:
                    section(x, 0, b, True)
                section(x, 1, 1, True)
            else:
                section(x, 0, b + 1, True)
    else:
        ics_long(x, gg, b + 1)
        if b:
            section(x, 0, b)
        section(x, 1, 1)
    x.raw("0").raw("000").raw(ONES)
    return x.bytes()


def band_edges(rate_index, short=False, decoders=DECODERS):
    """Each band's end, found as the first line past it that isn't a 1 or -1, until a band
    count every decoder in `decoders` refuses."""
    gg = 160 if short else 168
    n, offset = (256, 448 + 256) if short else (2048, 0)
    u = unit(gg, short)
    edges = [0]
    for b in range(64):
        if edges[-1] == n // 2:
            # The bands fill the frame: one more must be refused, where the field can say it.
            if b + 1 < (16 if short else 64) and any(
                    mono([band_frame(b, gg, short)], d, rate_index)[0] is not None
                    for d in decoders):
                raise SystemExit("rate %d: a band past the frame decoded" % rate_index)
            return edges
        ends = []
        for d in decoders:
            y = mono([band_frame(b, gg, short)], d, rate_index)[0]
            if y is None:
                ends.append(None)
                continue
            below = lines(y, range(max(0, edges[-1] - 2), edges[-1]), n, offset)
            if any(abs(v) > 0.01 * u for v in below):
                raise SystemExit("rate %d band %d: lines below the band by %s" % (rate_index, b, d))
            k = edges[-1]
            while k < n // 2 and abs(abs(lines(y, [k], n, offset)[0]) / u - 1) < 0.01:
                k += 1
            ends.append(k)
        if len(set(ends)) != 1:
            raise SystemExit("rate %d band %d: the decoders disagree, %s" % (rate_index, b, ends))
        if ends[0] is None:
            raise SystemExit("rate %d band %d: refused before the frame's end" % (rate_index, b))
        edges.append(ends[0])
    raise SystemExit("rate %d: no end to the bands" % rate_index)


def all_bands():
    """Edges for every rate, long and short: from both decoders where both decode the rate, and
    from ffmpeg's alone at 7350 Hz, which AudioToolbox refuses; None where neither decodes."""
    out = {}
    for i, rate in enumerate(RATES):
        decoders = decoders_at(i)
        if not decoders:
            out[rate] = None
            continue
        out[rate] = (band_edges(i, decoders=decoders), band_edges(i, True, decoders))
        if out[rate][0][-1] != 1024 or out[rate][1][-1] != 128:
            raise SystemExit("rate %d: bands end at %s" % (rate, [e[-1] for e in out[rate]]))
    return out


def decoders_at(i):
    """The decoders that decode silence at rate index i: both, or ffmpeg's alone where Apple's
    refuses the rate (docs/decisions/aac-decoder.md), or none."""
    took = tuple(d for d in DECODERS if mono([silent_sce()], d, i)[0] is not None)
    return took if took in (DECODERS, ("aac",)) else ()


def gain_law():
    """A quantized 1 at gain g decodes as 2^((g - 200) / 4), short windows eight times that:
    returns the largest relative error over gains from 160 to where AudioToolbox's 16-bit
    output would clip."""
    worst = 0.0
    for short in (False, True):
        gains = list(range(160, 185 if short else 197, 2))
        frames = [line_frame(0, g, short=short) for g in gains]
        for d in DECODERS:
            for g, y in zip(gains, mono(frames, d)):
                n, off = (256, 448) if short else (2048, 0)
                v = lines(y, [0], n, off)[0]
                worst = max(worst, abs(v / unit(g, short) - 1))
    return worst


def line_frame(k, gg, seq=0, shape=0, short=False, window=0, book1=None):
    """Line k (0 to 3) of band 0 set to 1, through book 1's codewords (set by measure.py)."""
    x = Bits()
    x.put(0, 3).put(0, 4)
    if short:
        ics_short(x, gg, 1, 0, shape)
        for g in range(8):
            section(x, 1 if g == window else 0, 1, True)
    else:
        ics_long(x, gg, 1, seq, shape)
        section(x, 1, 1)
    x.raw("0").raw("000").raw(BOOK1[tuple(1 if i == k else 0 for i in range(4))]).raw("111")
    return x.bytes()


BOOK1 = {}  # book 1 by values, set by measure.py


def recover(ys, carriers):
    """w(n) by least squares over spans y_i(n) = w(n) c_i(n); None where the carriers all
    vanish (they do at the same samples for every line)."""
    out = []
    for n in range(len(ys[0])):
        den = sum(c[n] * c[n] for c in carriers)
        out.append(sum(y[n] * c[n] for y, c in zip(ys, carriers)) / den if den > 0.5 else None)
    return out


def err(w, ref):
    return max(abs(a - b) for a, b in zip(w, ref) if a is not None)


def bessel_i0(x):
    s, t, k = 1.0, 1.0, 1
    while t > 1e-20 * s:
        t *= (x / (2 * k)) ** 2
        s += t
        k += 1
    return s


def kbd(n, alpha):
    """The Kaiser-Bessel-derived window of length n: the square root of the running sum of a
    Kaiser window of n/2 + 1 points, normalized, mirrored."""
    half = n // 2
    kaiser = [bessel_i0(math.pi * alpha * math.sqrt(max(0.0, 1 - (2 * j / half - 1) ** 2)))
              for j in range(half + 1)]
    total, acc, left = sum(kaiser), 0.0, []
    for j in range(half):
        acc += kaiser[j]
        left.append(math.sqrt(acc / total))
    return left + left[::-1]


def measured_window(shape, short, gg):
    """The window both decoders apply to a frame of `shape` after a frame of the same shape,
    recovered from four single-line frames; per decoder."""
    n, off = (256, 448 + 128 * 3) if short else (2048, 0)
    frames = [line_frame(k, gg, shape=shape, short=short, window=3) for k in range(4)]
    out = {}
    for d in DECODERS:
        ys = mono(frames, d, before=silent_sce(shape), after=silent_sce(shape))
        ys = [[v / unit(gg, short) for v in y[off:off + n]] for y in ys]
        out[d] = recover(ys, [carrier(k, n, 0, n) for k in range(4)])
    return out


def windows():
    """Sine windows' error, and the Kaiser-Bessel alpha that fits each length best, by a search
    in steps of 0.1 then 0.001 about the best; with the error at that alpha, per decoder."""
    found = {}
    for short in (False, True):
        n = 256 if short else 2048
        gg = 168 if short else 180
        sine = measured_window(0, short, gg)
        found[("sine", n)] = max(err(w, window_sine(n)) for w in sine.values())
        kb = measured_window(1, short, gg)
        alphas = []
        for w in kb.values():
            best = min((err(w, kbd(n, a / 10)), a / 10) for a in range(10, 100))
            fine = min((err(w, kbd(n, best[1] + a / 1000)), best[1] + a / 1000)
                       for a in range(-50, 51))
            alphas.append(fine)
        if abs(alphas[0][1] - alphas[1][1]) > 0.05:
            raise SystemExit("KBD %d: the decoders' alphas differ, %s" % (n, alphas))
        found[("kbd", n)] = alphas
    return found


def sequences(alpha_long, alpha_short):
    """Every window sequence with every pair of shapes, against the composite the transform
    model gives: the previous frame's shape on the rising half, this frame's on the falling
    one; start and stop frames flat at 1 and 0 around a short window's half. Returns the largest
    error and the number of checks."""
    long_w = {0: window_sine(2048), 1: kbd(2048, alpha_long)}
    short_w = {0: window_sine(256), 1: kbd(256, alpha_short)}
    worst, checks = 0.0, 0
    for seq in (0, 1, 3):
        for shape in (0, 1):
            for prev in (0, 1):
                left = long_w[prev][:1024] if seq != 3 else (
                    [0.0] * 448 + short_w[prev][:128] + [1.0] * 448)
                right = long_w[shape][1024:] if seq != 1 else (
                    [1.0] * 448 + short_w[shape][128:] + [0.0] * 448)
                frames = [line_frame(k, 180, seq=seq, shape=shape) for k in range(4)]
                for d in DECODERS:
                    ys = mono(frames, d, before=silent_sce(prev))
                    ys = [[v / unit(180) for v in y] for y in ys]
                    w = recover(ys, [carrier(k, 2048) for k in range(4)])
                    worst = max(worst, err(w, left + right))
                    checks += 1
    for shape in (0, 1):
        for prev in (0, 1):
            for win in range(8):
                frames = [line_frame(k, 168, shape=shape, short=True, window=win)
                          for k in range(4)]
                off = 448 + 128 * win
                rising = short_w[prev if win == 0 else shape][:128]
                ref = [0.0] * 2048
                ref[off:off + 256] = rising + short_w[shape][128:]
                for d in DECODERS:
                    ys = mono(frames, d, before=silent_sce(prev))
                    ys = [[v / unit(168, True) for v in y] for y in ys]
                    w = recover(ys, [carrier(k, 256, off) for k in range(4)])
                    worst = max(worst, err(w, ref))
                    checks += 1
    return worst, checks
