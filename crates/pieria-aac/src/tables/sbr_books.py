"""SBR's Huffman code books for envelopes, found by searching each code tree with crafted
frames (used by sbr_measure.py). docs/observations/aac-sbr-tables.md says why each search finds
what it does.

A probe is a mono frame of several envelopes at low frequency resolution, six bands each with
the header used here. One envelope holds the codes under test in its bands; a later envelope
starts with a raw value, the ruler, followed by the book's all-zeros codeword. When the codes
are whole codewords, the decoder reads the ruler where it was written and that envelope comes
out exactly as in a calibration frame; when the last code is only a prefix, the decoder reads
on into the ruler, and that envelope comes out tens of decibels away. The probed band's level
against the calibration frame's gives the codes' sum, in steps.

A codeword whose value can't be read alone, because it would take its band out of the range
both decoders decode or too far below its neighbour for AudioToolbox to show, is read in a
chain: known codewords after it bring the last band back near the others.
"""

import math

import sbr_probe as sp

# Start 8, stop 8 and one noise band at 24000 Hz give 6 low-resolution bands; the reference
# band (3) and the last band (5) are read between their edges (aac-sbr.md, "Frequency bands").
BAND_REF = range(25, 27)
BAND_LAST = range(35, 39)
N_LOW = 6
# No limiter (limiter gains 3), so each band keeps its own level (aac-sbr.md, "The header").
EXTRA1 = (2, 1, 0)
EXTRA2 = (2, 3, 1, 1)
# Band values both decoders decode in these frames: below 0 ffmpeg refuses the frame, and far
# above the top AudioToolbox drops it (aac-sbr.md, "Envelope values").
TOP = {1: 31, 0: 62}
# How far a measured sum may sit from a whole step, and the ruler from its calibration.
TOLERANCE = 0.3


class Book:
    """An envelope code tree's context: 3 dB (amp 1) or 1.5 dB (amp 0) steps, across
    frequency ("f") or time ("t")."""

    def __init__(self, amp, direction):
        self.amp, self.direction = amp, direction
        self.width = 6 if amp else 7
        self.step = 10 * math.log10(2) * (1 if amp else 0.5)

    def raw(self, v):
        return format(v, "0%db" % self.width)

    def ruler(self, base):
        """A raw value near `base` that reads at least two steps away when read 1 to
        `width` bits late."""
        mask = (1 << self.width) - 1
        for r in sorted(range(1, mask + 1), key=lambda r: (abs(r - base - 4), r)):
            if all(abs(((r << m) & mask) - r) >= 2 for m in range(1, self.width + 1)):
                return r
        raise ValueError(base)


def frame(book, codes, base, fzero, tzero, ruler=None):
    """The probe's frames. Across frequency: two envelopes, the codes in the first one's
    bands 1 to 5 after `base`, then the ruler. Across time: four envelopes, the first flat at
    `base`, the next two coded across time (each a list of six codes, or None for the
    all-zeros codeword), then the ruler."""
    flat = book.raw(base) + fzero * (N_LOW - 1)
    ruler = book.raw(book.ruler(base) if ruler is None else ruler) + fzero * (N_LOW - 1)
    hdr = sp.header(amp=book.amp, extra1=EXTRA1, extra2=EXTRA2)
    if book.direction == "f":
        env = book.raw(base) + "".join(codes) + ruler
        data = sp.single(sp.fixfix(2, 0), "0000", "00", env, "10000" * 2)
    else:
        second, third = codes
        env = flat + "".join(second or [tzero] * N_LOW) + "".join(third or [tzero] * N_LOW)
        data = sp.single(sp.fixfix(4, 0), "0110" + "00", "00", env + ruler, "10000" * 2)
    return sp.frames(hdr, data)


def level(y, d, part, parts, band):
    e = sp.span(y, d, 2, part, parts)
    return sp.db(sum(e[k] for k in band) / len(band))


def read(book, codes, base, fzero, tzero, ruler=None):
    """Each decoder's (last band, ruler) levels in dB: the last band where the codes end, and
    the reference band where the ruler is. None where a decoder dropped a frame. Across time
    the last band is read from a second frame whose fourth envelope is flat at `base`, not the
    ruler, so a ruler loud enough to show past a loud probed band can't leak into the reading
    of a quiet one: the second envelope's, or the third's when it holds codes too."""
    if book.direction == "f":
        o = sp.run(frame(book, codes, base, fzero, tzero, ruler))
        return {d: None if y is None else (level(y, d, 0, 2, BAND_LAST),
                                           level(y, d, 1, 2, BAND_REF)) for d, y in o.items()}
    rule = sp.run(frame(book, codes, base, fzero, tzero, ruler))
    value = sp.run(frame(book, codes, base, fzero, tzero, base))
    part = 1 if codes[1] is None else 2
    return {d: None if rule[d] is None or value[d] is None else
            (level(value[d], d, part, 4, BAND_LAST), level(rule[d], d, 3, 4, BAND_REF))
            for d in sp.DECODERS}


