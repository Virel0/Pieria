"""The Huffman code books, found by searching each code tree with crafted frames (used by
measure.py). docs/observations/aac-tables.md says why each search finds what it does.

Spectral books: a mono frame whose first band (or first two, for books of four values a
codeword) uses the book, its spectral bits a candidate prefix P followed by ones. The decoder
reads the codeword on the all-ones path below P, so the frame always parses. P is a codeword
exactly when the first codeword's values are the same with P and with P then a zero: below an
inner node the two read different codewords.
"""

import json
import math
import random
import sys

from probe import (Bits, DECODERS, ics_long, lines, mono, quantized, section)

# Global gains putting each book's largest value well inside 16-bit output.
GAIN = {1: 184, 2: 184, 3: 184, 4: 184, 5: 180, 6: 180, 7: 176, 8: 176, 9: 172, 10: 172,
        11: 164}
# Values a codeword sets: four in books 1 to 4, two in the rest.
DIM = {b: 4 if b <= 4 else 2 for b in range(1, 12)}
SIGNED = {1, 2, 5, 6}
# The scale factor codeword of difference 0, as the scale factor search finds it.
SF_ZERO = "0"
TOLERANCE = 0.02


def spectral_frame(book, spec, gg, tail="1" * 48):
    """Book `book` over the first one or two bands, spectral bits `spec` then `tail`."""
    bands = 2 if DIM[book] == 4 else 1
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, bands)
    section(x, book, bands)
    x.raw(SF_ZERO * bands).raw("000").raw(spec).raw(tail)
    return x.bytes()


def first_values(y, book):
    """The first codeword's values from a decoded span, or None when they aren't integers."""
    if y is None:
        return None
    q = quantized(lines(y, range(DIM[book])), GAIN[book])
    if any(abs(abs(v) - round(abs(v))) > TOLERANCE for v in q):
        return None
    return [round(v) for v in q]


def probe_pairs(book, prefixes):
    """For each prefix, both decoders' first values with P and with P then a zero."""
    frames = []
    for p in prefixes:
        frames += [spectral_frame(book, p, GAIN[book]), spectral_frame(book, p + "0", GAIN[book])]
    out = {}
    for d in DECODERS:
        ys = mono(frames, d)
        out[d] = [(first_values(ys[2 * i], book), first_values(ys[2 * i + 1], book))
                  for i in range(len(prefixes))]
    return out


def search_spectral(book):
    """Codewords and values of one book; codewords holding 16 in book 11 are left to
    `search_escapes`, which gets the nodes the all-ones path can't finish below."""
    codes, left, frontier = {}, [], [""]
    while frontier:
        got = probe_pairs(book, frontier)
        nxt = []
        for i, p in enumerate(frontier):
            pair = got[DECODERS[0]][i]
            if pair != got[DECODERS[1]][i]:
                raise SystemExit("book %d: the decoders disagree below %r" % (book, p))
            a, b = pair
            if a is None or b is None:
                # An escape on the all-ones path never ends. If only P0's probe failed, P is a
                # node below which the zero branch reads normally.
                if b is None and p:
                    left.append(p)
                else:
                    nxt += [p + "0", p + "1"]
                continue
            same = a == b if book in SIGNED else [abs(v) for v in a] == [abs(v) for v in b]
            if p and same:
                codes[p] = a if book in SIGNED else [abs(v) for v in a]
            elif len(p) > 24:
                raise SystemExit("book %d: no codeword by %r" % (book, p))
            else:
                nxt += [p + "0", p + "1"]
        frontier = nxt
    return codes, left


def escape_frame(code, nsign, nesc, after):
    """Book 11 with `code`, positive signs, escapes of 16, then the codeword `after`."""
    return spectral_frame(11, code + "0" * nsign + "00000" * nesc + after, GAIN[11], tail="111")


