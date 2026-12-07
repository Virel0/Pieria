"""Checks parametric stereo's layout and what ffmpeg carries from frame to frame, as
docs/observations/aac-ps-syntax.md records them, with crafted HE-AACv2 frames decoded by ffmpeg
as a black box. Writes ../ps/syntax/pairs.txt: pairs of frame sequences ffmpeg decodes to the
same samples, or to different ones, which the reader's tests read and compare.

    python3 ps_layout_measure.py

Each check compares whole outputs: two streams that code the same thing in two ways decode to
the same samples, bit for bit, when the layout is read as recorded; a field read a bit wide or
narrow throws the rest off. ffmpeg's messages say what it refuses. The code books are
ps_books.rs's (ps_books_measure.py). Parametric stereo is defined only by the paid ISO/IEC
14496-3, so nothing here comes from it or from any decoder's source
(docs/decisions/mp3-and-aac-sources.md). Standard library only; it takes about a minute.
"""

import copy
import os
import random

import ps_probe as pp

HERE = os.path.dirname(os.path.abspath(__file__))
B = pp.load_books(os.path.join(HERE, "ps_books.rs"))
FRAMES = 6
BANDS = [10, 20, 34]
PHASES = [5, 11, 17]
PAIRS = []
# Pairs kept for pairs.txt; the random ones past this are checked but not kept.
KEEP = 120


def say(*parts):
    print(*parts, flush=True)


def steps(values, previous, time, kind):
    """Codewords for `values` across time (from `previous`) or frequency (from 0). `kind` is
    IID_COARSE, IID_FINE, ICC, IPD or OPD."""
    book = B["PS_%s_%s" % (kind, "TIME" if time else "FREQUENCY")]
    out, last = ("1" if time else "0"), 0
    for b, v in enumerate(values):
        d = v - (previous[b] if time else last)
        if kind in ("IPD", "OPD"):
            d %= 8
        out += book[d]
        last = v
    return out


def levels(envs, previous, kind):
    """Envelopes of (time, values), each step from the one before."""
    out = ""
    for time, values in envs:
        out += steps(values, previous, time, kind)
        previous = list(values) + list(previous[len(values):])
    return out


def phases(envs, prev_ipd, prev_opd):
    """IPD/OPD extension block (ID 0, flag set) for envelopes of (time, ipd, opd), then the
    bit after it."""
    out = "00" + "1"
    for time, ipd, opd in envs:
        out += steps(ipd, prev_ipd, time, "IPD") + steps(opd, prev_opd, time, "OPD")
        prev_ipd = list(ipd) + list(prev_ipd[len(ipd):])
        prev_opd = list(opd) + list(prev_opd[len(opd):])
    return out + "0"


def zeros(kind, n):
    return steps([0] * n, [0] * n, False, kind)


def same(a, b, keep=True):
    """Whether ffmpeg decodes two frame sequences to the same samples; kept as a pair."""
    ra, sa = pp.decode(a)
    rb, sb = pp.decode(b)
    out = ra == rb
    if keep:
        PAIRS.append(("same" if out else "differ", a, b))
    return out


def said(frames):
    return pp.decode(frames)[1]


def count(prefix, unit, most=40):
    """The fewest units after `prefix` that read to their end."""
    for n in range(most):
        if pp.complete(lambda pad: [prefix + unit * n] * FRAMES) == "complete":
            return n
    return None


def bands():
    for mode in range(6):
        z = "0" if mode < 3 else "1"
        say("IID mode %d: bands read" % mode, count(pp.header(iid=mode) + "0", z))
        say("ICC mode %d: bands read" % mode, count(pp.header(icc=mode) + "0", "0"))
    for mode in (6, 7):
        say("IID mode %d: ffmpeg says %r" % (mode, said([pp.header(iid=mode) + "0" * 40] * 3)))
        say("ICC mode %d: ffmpeg says %r" % (mode, said([pp.header(icc=mode) + "0" * 40] * 3)))


