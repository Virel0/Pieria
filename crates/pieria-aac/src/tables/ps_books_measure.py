"""Measures parametric stereo's ten Huffman code books with crafted HE-AACv2 frames decoded by
ffmpeg as a black box, and writes ps_books.rs.

    python3 ps_books_measure.py

docs/observations/aac-ps-syntax.md records the method and the result. In short: a prefix is a
codeword when frames coding it, then values known to be zero, decode to the same samples
whatever bits pad the extension after them, and ffmpeg refuses neither. Searching the binary
tree that way finds every codeword. Its value is read from the output: the level difference
between the channels (IID), how much of the mono signal their mean keeps (ICC), or their phase
(IPD, OPD). A prefix that only codes values ffmpeg refuses is tried again after a codeword in
the first band has moved the values to the other end of their range.

Parametric stereo is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or
from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it
takes about ten minutes.
"""

import collections
import itertools
import os

import ps_probe as pp

HERE = os.path.dirname(os.path.abspath(__file__))
FRAMES = 7
STEADY = range(pp.STEADY, FRAMES)
IID_BANDS = 20
PHASE_BANDS = 11
LONGEST = 24


def say(*parts):
    print(*parts, flush=True)


class Book:
    """One code book's search: `frames(code, pad, base, values)` gives the frames for a prefix
    with the values moved to `base` first (`values`: the code fills every band, for reading
    its value), `read(raw)` the readout, `bases` the base values to try."""

    def __init__(self, name, frames, read, bases):
        self.name, self.frames, self.read, self.bases = name, frames, read, bases


def search(book):
    """Every codeword of `book`: {codeword: (base, readout)}, by the method above."""
    found, deferred = {}, []
    queue = collections.deque(["0", "1"])
    for bases in ([0], book.bases):
        while queue:
            code = queue.popleft()
            results = {b: pp.complete(lambda pad, b=b: book.frames(code, pad, b, False))
                       for b in bases}
            hit = [b for b, r in results.items() if r == "complete"]
            if hit:
                raw = pp.decode(book.frames(code, "0", hit[0], True))[0]
                found[code] = (hit[0], book.read(raw))
            elif all(r == "illegal" for r in results.values()) and bases == [0]:
                deferred.append(code)
            elif len(code) < LONGEST:
                queue.extend([code + "0", code + "1"])
            else:
                raise ValueError("%s: no codeword under %s" % (book.name, code))
        queue = collections.deque(deferred)
    return found


def kraft(codes):
    return sum(2.0 ** -len(c) for c in codes)


def zero(frames_of, reference):
    """The shortest code whose repetition decodes exactly as `reference`: a step of zero."""
    want = pp.decode(reference)[0]
    for n in range(1, 5):
        for t in itertools.product("01", repeat=n):
            c = "".join(t)
            raw, said = pp.decode(frames_of(c))
            if raw == want and not pp.refused(said):
                return c
    raise ValueError("no zero codeword")


