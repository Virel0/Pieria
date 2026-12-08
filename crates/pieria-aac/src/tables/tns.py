"""Temporal noise shaping's tables: the coefficient each index gives, and the highest band a
filter reaches at each rate (used by measure.py; docs/observations/aac-tables.md)."""

import math
import random

from probe import (Bits, DECODERS, RATES, ics_long, ics_short, lines, mono, section, unit)

GAIN = 176
BOOK1 = {}  # book 1 by values, set by measure.py


def frame(rate_bands, filters, band, res=1, short_window=None, gg=GAIN):
    """An impulse, a 1 on the first line of `band`, with TNS `filters` [(length, order,
    direction, compress, indexes)] over it; long window, or eight short windows with the
    impulse and filters in `short_window`."""
    short = short_window is not None
    nb = len(rate_bands) - 1
    x = Bits()
    x.put(0, 3).put(0, 4)
    groups = [short_window == g for g in range(8)] if short else [True]
    (ics_short if short else ics_long)(x, gg, nb)
    for here in groups:
        if not here:
            section(x, 0, nb, short)
            continue
        if band:
            section(x, 0, band, short)
        section(x, 1, 1, short)
        if nb - band - 1:
            section(x, 0, nb - band - 1, short)
    x.raw("0").put(0, 1).put(1, 1)
    for here in groups:
        n_bits, len_bits, order_bits = (1, 4, 3) if short else (2, 6, 5)
        x.put(len(filters) if here else 0, n_bits)
        if not (here and filters):
            continue
        x.put(res, 1)
        for length, order, direction, compress, indexes in filters:
            x.put(length, len_bits).put(order, order_bits)
            if order:
                x.put(direction, 1).put(compress, 1)
                width = res + 3 - compress
                for i in indexes:
                    x.put(i & ((1 << width) - 1), width)
    x.put(0, 1)
    x.raw(BOOK1[(1, 0, 0, 0)])
    for _ in range((rate_bands[band + 1] - rate_bands[band]) // 4 - 1):
        x.raw(BOOK1[(0, 0, 0, 0)])
    x.raw("111")
    return x.bytes()


def coefficients(bands48):
    """Order-1 filters with every index at both resolutions, compressed and not: the impulse's
    next line over the impulse is minus the coefficient, and each line after scales by it
    again. Returns {(res, compress): {index: [ffmpeg, Apple]}} and the largest departure from
    a geometric run."""
    out, worst = {}, 0.0
    for res in (0, 1):
        for compress in (0, 1):
            width = res + 3 - compress
            idx = list(range(-(1 << (width - 1)), 1 << (width - 1)))
            frames = [frame(bands48, [(49, 1, 0, compress, [i])], 10, res) for i in idx]
            got = {}
            for d in DECODERS:
                for i, y in zip(idx, mono(frames, d)):
                    v = [a / unit(GAIN) for a in lines(y, range(40, 44))]
                    k = -v[1] / v[0]
                    if abs(k) > 0.05:
                        worst = max(worst, abs(-v[2] / v[1] - k))
                    got.setdefault(i, []).append(k)
            out[(res, compress)] = got
    return out, worst


def max_bands(edges, short, decoders_at):
    """Per rate, the band below which a filter reaches: the highest band whose impulse a
    full-length filter spreads, plus one; the decoders that take the rate (`decoders_at`) must
    agree."""
    out = {}
    for i, rate in enumerate(RATES):
        if edges.get(rate) is None:
            continue
        bands = edges[rate][1 if short else 0]
        top = None
        for b in range(len(bands) - 2, -1, -1):
            flt = [(15 if short else 63, 1, 0, 0, [5])]
            f = frame(bands, flt, b, short_window=3 if short else None)
            spread = []
            for d in decoders_at(i):
                y = mono([f], d, i)[0]
                n, off = (256, 448 + 384) if short else (2048, 0)
                v = lines(y, [bands[b], bands[b] + 1], n, off)
                spread.append(abs(v[1]) > 1e-3 * abs(v[0]))
            if len(set(spread)) != 1:
                raise SystemExit("rate %d band %d: the decoders disagree on TNS" % (rate, b))
            if spread[0]:
                top = b + 1
                break
        out[rate] = top
    return out


def lpc(ks):
    """Prediction coefficients from reflection coefficients, by the step-up recursion."""
    a = []
    for m, k in enumerate(ks):
        a = [a[i] + k * a[m - 1 - i] for i in range(m)] + [k]
    return a


def filtered(x, a, start, end, direction):
    """The all-pole filter y[n] = x[n] - sum a[i] y[n - 1 - i], up or down the lines."""
    y = list(x)
    order = range(start, end) if direction == 0 else range(end - 1, start - 1, -1)
    hist = []
    for n in order:
        v = x[n] - sum(ai * hist[-1 - i] for i, ai in enumerate(a) if i < len(hist))
        y[n] = v
        hist.append(v)
    return y


def check_orders(bands48, table, top):
    """Random filters of every order up to the longest both decoders take, against the model;
    returns the largest error over the peak, the longest order taken, and the checks made.
    Filters whose gain is high are left out: near instability the decoders' own float
    rounding takes over."""
    rng = random.Random(3)
    worst, checks = 0.0, 0
    for order in range(1, 13):
        for trial in range(4):
            res = trial % 2
            width = res + 3
            ks = [rng.randrange(-(1 << (width - 2)), 1 << (width - 2)) for _ in range(order)]
            direction = rng.randrange(2)
            x = [0.0] * 1024
            x[bands48[10]] = 1.0
            want = filtered(x, lpc([table[(res, k)] for k in ks]), 0, bands48[top], direction)
            gg = min(196, int(200 + 4 * math.log2(0.5 / sum(abs(v) for v in want))))
            f = frame(bands48, [(49, order, direction, 0, ks)], 10, res, gg=gg)
            peak = max(abs(v) for v in want)
            for d in DECODERS:
                y = mono([f], d)[0]
                v = [a / unit(gg) for a in lines(y, range(bands48[top]))]
                worst = max(worst, max(abs(a - b) for a, b in zip(v, want)) / peak)
                checks += 1
    refused = [order for order in (13, 20, 31)
               if all(mono([frame(bands48, [(49, order, 0, 0, [1] * order)], 10)], d)[0] is None
                      for d in DECODERS)]
    return worst, refused, checks