def phase_bands():
    """IPD/OPD bands: the fewest zero steps (codeword 1) that read to the end of an extension
    whose count leaves fewer than 8 bits over."""
    def fewest(hdr):
        for n in range(20):
            body = "00" + "1" + "0" + "1" * n + "0" + "1" * n + "0"
            if pp.complete(lambda pad: [hdr + pp.extension(body, pad)] * FRAMES) == "complete":
                return n
        return None
    for mode in range(6):
        z = "0" if mode < 3 else "1"
        hdr = pp.header(iid=mode, ext=1) + "0" + z * BANDS[mode % 3]
        say("IID mode %d: IPD/OPD bands" % mode, fewest(hdr))
    for mode in range(3):
        hdr = pp.header(icc=mode, ext=1) + "0" + "0" * BANDS[mode]
        say("IID off from the start, ICC mode %d: IPD/OPD bands" % mode, fewest(hdr))
    first = [pp.header(iid=2) + "0" + "0" * 34] * 3
    for n in (5, 11, 17):
        body = "00" + "1" + "0" + "1" * n + "0" + "1" * n + "0"
        r = pp.complete(lambda pad: first + [pp.header(ext=1) + pp.extension(body, pad)] * 3)
        say("IID off after IID mode 2, %d IPD/OPD bands read to the end: %s" % (n, r == "complete"))


def envelopes():
    for field in range(4):
        hdr = pp.header(iid=1, envelopes=field)
        say("frame class 0, field %d: envelopes" % field, count(hdr, "0" + "0" * 20))
    for field in range(4):
        n = field + 1
        for width in (4, 5, 6):
            borders = [round(32 * (i + 1) / n) - 1 for i in range(n)]
            hdr = pp.header(iid=1, cls=1, envelopes=field)
            bits = hdr + "".join(format(b, "0%db" % width) for b in borders)
            r = pp.complete(lambda pad: [bits + ("0" + "0" * 20) * n] * FRAMES)
            say("frame class 1, %d envelopes, borders %r in %d bits: %s" % (n, borders, width, r))
    for borders in ([5, 5], [5, 4], [0, 31], [3, 7, 7], [9, 8, 20], [1, 2, 3, 4]):
        n = len(borders)
        bits = pp.header(iid=1, cls=1, envelopes=n - 1) + "".join(
            format(b, "05b") for b in borders) + ("0" + "0" * 20) * n
        say("borders %r: ffmpeg says %r" % (borders, said([bits] * 3)))


def orders():
    rng = random.Random(1)
    a, b = [rng.randint(-5, 5) for _ in range(10)], [rng.randint(-5, 5) for _ in range(10)]
    c, d = [rng.randint(0, 7) for _ in range(10)], [rng.randint(0, 7) for _ in range(10)]
    hdr = pp.header(iid=0, icc=0, envelopes=2)
    z = [0] * 34

    def coded(order, t):
        i0, i1 = steps(a, z, False, "IID_COARSE"), steps(b, a + z, t, "IID_COARSE")
        c0, c1 = steps(c, z, False, "ICC"), steps(d, c + z, t, "ICC")
        return hdr + (i0 + i1 + c0 + c1 if order == "blocked" else i0 + c0 + i1 + c1)
    for order in ("blocked", "interleaved"):
        x, y = [coded(order, False)] * FRAMES, [coded(order, True)] * FRAMES
        alike = same(x, y, order == "blocked") and not pp.refused(said(x))
        say("IID and ICC, two envelopes, %s: second envelope across frequency or time decode "
            "alike: %s (ffmpeg says %r)" % (order, alike, said(x)))
    p, q, r, s = ([rng.randint(0, 7) for _ in range(11)] for _ in range(4))
    hdr = pp.header(iid=1, ext=1, envelopes=2) + ("0" + "0" * 20) * 2
    z = [0] * 17

    def coded_p(order, t):
        i0, i1 = steps(p, z, False, "IPD"), steps(q, p + z, t, "IPD")
        o0, o1 = steps(r, z, False, "OPD"), steps(s, r + z, t, "OPD")
        body = "00" + "1" + (i0 + o0 + i1 + o1 if order == "by envelope" else i0 + i1 + o0 + o1)
        return hdr + pp.extension(body + "0")
    for order in ("by envelope", "IPD first"):
        x, y = [coded_p(order, False)] * FRAMES, [coded_p(order, True)] * FRAMES
        alike = same(x, y, order == "by envelope") and not pp.refused(said(x))
        say("IPD and OPD, two envelopes, %s: alike: %s (ffmpeg says %r)" % (order, alike, said(x)))