class Prober:
    """Reads sums of codes against calibration frames, one per base."""

    def __init__(self, book, fzero="0", tzero="0"):
        self.book, self.fzero, self.tzero = book, fzero, tzero
        self.calib = {}
        # Across time the ruler sits mid-range, so a loud probed band before it can't drown
        # it; across frequency it sits near the base, which the probed band follows.
        self.top, self.low = TOP[book.amp], 0
        self.ruler = book.ruler(self.top // 2) if book.direction == "t" else None

    def zero_codes(self):
        if self.book.direction == "f":
            return [self.fzero] * (N_LOW - 1)
        return (None, None)

    def sum(self, codes, base):
        """The codes' sum in steps, per decoder, with whether the ruler landed: None for a
        decoder that dropped the frame."""
        if base not in self.calib:
            self.calib[base] = self.read(self.zero_codes(), base)
        got = self.read(codes, base)
        out = {}
        for d, g in got.items():
            c = self.calib[base][d]
            if g is None or c is None:
                out[d] = None
                continue
            out[d] = ((g[0] - c[0]) / self.book.step, abs(g[1] - c[1]) / self.book.step < 1)
        return out

    def read(self, codes, base):
        """Each decoder's (last band, ruler) levels in dB (`read`)."""
        return read(self.book, codes, base, self.fzero, self.tzero, self.ruler)

    def place(self, code):
        """The codes putting `code` in the last band, all others the all-zeros codeword."""
        if self.book.direction == "f":
            return [self.fzero] * (N_LOW - 2) + [code]
        return ([self.tzero] * (N_LOW - 1) + [code], None)

    def chain_codes(self, code, after):
        """`code` then the known codewords `after` bringing the last band back: across
        frequency in the bands before the last, across time in the next envelope (one)."""
        if self.book.direction == "f":
            if len(after) > N_LOW - 2:
                return None
            return [self.fzero] * (N_LOW - 2 - len(after)) + [code] + after
        if len(after) != 1:
            return None
        return ([self.tzero] * (N_LOW - 1) + [code], [self.tzero] * (N_LOW - 1) + after)


def verdict(results):
    """'missed' when no decoder landed the ruler (one that dropped the frame didn't); None
    when only one did; otherwise the whole step both decoders read, or 'landed' when their
    readings aren't the same whole step or a prober couldn't read one (None)."""
    landed = [r is not None and r[1] for r in results.values()]
    if not any(landed):
        return "missed"
    if not all(landed):
        return None
    values = [r[0] for r in results.values()]
    if any(v is None for v in values):
        return "landed"
    whole = round(values[0])
    if all(abs(v - whole) < TOLERANCE for v in values):
        return whole
    return "landed"


def search(prober, bases, deepest=22):
    """The code tree. A prefix is a codeword when, at some base, both decoders land the
    ruler: the probed code is then the last before it, so a decoder that read on past the
    prefix can't have found its way back. Its value is the whole step both read, at the first
    base that gives one; where none does (its band too far from the others for AudioToolbox
    to show), the value is left as None for `resolve`. A prefix that lands at no base is an
    inner node. Returns the codewords, and any prefix left at `deepest` bits."""
    codes, left, todo = {}, [], ["0", "1"]
    while todo:
        p = todo.pop(0)
        if len(p) > deepest:
            left.append(p)
            continue
        seen = [verdict(prober.sum(prober.place(p), base)) for base in bases]
        found = [v for v in seen if isinstance(v, int)]
        if found:
            codes[p] = found[0]
        elif "landed" in seen:
            codes[p] = None
        else:
            todo += [p + "0", p + "1"]
    return codes, left


def estimate(prober, code, bases):
    """ffmpeg's reading of a codeword alone, at the first base where its ruler lands."""
    for base in bases:
        r = prober.sum(prober.place(code), base).get("aac")
        if r is not None and r[1] and r[0] is not None:
            return round(r[0])
    return None


def bring_back(known, need):
    """Known codewords summing to `need`, largest first, at most four; None if none do."""
    by_value = {v: c for c, v in known.items()}
    after = []
    while need and len(after) < 4:
        fits = [v for v in by_value if v * need > 0 and abs(v) <= abs(need)]
        if not fits:
            return None
        v = max(fits, key=abs)
        after.append(by_value[v])
        need -= v
    return None if need else after


def chain(prober, code, guess, known):
    """Reads `code` in a chain: known codewords after it bring the last band back near the
    base, so no band leaves the range or sits far below its neighbour. Across time the chain
    is read against the same chain of a known codeword nearest the guess, which leaves its
    band as far below or above the others for as long: the spread of the deep band into the
    next envelope then cancels. Returns the value both decoders read, or None."""
    top, low = prober.top, prober.low
    after = bring_back(known, -guess)
    if hasattr(prober, "chain_base"):
        base = prober.chain_base(guess)
    else:
        base = min(max(-guess, low) + 2, top) if guess < 0 else max(top - guess - 1, low)
    codes = prober.chain_codes(code, after) if after else None
    if codes is None or base is None or base > top:
        return None
    got = prober.sum(codes, base)
    sum_after = sum(known[c] for c in after)
    if prober.book.direction == "t":
        ref = min(known, key=lambda c: (abs(known[c] - guess), len(c)))
        back = bring_back(known, -guess - known[ref] + guess) if ref else None
        ref_codes = prober.chain_codes(ref, back) if back else None
        if ref_codes is None:
            return None
        known_sum = known[ref] + sum(known[c] for c in back)
        ref_got = prober.sum(ref_codes, base)
        for d in got:
            if got[d] is None or ref_got[d] is None:
                return None
            got[d] = (got[d][0] - ref_got[d][0] + known_sum, got[d][1] and ref_got[d][1])
    v = verdict(got)
    if not isinstance(v, int) or abs(v - sum_after - guess) > 3:
        return None
    return v - sum_after


def zero_run(book, fzero="0"):
    """The book's all-zeros codeword, one per band: the run of zeros after which the ruler
    lands, as told by moving the ruler: the envelope it starts must move by just as many
    steps, in both decoders. Returns the run and its value, read from the first and last
    bands' totals over four frames of it (the value must be a whole step in both)."""
    base = TOP[book.amp] // 2
    parts, rule = (2, 1) if book.direction == "f" else (4, 3)
    lo, hi = book.ruler(base), book.ruler(base + 8)
    for j in range(1, 16):
        z = "0" * j
        fz = fzero if book.direction == "t" else z
        codes = [z] * (N_LOW - 1) if book.direction == "f" else (None, None)
        got = []
        for r in (lo, hi):
            o = sp.run(frame(book, codes, base, fz, z, r))
            got.append({d: None if y is None else
                        sp.db(sum(sp.span(y, d, 2, rule, parts)[k] for k in BAND_REF))
                        for d, y in o.items()})
        if all(got[0][d] is not None and got[1][d] is not None
               and abs((got[1][d] - got[0][d]) / book.step - (hi - lo)) < TOLERANCE
               for d in sp.DECODERS):
            return z, run_value(book, z, fz, base)
    raise SystemExit("no all-zeros codeword for %r" % vars(book))


# Low-resolution band edges with this header, in 64ths of the output rate (aac-sbr.md).
LOW_EDGES = (16, 18, 20, 24, 28, 32, 41)


def run_value(book, z, fz, base):
    """The value of the all-zeros codeword `z`: frames of envelopes all coded with it, the
    last band's total against the first's over four whole frames, in steps per band."""
    if book.direction == "f":
        env = (book.raw(base) + z * (N_LOW - 1)) * 2
        data = sp.single(sp.fixfix(2, 0), "0000", "00", env, "10000" * 2)
        per = N_LOW - 1
    else:
        env = book.raw(base) + fz * (N_LOW - 1) + z * N_LOW
        data = sp.single(sp.fixfix(2, 0), "0100", "00", env, "10000" * 2)
        per = 1
    o = sp.run(sp.frames(sp.header(amp=book.amp, extra1=EXTRA1, extra2=EXTRA2), data, 6))
    out = {}
    for d, y in o.items():
        if y is None:
            return None
        e = sp.bands(y, 2048 + sp.OFFSET[d], 8192)
        first = sp.db(sum(e[LOW_EDGES[0]:LOW_EDGES[1]]) / 2)
        last = sp.db(sum(e[LOW_EDGES[5]:LOW_EDGES[6]]) / 9)
        out[d] = (last - first) / book.step / per
    return out


def resolve(prober, codes, span):
    """Reads each codeword whose value no single probe showed in chains: at ffmpeg's estimate,
    then at each value in `span` the tree hasn't given yet, until both decoders read a whole
    step within 3 of the guess. Fills in `codes`; returns the codewords still unread."""
    top, low = prober.top, prober.low
    known = {c: v for c, v in codes.items() if v is not None}
    left = []
    for u in [c for c, v in codes.items() if v is None]:
        guesses = [estimate(prober, u, [top, low, (top + low) // 2])]
        taken = set(known.values())
        guesses += sorted((v for v in span if v not in taken), key=abs, reverse=True)
        for g in guesses:
            v = chain(prober, u, g, known) if g is not None else None
            if v is not None and v not in known.values():
                codes[u] = known[u] = v
                break
        else:
            left.append(u)
    return left