def search_escapes(codes, roots):
    """Book 11's codewords below `roots`: a candidate is a codeword when a frame built from it,
    its sign bits and its escapes, then a known codeword, decodes as built, with two different
    known codewords after it."""
    zero = [c for c, v in codes.items() if v == [0, 0]][0]
    other, other_v = sorted(((c, v) for c, v in codes.items() if v[0] and v[1]),
                            key=lambda cv: len(cv[0]))[0]
    found, stack = {}, list(roots)
    while stack:
        p = stack.pop()
        v = escape_leaf(p, zero, other, other_v)
        if v is not None:
            found[p] = v
        elif len(p) > 20:
            raise SystemExit("book 11: no codeword by %r" % p)
        else:
            stack += [p + "0", p + "1"]
    return found


def escape_leaf(p, zero, other, other_v):
    for nsign in (0, 1, 2):
        for nesc in range(nsign + 1):
            first = decode_both(escape_frame(p, nsign, nesc, zero))
            if first is None or first[2:] != [0, 0]:
                continue
            v = first[:2]
            if sum(1 for x in v if x) != nsign or v.count(16) != nesc:
                continue
            second = decode_both(escape_frame(p, nsign, nesc, other + "00"))
            if second == v + other_v:
                return v
    return None


def decode_both(frame):
    """The four values a book 11 frame's first band holds, when both decoders agree."""
    got = []
    for d in DECODERS:
        y = mono([frame], d)[0]
        if y is None:
            return None
        q = quantized(lines(y, range(4)), GAIN[11])
        if any(abs(abs(v) - round(abs(v))) > TOLERANCE for v in q):
            return None
        got.append([round(v) for v in q])
    return got[0] if got[0] == got[1] else None


def sf_frame(codes, gg):
    """Bands of book 1, each holding (1, 0, 0, 0), with the scale factor codewords `codes`."""
    n = len(codes)
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, n)
    section(x, 1, n)
    x.raw("".join(codes)).raw("000").raw(ONE * n).raw("111")
    return x.bytes()


ONE = None  # book 1's codeword for (1, 0, 0, 0), set by measure.py from the search


def sf_values(y, gg, n):
    """The scale factor of each of n bands a frame from `sf_frame` shows, less gg, or None when
    it isn't the frame as built: line 4b alone in band b, positive."""
    if y is None:
        return None
    v = lines(y, range(4 * n))
    big = max(abs(x) for x in v)
    if big == 0 or any(v[4 * b] <= 0 for b in range(n)):
        return None
    if any(abs(x) > 1e-4 * big for i, x in enumerate(v) if i % 4):
        return None
    return [4 * math.log2(v[4 * b]) + 200 - gg for b in range(n)]


def search_sf():
    """The scale factor book through ffmpeg's float output, wide enough for every difference;
    then every codeword again through both decoders, followed by the codeword of difference 0,
    at a gain that puts it mid-range. Returns the book and the largest distance from an integer."""
    codes, frontier = {}, ["0", "1"]
    while frontier:
        ys = mono([sf_frame([p], 150) for p in frontier], DECODERS[0])
        nxt = []
        for p, y in zip(frontier, ys):
            d = sf_values(y, 150, 1)
            if d is not None and abs(d[0] - round(d[0])) < 0.01:
                codes[p] = round(d[0])
            elif len(p) > 24:
                raise SystemExit("scale factors: no codeword by %r" % p)
            else:
                nxt += [p + "0", p + "1"]
        frontier = nxt
    zero = [c for c, d in codes.items() if d == 0][0]
    worst = 0.0
    items = sorted(codes.items())
    for dec in DECODERS:
        frames = [sf_frame([c, zero], 176 - d) for c, d in items]
        for (c, d), y in zip(items, mono(frames, dec)):
            got = sf_values(y, 176 - d, 2)
            if got is None or any(abs(g - d) > 0.05 for g in got):
                raise SystemExit("scale factor %r (%d): %s gave %s" % (c, d, dec, got))
            worst = max(worst, max(abs(g - d) for g in got))
    return codes, worst