def extension_loop():
    """What the bits left in the extension after an IPD/OPD block do."""
    rng = random.Random(2)
    hdr = pp.header(iid=1, ext=1) + "0" + "0" * 20
    zero_block = pp.extension(phases([(False, [0] * 11, [0] * 11)], [0] * 17, [0] * 17))
    off = [hdr + zero_block] * FRAMES
    found = {}
    for _ in range(400):
        if all(k in found for k in range(2, 16)):
            break
        p = [rng.randint(0, 7) for _ in range(11)]
        block = phases([(False, p, [0] * 11)], [0] * 17, [0] * 17)[:-1]
        for extra in (0, 8):
            left = (-len(block)) % 8 + extra
            if left in found or left < 2:
                continue
            body = block + "0" * left
            found[left] = same([hdr + pp.extension(body)] * FRAMES, off)
    say("bits after an IPD/OPD block, all zeros, read as a block turning phases off:",
        sorted(found.items()))
    p = [rng.randint(1, 7) for _ in range(11)]
    block = phases([(False, p, [0] * 11)], [0] * 17, [0] * 17)[:-1]
    while (len(block) + 9) % 8:
        p = [rng.randint(1, 7) for _ in range(11)]
        block = phases([(False, p, [0] * 11)], [0] * 17, [0] * 17)[:-1]
    plain = [hdr + pp.extension(block + "0")] * FRAMES
    for tail, what in (("1" + "00000000", "a bit, then ID 0 off"),
                       ("1" + "10" + "000000", "a bit, then ID 2"),
                       ("0" + "01" + "000" + "1" * 12, "a bit, ID 1, then ID 0 off"),
                       ("0" + "11" + "1" * 6, "a bit, then IDs 3")):
        x = [hdr + pp.extension(block + tail, "1")] * FRAMES
        say("after the block, %s: as without %s, phases off %s" % (
            what, same(x, plain), same(x, off, False)))
    long = block + "0" + "11" * 60
    long += "1" * (-len(long) % 8)
    say("an extension of %d bytes (count 15 and 8 more bits), IDs 3 after the block: as "
        "without: %s" % (len(long) // 8, same([hdr + pp.extension(long)] * FRAMES, plain)))
    short = pp.extension("00" + "1" + "0" + "1" * 3)
    say("an IPD/OPD block past its count: ffmpeg says %r" % said([hdr + short] * 3))


def carried():
    rng = random.Random(3)
    z = [0] * 34
    for kind, key in (("IID", "IID_COARSE"), ("ICC", "ICC")):
        lo, hi = (-7, 7) if kind == "IID" else (0, 7)
        for old, new in ((0, 1), (1, 0), (1, 2), (2, 1), (0, 2), (2, 0)):
            older = [rng.randint(lo, hi) for _ in range(34)]
            prev = [rng.randint(lo, hi) for _ in range(34)]

            def hdr(m):
                return pp.header(iid=m) if kind == "IID" else pp.header(icc=m)
            n_old, n_new = BANDS[old], BANDS[new]
            head = ([hdr(new) + steps(older[:n_new], z, False, key)] * 2
                    + [hdr(old) + steps(prev[:n_old], z, False, key)] * 2)
            want = [prev[b] if b < n_old else older[b] for b in range(n_new)]
            hold = hdr(new) + steps([0] * n_new, [0] * n_new, True, key)
            x = head + [hdr(new) + steps(want, want, True, key)] + [hold]
            y = head + [hdr(new) + steps(want, z, False, key)] + [hold]
            say("%s across time from %d to %d bands: by band index, older values past the "
                "last frame's bands: %s" % (kind, n_old, n_new, same(x, y)))
    coarse = [rng.randint(-7, 7) for _ in range(10)]
    head = [pp.header(iid=0) + steps(coarse, z, False, "IID_COARSE")] * 2
    x = head + [pp.header(iid=3) + steps(coarse, coarse, True, "IID_FINE")] * 2
    y = head + [pp.header(iid=3) + steps(coarse, z, False, "IID_FINE")] * 2
    say("IID coarse to fine across time: the same numbers:", same(x, y))
    up = [pp.header(iid=0) + steps(coarse, z, False, "IID_COARSE")] * 2
    for mid, what in ((pp.header(), "a header without IID"),
                      (pp.header(iid=0, envelopes=0), "a frame of no envelopes")):
        for want, name in ((coarse, "kept"), ([0] * 10, "zero")):
            x = up + [mid] * 2 + [pp.header(iid=0) + steps(want, want, True, "IID_COARSE")]
            y = up + [mid] * 2 + [pp.header(iid=0) + steps(want, z, False, "IID_COARSE")]
            say("IID across time after %s: from %s values: %s" % (what, name, same(x, y)))
    phases_carried(rng)


def phases_carried(rng):
    z = [0] * 17
    p, o = [rng.randint(0, 7) for _ in range(17)], [rng.randint(0, 7) for _ in range(17)]

    def hdr(m, ext=1):
        return pp.header(iid=m, ext=ext) + "0" + ("0" if m < 3 else "1") * BANDS[m % 3]

    def block(m, ip, op, time, pi=z, po=z):
        return pp.extension(phases([(time, ip, op)], pi, po))
    pf = hdr(1) + block(1, p[:11], o[:11], False)
    for mid, what in ((hdr(1) + pp.extension("00" + "0" + "0"), "an IPD/OPD flag of 0"),
                      (hdr(1, 0), "a frame without the extension"),
                      (pp.header(iid=1, ext=1, envelopes=0) + pp.extension("00" + "1" + "0"),
                       "a frame of no envelopes")):
        for want, name in ((p[:11], "kept"), ([0] * 11, "zero")):
            wo = o[:11] if name == "kept" else [0] * 11
            x = [pf] * 2 + [mid] * 2 + [hdr(1) + block(1, want, wo, True, want + z, wo + z)]
            y = [pf] * 2 + [mid] * 2 + [hdr(1) + block(1, want, wo, False)]
            say("IPD/OPD across time after %s: from %s values: %s" % (what, name, same(x, y)))
    for old, new in ((2, 1), (1, 2), (0, 2), (2, 0)):
        q, r = [rng.randint(0, 7) for _ in range(17)], [rng.randint(0, 7) for _ in range(17)]
        n_old, n_new = PHASES[old], PHASES[new]
        head = ([hdr(new) + block(new, q[:n_new], r[:n_new], False)] * 2
                + [hdr(old) + block(old, p[:n_old], o[:n_old], False)] * 2)
        wi = [p[b] if b < n_old else q[b] for b in range(n_new)]
        wo = [o[b] if b < n_old else r[b] for b in range(n_new)]
        x = head + [hdr(new) + block(new, wi, wo, True, wi + z, wo + z)]
        y = head + [hdr(new) + block(new, wi, wo, False)]
        say("IPD/OPD across time from %d to %d bands: by band index, older values past: %s"
            % (n_old, n_new, same(x, y)))


def rows():
    """ffmpeg's rows: one per envelope, the first envelope stepping from the last frame's last
    row; an envelope appended after coded borders that end before 31; rows zeroed when IID or
    ICC is off; IPD/OPD stepping from the rows of the last frame with envelopes."""
    rng = random.Random(8)
    z = [0] * 34

    def r(n):
        return [rng.randint(0, 7) for _ in range(n)]

    def icc(mode, cls, field, borders, values):
        h = pp.header(icc=mode, cls=cls, envelopes=field)
        h += "".join(format(b, "05b") for b in borders)
        return h + "".join(steps(v, z, False, "ICC") for v in values)
    for last in (31, 30, 20):
        v, a, b, w = [r(34) for _ in range(4)], [r(34) for _ in range(3)], [r(10) for _ in range(4)], r(34)
        head = [icc(2, 0, 3, [], v), icc(2, 1, 2, [5, 10, last], a), icc(0, 0, 3, [], b)]
        plain = head + [icc(2, 0, 1, [], [w])]
        for name, stale in (("a copy of the last coded row", a[2]), ("the row as it was", v[3])):
            x = head + [pp.header(icc=2) + steps(w, b[3] + stale[10:], True, "ICC")]
            say("coded borders ending at %d, then 4 envelopes of 10 bands: the next frame's "
                "row 3 past band 10 is %s: %s" % (last, name, same(x, plain)))
    w = r(34)
    v = [r(34) for _ in range(4)]
    first = icc(2, 0, 3, [], v)
    plain = pp.header(icc=2) + steps(w, z, False, "ICC")
    for mid, what in ((pp.header(iid=0, envelopes=3) + ("0" + "0" * 10) * 4, "ICC off, 4 envelopes"),
                      (pp.header(icc=2, envelopes=0), "no envelopes")):
        for name, ref in (("zero", z), ("row 3", v[3]), ("row 0", v[0])):
            try:
                x = [first, mid, pp.header(icc=2) + steps(w, ref, True, "ICC")]
            except KeyError:
                continue
            say("after a frame of %s, the next steps from %s: %s" % (what, name,
                                                                     same(x, [first, mid, plain])))
    empty_rows(rng)
    phases_rows(rng)


def empty_rows(rng):
    """A frame of no envelopes: its one held row, a copy of the last frame's last, goes into
    row 0, where a later frame's appended envelope copies it from."""
    z = [0] * 34
    v = [[rng.randint(0, 7) for _ in range(34)] for _ in range(4)]
    a, w = [rng.randint(0, 7) for _ in range(10)], [rng.randint(0, 7) for _ in range(34)]
    head = [pp.header(icc=2, envelopes=3) + "".join(steps(x, z, False, "ICC") for x in v),
            pp.header(icc=2, envelopes=0),
            pp.header(icc=0, cls=1, envelopes=0) + "10100" + steps(a, z, False, "ICC")]
    plain = head + [pp.header(icc=2) + steps(w, z, False, "ICC")]
    for name, row in (("the last frame's last row", v[3]), ("row 0 as it was", v[0])):
        try:
            x = head + [pp.header(icc=2) + steps(w, a + row[10:], True, "ICC")]
        except KeyError:
            continue
        say("no envelopes, then an appended envelope over 10 bands: past band 10 its row "
            "holds %s: %s" % (name, same(x, plain)))


def phases_rows(rng):
    z = [0] * 34
    p = [([rng.randint(0, 7) for _ in range(11)], [rng.randint(0, 7) for _ in range(11)])
         for _ in range(4)]

    def frame(field, envs, ext=1):
        h = pp.header(iid=1, ext=ext, envelopes=field) + ("0" + "0" * 20) * len(envs)
        return h + (pp.extension(phases(envs, z, z)) if ext else "")
    g0 = pp.header(iid=1, ext=1, envelopes=3) + ("0" + "0" * 20) * 4 + pp.extension(
        "001" + "".join(steps(i, z, False, "IPD") + steps(o, z, False, "OPD") for i, o in p) + "0")
    wi, wo = [rng.randint(0, 7) for _ in range(11)], [rng.randint(0, 7) for _ in range(11)]
    head = pp.header(iid=1, ext=1) + "0" + "0" * 20
    plain = head + pp.extension(phases([(False, wi, wo)], z, z))
    one = pp.header(iid=1) + "0" + "0" * 20
    for name, (ri, ro) in (("row 0", p[0]), ("row 3", p[3])):
        x = [g0, one, head + pp.extension(phases([(True, wi, wo)], ri + z, ro + z))]
        say("IPD/OPD after one envelope without the extension step from %s: %s"
            % (name, same(x, [g0, one, plain])))


def held_range():
    """A frame of no envelopes keeps the last row; ffmpeg checks it against the IID mode's
    range over the mode's bands."""
    z = [0] * 34

    def fine(mode, rows_, field):
        return pp.header(iid=mode, envelopes=field) + "".join(
            steps(v, z, False, "IID_FINE") for v in rows_)

    def v(n, at=None):
        x = [1] * n
        if at is not None:
            x[at] = 12
        return x
    cases = {
        "IID 12 in band 0, then coarse, 10 bands": [fine(3, [v(10, 0)], 1), pp.header(iid=0, envelopes=0)],
        "IID 12 in band 15, then coarse, 10 bands": [fine(4, [v(20, 15)], 1), pp.header(iid=0, envelopes=0)],
        "IID 12 in band 15, then coarse, 20 bands": [fine(4, [v(20, 15)], 1), pp.header(iid=1, envelopes=0)],
        "IID 12 in row 3 of 4, then 1 envelope, then coarse": [
            fine(3, [v(10), v(10), v(10), v(10, 0)], 3), fine(3, [v(10)], 1),
            pp.header(iid=0, envelopes=0)],
    }
    for what, frames in cases.items():
        say("%s, no envelopes: ffmpeg says %r" % (what, [m for m in said(frames) if "Last" not in m]))


def refused_modes():
    """Which IID mode the IPD/OPD bands follow after a refused frame: the refused frame's
    header sets IID mode 2 (17 bands) over an older mode 0 (5), and the next header turns IID
    off. Read with each count, only the right one takes ffmpeg to the extension's end with
    either padding."""
    z = [0] * 34
    first = pp.header(iid=0) + steps([1] * 10, z, False, "IID_COARSE")
    refused_frames = {
        "an IID value of 8": pp.header(iid=2) + steps([3] * 33 + [8], z, False, "IID_COARSE"),
        "an ICC value of -1": pp.header(iid=2, icc=0) + steps([1] * 34, z, False, "IID_COARSE")
                              + steps([0] * 9 + [-1], z, False, "ICC"),
        "an IPD/OPD block past its count": pp.header(iid=2, ext=1) + steps(
            [1] * 34, z, False, "IID_COARSE") + pp.extension("00" + "1" + "0" + "111"),
        "falling borders": pp.header(iid=2, cls=1, envelopes=1) + "01001" + "00100"
                           + steps([1] * 34, z, False, "IID_COARSE") * 2,
        "ICC mode 6 after IID mode 2": "1" + "1" + "010" + "1" + "110" + "0" + "001" + "0" * 60,
        "IID mode 6": "1" + "1" + "110" + "0" + "0" + "001" + "0" * 60,
    }

    def after(n, pad):
        body = "00" + "1" + "0" + "1" * n + "0" + "1" * n + "0"
        return pp.header(icc=0, ext=1) + "0" + "0" * 10 + pp.extension(body, pad)
    rng = random.Random(10)
    for what, frame in refused_frames.items():
        own = said([first, first, frame])
        counts = []
        for n in (0, 5, 11, 17):
            a, sa = pp.decode([first, first, frame, after(n, "0"), after(n, "0")])
            b, sb = pp.decode([first, first, frame, after(n, "1"), after(n, "1")])
            if a == b and set(sa) == set(own) and set(sb) == set(own):
                counts.append(n)
        n = counts[0] if counts else 5
        ip, op = [rng.randint(0, 7) for _ in range(n)], [rng.randint(0, 7) for _ in range(n)]
        head = pp.header(icc=0, ext=1) + "0" + "0" * 10
        x = head + pp.extension(phases([(False, ip, op)], [0] * 17, [0] * 17))
        y = head + pp.extension(phases([(True, ip, op)], [0] * 17, [0] * 17))
        say("%s refused (ffmpeg says %r), then IID off: IPD/OPD bands read %r; values coded "
            "across frequency and time decode alike: %s"
            % (what, own, counts, same([first, first, frame, x], [first, first, frame, y])))


def refusals():
    z = [0] * 34
    up = pp.header(iid=0) + steps([1] * 10, z, False, "IID_COARSE")
    upx = pp.header(iid=1, ext=1) + steps([1] * 20, z, False, "IID_COARSE")
    bad = {
        "an IID value of 8": pp.header(iid=0) + steps([3] * 9 + [8], z, False, "IID_COARSE"),
        "an ICC value of -1": pp.header(icc=0) + steps([0] * 9 + [-1], z, False, "ICC"),
        "IID mode 6": pp.header(iid=6) + "0" * 40,
        "data past the extension": pp.header(iid=0, icc=0) + steps([1] * 10, z, False,
                                                                   "IID_COARSE"),
        "falling borders": pp.header(iid=0, cls=1, envelopes=1) + "01001" + "00100"
                            + ("0" + "0" * 10) * 2,
        "an IPD/OPD block past its count": upx + pp.extension("00" + "1" + "0" + "111"),
        "a held IID of 12 under a coarse mode": pp.header(iid=0, envelopes=0),
    }
    fine = pp.header(iid=3) + steps([12] + [1] * 9, z, False, "IID_FINE")
    for what, frame in bad.items():
        if "held" in what:
            up = fine
        message = said([up] * 2 + [frame])
        # Frames without a header after it are taken as without parametric stereo.
        a = [up] * 2 + [frame] + ["0" + "001" + steps([2] * 10, z, False, "IID_COARSE")] * 2
        b = [up] * 2 + [frame] + ["0" + "001" + steps([-3] * 10, z, False, "IID_COARSE")] * 2
        # A header after it starts from zero.
        c = [up] * 2 + [frame] + [pp.header(iid=0) + steps([2] * 10, [0] * 10, True,
                                                           "IID_COARSE")]
        d = [up] * 2 + [frame] + [pp.header(iid=0) + steps([2] * 10, z, False, "IID_COARSE")]
        say("%s: ffmpeg says %r; frames after it without a header decode alike: %s; a header "
            "after it steps from zero: %s" % (what, message, same(a, b), same(c, d)))
    before = ["0" + "001" + steps([2] * 10, z, False, "IID_COARSE")] * 2 + [up] * 3
    without = [None] * 2 + [up] * 3
    say("data before any header decodes as frames without parametric stereo:",
        same(before, without, False))


def across_time(values, previous, kind):
    """Values across time, or across frequency where a step falls outside the time book (after
    a frame in fine steps, a coarse one)."""
    try:
        return steps(values, previous, True, kind)
    except KeyError:
        return steps(values, previous, False, kind)


def new_rows():
    """A reader's carried state as ffmpeg keeps it: a row of values per envelope (five: four
    coded and one appended), and the envelopes the last frame with any held."""
    return {"IID": [[0] * 34 for _ in range(5)], "ICC": [[0] * 34 for _ in range(5)],
            "IPD": [[0] * 17 for _ in range(5)], "OPD": [[0] * 17 for _ in range(5)],
            "previous": 1}


def source(state, e):
    """The row envelope e steps from across time."""
    return e - 1 if e else state["previous"] - 1


def random_frame(rng, modes, state, header):
    """One random frame coded two ways: (across frequency, across time where it can be). Each
    envelope's values are drawn in range; `state` follows the rows as ffmpeg carries them.
    Headers turn IID or ICC off now and then, frames may have no envelopes, and the IPD/OPD
    block may be missing or turned off."""
    iid, icc, ext = modes
    cls = rng.randint(0, 1)
    field = rng.randint(0, 3)
    n = field + 1 if cls else [0, 1, 2, 4][field]
    held = state["IID"][state["previous"] - 1][:BANDS[(iid or 0) % 3]]
    if not n and iid is not None and iid < 3 and max(map(abs, held)) > 7:
        field, n = 1, 1  # a frame ffmpeg refuses ("iid_par invalid"); held_range() checks it
    head = (pp.header(iid=iid, icc=icc, ext=ext, cls=cls, envelopes=field) if header
            else "0" + str(cls) + format(field, "02b"))
    borders = sorted(rng.sample(range(32), n)) if cls else []
    head += "".join(format(v, "05b") for v in borders)
    parts = [head, head]
    iid_key, limit = ("IID_FINE", 15) if (iid or 0) >= 3 else ("IID_COARSE", 7)
    for kind, mode, key, low, high in (("IID", iid, iid_key, -limit, limit),
                                       ("ICC", icc, "ICC", 0, 7)):
        if mode is None:
            state[kind] = [[0] * 34 for _ in range(5)]
            continue
        nb = BANDS[mode % 3]
        for e in range(n):
            v = [rng.randint(low, high) for _ in range(nb)]
            ref = state[kind][source(state, e)]
            parts[0] += steps(v, ref, False, key)
            parts[1] += across_time(v, ref, key)
            state[kind][e][:nb] = v
    if ext:
        choice = rng.random()
        if choice < 0.15:
            body = ["00" + "0" + "0"] * 2
            for kind in ("IPD", "OPD"):
                state[kind] = [[0] * 17 for _ in range(5)]
        elif choice < 0.25:
            body = ["11", "11"]
        else:
            body = ["00" + "1", "00" + "1"]
            nph = PHASES[state["iid_mode"] % 3] if state.get("iid_mode") is not None else 0
            for e in range(n):
                src = source(state, e)
                for kind in ("IPD", "OPD"):
                    v = [rng.randint(0, 7) for _ in range(nph)]
                    ref = state[kind][src] if kind == "IPD" else state[kind][src]
                    body[0] += steps(v, ref, False, kind)
                    body[1] += steps(v, ref, True, kind)
                    state[kind][e][:nph] = v
            body = [b + "0" for b in body]
        parts = [p + pp.extension(b) for p, b in zip(parts, body)]
    if cls and n and borders[-1] < 31:
        for kind in ("IID", "ICC", "IPD", "OPD"):
            state[kind][n] = list(state[kind][n - 1])
        n += 1
    if not n:
        # A frame of no envelopes holds one: a copy of the last frame's last row.
        for kind in ("IID", "ICC", "IPD", "OPD"):
            state[kind][0] = list(state[kind][state["previous"] - 1])
        n = 1
    state["previous"] = n
    return parts


def random_sequences(count, seed=4):
    """Random sequences of frames, each coded across frequency and across time where it can
    be: (a, b). Headers come now and then, frames kept to what a fill element holds with the
    SBR data before them."""
    rng = random.Random(seed)
    for _ in range(count):
        a, b = [], []
        state = new_rows()
        for f in range(FRAMES):
            header = f == 0 or rng.random() < 0.3
            if header:
                modes = tuple(m if rng.random() < 0.85 else None
                              for m in (rng.randint(0, 5), rng.randint(0, 5))) + (
                                  int(rng.random() < 0.8),)
                if modes[0] is not None:
                    state["iid_mode"] = modes[0]
            while True:
                saved = copy.deepcopy(state)
                x, y = random_frame(rng, modes, state, header)
                if max(len(x), len(y)) < 1600:
                    break
                state = saved
            a.append(x)
            b.append(y)
        yield a, b


def random_pairs(count=150):
    """Random sequences coded two ways, which must decode alike."""
    alike = 0
    for a, b in random_sequences(count):
        if same(a, b, keep=len(PAIRS) < KEEP) and not pp.refused(said(a)):
            alike += 1
    say("random frames coded across frequency and across time decode alike: %d of %d"
        % (alike, count))


def steady_pairs(rng, iid, icc, envelopes, ext):
    """Six frames of fixed modes and envelope count, coded across frequency and across time."""
    a, b = [], []
    rows = {k: [0] * 34 for k in ("IID", "ICC", "IPD", "OPD")}
    key, limit = ("IID_FINE", 15) if iid >= 3 else ("IID_COARSE", 7)
    field = [0, 1, 2, 4].index(envelopes)
    for _ in range(FRAMES):
        x = y = pp.header(iid=iid, icc=icc, ext=ext, envelopes=field)
        for kind, k, n, low, high in (("IID", key, BANDS[iid % 3], -limit, limit),
                                      ("ICC", "ICC", BANDS[icc % 3], 0, 7)):
            for _ in range(envelopes):
                v = [rng.randint(low, high) for _ in range(n)]
                x += steps(v, rows[kind], False, k)
                y += across_time(v, rows[kind], k)
                rows[kind] = v + rows[kind][n:]
        if ext:
            bx = by = "001"
            for _ in range(envelopes):
                for kind in ("IPD", "OPD"):
                    v = [rng.randint(0, 7) for _ in range(PHASES[iid % 3])]
                    bx += steps(v, rows[kind], False, kind)
                    by += steps(v, rows[kind], True, kind)
                    rows[kind] = v + rows[kind][len(v):]
            x += pp.extension(bx + "0")
            y += pp.extension(by + "0")
        a.append(x)
        b.append(y)
    return a, b


def audiotoolbox():
    """AudioToolbox as a second decoder: frames of fixed modes coded across frequency and
    across time, then the random sequences above, which change modes and carry rows."""
    rng = random.Random(6)
    alike = total = 0
    for iid, icc, envelopes, ext in ((1, 1, 1, 0), (1, 1, 1, 1), (4, 4, 1, 0), (0, 0, 2, 0),
                                     (1, 1, 4, 0), (2, 2, 1, 0), (5, 5, 1, 0), (1, 1, 2, 1),
                                     (2, 2, 1, 1), (3, 0, 4, 1)):
        for _ in range(3):
            a, b = steady_pairs(rng, iid, icc, envelopes, ext)
            out = pp.audiotoolbox(a)
            alike += out is not None and out == pp.audiotoolbox(b)
            total += 1
    say("AudioToolbox, fixed modes, across frequency and across time decode alike: %d of %d"
        % (alike, total))
    alike = 0
    for a, b in random_sequences(30):
        out = pp.audiotoolbox(a)
        alike += out is not None and out == pp.audiotoolbox(b)
    say("AudioToolbox, the first 30 random sequences: alike in %d" % alike)


def write():
    path = os.path.join(HERE, "..", "ps", "syntax", "pairs.txt")

    def padded(f):
        bits = ("10" + f + "0" * (-(len(f) + 2) % 8))[2:]
        return "%d:%s" % (len(bits), format(int("1" + bits + "0" * (-len(bits) % 8), 2), "x")[1:]
                          if bits else "")
    with open(path, "w") as out:
        out.write("# Frame sequences ffmpeg decodes to the same samples or to different ones,\n"
                  "# written by tables/ps_layout_measure.py: each frame's parametric stereo\n"
                  "# data after its extension ID, to the extension's end: its length in bits, then\n"
                  "# the bits in hexadecimal, padded with zeros.\n")
        for verdict, a, b in PAIRS:
            if None in a or None in b:
                continue
            out.write("%s %s | %s\n" % (verdict, ",".join(map(padded, a)),
                                        ",".join(map(padded, b))))
    say("wrote pairs.txt: %d pairs" % len(PAIRS))


def main():
    bands()
    phase_bands()
    envelopes()
    orders()
    extension_loop()
    carried()
    rows()
    held_range()
    refused_modes()
    refusals()
    random_pairs()
    audiotoolbox()
    write()


if __name__ == "__main__":
    main()