def steps_books(name, hdr, low, high, read, order):
    """The books across frequency and time of values `low` to `high` in 20 bands under header
    bits `hdr`, `read` reading the last band's level, `order` 1 if levels rise with the
    value, -1 if they fall. Returns the levels by value and both books."""
    off = [pp.header()] * FRAMES
    z = zero(lambda c: [hdr + "0" + c * IID_BANDS] * FRAMES, off)
    one = {}

    def frames_f(code, pad, b, value):
        # A base: |b| steps of one, then the code, then zeros; the last band holds b + step.
        head = one[1 if b > 0 else -1] * abs(b) if b else ""
        return [hdr + "0" + head + code + z * (IID_BANDS - 1 - abs(b))] * FRAMES

    # The first pass finds the steps from zero that keep in range. The smallest levels
    # either side of zero are steps of one; repeating one in the first k bands puts k in
    # the last, which gives each value's level.
    found = search(Book(name + " across frequency", frames_f, read, [0]))
    zero_level = found[z][1]
    ups = [(v, c) for c, (_, v) in found.items() if (v - zero_level) * order > 0]
    downs = [(v, c) for c, (_, v) in found.items() if (v - zero_level) * order < 0]
    one[1] = min(ups, key=lambda vc: abs(vc[0] - zero_level))[1]
    if downs:
        one[-1] = min(downs, key=lambda vc: abs(vc[0] - zero_level))[1]
    levels = {0: zero_level}
    for k in range(low, high + 1):
        if k:
            raw = pp.decode([hdr + "0" + one[1 if k > 0 else -1] * abs(k)
                             + z * (IID_BANDS - abs(k))] * FRAMES)[0]
            levels[k] = read(raw)
    index = {v: k for k, v in levels.items()}
    if len(index) != len(levels):
        raise ValueError(name + " levels: %r" % levels)
    found = search(Book(name + " across frequency", frames_f, read, [low, high]))
    freq = {c: index[v] - b for c, (b, v) in found.items()}
    df = {v: c for c, v in freq.items()}

    def uniform(b):
        return [hdr + "0" + df[b] + z * (IID_BANDS - 1)]

    zt = zero(lambda c: uniform(0) * 3 + [hdr + "1" + c * IID_BANDS] * (FRAMES - 3),
              uniform(0) * FRAMES)

    def frames_t(code, pad, b, value):
        step = code * IID_BANDS if value else code + zt * (IID_BANDS - 1)
        return uniform(b) * 3 + [hdr + "1" + step] + [hdr + "1" + zt * IID_BANDS] * (FRAMES - 4)

    found = search(Book(name + " across time", frames_t, read, [low, high]))
    time = {c: index[v] - b for c, (b, v) in found.items()}
    return levels, freq, time


def iid_books(mode, limit):
    """The IID books for an IID mode of 20 bands, values -limit to limit."""
    return steps_books("IID", pp.header(iid=mode), -limit, limit,
                       lambda raw: round(pp.level(raw, STEADY), 2), 1)


def icc_books(mono):
    """The ICC books, ICC mode 1 (20 bands), values 0 to 7."""
    return steps_books("ICC", pp.header(icc=1), 0, 7,
                       lambda raw: round(pp.share(raw, mono, STEADY), 4), -1)


def phase_books(kind, mono):
    """The IPD or OPD books across frequency and time, IID mode 1 (11 phase bands); the other
    phase stays zero."""
    hdr = pp.header(iid=1, ext=1) + "0" + "0" * IID_BANDS

    def frame(code, time=False, other=None, pad="0"):
        o = other or zeros[0]
        ipd, opd = (code, o) if kind == "ipd" else (o, code)
        t = "1" if time else "0"
        ti, to = (t, zeros[1]) if kind == "ipd" else (zeros[1], t)
        return hdr + pp.extension("00" + "1" + ti + ipd + to + opd, pad)

    off = [hdr[:6] + "0" + hdr[7:]] * FRAMES
    zeros = ["", "0"]
    zf = zero(lambda c: [hdr + pp.extension("00" + "1" + "0" + c * PHASE_BANDS + "0"
                                            + c * PHASE_BANDS)] * FRAMES, off)
    zeros[0] = zf * PHASE_BANDS

    def read(raw):
        return round(pp.phase(raw, mono, STEADY, kind)) % 8

    def frames_f(code, pad, b, value):
        return [frame(code + zf * (PHASE_BANDS - 1), pad=pad)] * FRAMES

    found = search(Book(kind.upper() + " across frequency", frames_f, read, [0]))
    freq = {c: v for c, (_, v) in found.items()}
    one = [c for c, v in freq.items() if v == 1][0]
    base = frame(one + zf * (PHASE_BANDS - 1))
    zt = zero(lambda c: [base] * 3 + [frame(c * PHASE_BANDS, True)] * (FRAMES - 3),
              [base] * FRAMES)

    def frames_t(code, pad, b, value):
        step = code * PHASE_BANDS if value else code + zt * (PHASE_BANDS - 1)
        return ([base] * 3 + [frame(step, True, pad=pad)]
                + [frame(zt * PHASE_BANDS, True)] * (FRAMES - 4))

    found = search(Book(kind.upper() + " across time", frames_t, read, [0]))
    time = {c: (v - 1) % 8 for c, (_, v) in found.items()}
    return freq, time