def verify_spectral(book, codes, edges, seed):
    """Every codeword again, in shuffled order and with random signs, filling the first bands at
    another gain: both decoders must give the values the book says. `edges` are the 48 kHz
    long-window band edges. Returns the largest distance from the values."""
    rng = random.Random(seed)
    items = list(codes.items())
    rng.shuffle(items)
    zero = [c for c, v in codes.items() if not any(v)][0]
    gg, worst = GAIN[book] - 8, 0.0
    for start in range(0, len(items), 24):
        x, want = _verify_frame(book, items[start:start + 24], zero, edges, gg, rng)
        for d in DECODERS:
            y = mono([x], d)[0]
            if y is None:
                raise SystemExit("book %d: a verifying frame didn't decode by %s" % (book, d))
            for a, b in zip(quantized(lines(y, range(len(want))), gg), want):
                if abs(a - b) > TOLERANCE * max(1, abs(b)):
                    raise SystemExit("book %d: %s gave %.3f for %d" % (book, d, a, b))
                worst = max(worst, abs(a - b) / max(1, abs(b)))
    return worst


def _verify_frame(book, chunk, zero, edges, gg, rng):
    dim = DIM[book]
    nb = next(i for i, e in enumerate(edges) if e >= len(chunk) * dim)
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, nb)
    section(x, book, nb)
    x.raw(SF_ZERO * nb).raw("000")
    want = []
    for code, values in chunk:
        x.raw(code)
        for v in values:
            negative = book not in SIGNED and v != 0 and rng.random() < 0.5
            if book not in SIGNED and v:
                x.put(1 if negative else 0, 1)
            want.append(-v if negative else v)
        x.raw("00000" * sum(1 for v in values if book == 11 and v == 16))
    for _ in range((edges[nb] - len(want)) // dim):
        x.raw(zero)
    want += [0] * (edges[nb] - len(want))
    x.put(7, 3)
    return x.bytes(), want


def check_escapes(codes11):
    """Book 11's escape: after a 16's codeword and sign bits, N ones, a zero and N + 4 bits give
    2^(N + 4) plus those bits. Tried for N from 0 to 8 with several bit patterns, as the first
    and the second value of a pair, through both decoders; N = 9 must be refused by both.
    Returns the largest error in quantized units over the value, and the checks made."""
    by_value = {tuple(v): c for c, v in codes11.items()}
    rng = random.Random(1)
    worst, checks = 0.0, 0
    for n in range(9):
        for bits in sorted({0, 1, (1 << (n + 4)) - 1, rng.randrange(1 << (n + 4))}):
            q = (1 << (n + 4)) + bits
            esc = "1" * n + "0" + format(bits, "0%db" % (n + 4))
            # The escape belongs to the 16; signs come first, one per non-zero value.
            for code, signs, want in ((by_value[(16, 0)], "1", (-q, 0)),
                                      (by_value[(0, 16)], "0", (0, q))):
                gg = int(200 - 4 * math.log2(q ** (4 / 3)) - 8)
                frame = spectral_frame(11, code + signs + esc + by_value[(0, 0)], gg, tail="111")
                for d in DECODERS:
                    y = mono([frame], d)[0]
                    if y is None:
                        raise SystemExit("escape %d: %s refused it" % (q, d))
                    # The other value is 0: next to an escape it sits below AudioToolbox's 16 bits,
                    # so it is checked as small beside the escape rather than as a value.
                    v = lines(y, range(2))
                    big = 0 if want[0] else 1
                    got = quantized([v[big]], gg)[0]
                    if abs(v[1 - big]) > 1e-3 * abs(v[big]):
                        raise SystemExit("escape %d: %s set the other value" % (q, d))
                    worst = max(worst, abs(got - want[big]) / q)
                    checks += 1
    nine = spectral_frame(11, by_value[(16, 0)] + "0" + "1" * 9 + "0" * 14 + by_value[(0, 0)],
                          140, tail="111")
    if any(mono([nine], d)[0] is not None for d in DECODERS):
        raise SystemExit("an escape of nine ones decoded")
    return worst, checks