def check(name, book, values):
    k = kraft(book)
    got = sorted(book.values())
    say("%s: %d codewords, Kraft sum %r, values %d to %d" % (name, len(book), k, got[0], got[-1]))
    if k != 1.0 or got != sorted(values):
        raise ValueError(name + " incomplete")


NAMES = [
    ("PS_IID_COARSE_FREQUENCY", "IID in coarse steps (IID modes 0 to 2), across frequency"),
    ("PS_IID_COARSE_TIME", "IID in coarse steps, across time"),
    ("PS_IID_FINE_FREQUENCY", "IID in fine steps (IID modes 3 to 5), across frequency"),
    ("PS_IID_FINE_TIME", "IID in fine steps, across time"),
    ("PS_ICC_FREQUENCY", "ICC, across frequency"),
    ("PS_ICC_TIME", "ICC, across time"),
    ("PS_IPD_FREQUENCY", "IPD, across frequency, in steps modulo 8"),
    ("PS_IPD_TIME", "IPD, across time, in steps modulo 8"),
    ("PS_OPD_FREQUENCY", "OPD, across frequency, in steps modulo 8"),
    ("PS_OPD_TIME", "OPD, across time, in steps modulo 8"),
]


def write(books):
    out = ["//! Parametric stereo's Huffman code books: IID in coarse and fine steps, ICC, IPD and",
           "//! OPD, each across frequency and across time. Measured from ffmpeg's decoder by",
           "//! `ps_books_measure.py`, which wrote this file (`docs/observations/aac-ps-syntax.md`).",
           ""]
    for (name, doc), book in zip(NAMES, books):
        items = sorted(book.items(), key=lambda kv: (len(kv[0]), kv[0]))
        out.append("/// %s." % doc)
        out.append("/// Codeword, length, value in steps; shortest first.")
        out.append("#[rustfmt::skip]")
        out.append("pub static %s: [(u32, u8, i8); %d] = [" % (name, len(items)))
        cells = ["(0b%s, %d, %d)" % (c, len(c), v) for c, v in items]
        for i in range(0, len(cells), 6):
            out.append("    " + ", ".join(cells[i:i + 6]) + ",")
        out.append("];")
        out.append("")
    with open(os.path.join(HERE, "ps_books.rs"), "w") as f:
        f.write("\n".join(out[:-1]) + "\n")


def main():
    mono = pp.decode([None] * FRAMES)[0]
    levels, cf, ct = iid_books(1, 7)
    say("IID coarse levels (dB by value):", sorted(levels.items()))
    check("IID coarse across frequency", cf, range(-14, 15))
    check("IID coarse across time", ct, range(-14, 15))
    levels, ff, ft = iid_books(4, 15)
    say("IID fine levels (dB by value):", sorted(levels.items()))
    check("IID fine across frequency", ff, range(-30, 31))
    check("IID fine across time", ft, range(-30, 31))
    levels, icf, ict = icc_books(mono)
    say("ICC levels (share of the mono signal in the mean, by value):", sorted(levels.items()))
    check("ICC across frequency", icf, range(-7, 8))
    check("ICC across time", ict, range(-7, 8))
    ipf, ipt = phase_books("ipd", mono)
    check("IPD across frequency", ipf, range(8))
    check("IPD across time", ipt, range(8))
    opf, opt = phase_books("opd", mono)
    check("OPD across frequency", opf, range(8))
    check("OPD across time", opt, range(8))
    write([cf, ct, ff, ft, icf, ict, ipf, ipt, opf, opt])
    say("wrote ps_books.rs")


if __name__ == "__main__":
    main()
