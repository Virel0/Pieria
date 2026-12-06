"""SBR's Huffman code books for noise floors, found as sbr_books.py finds the envelopes'
(used by sbr_measure.py; docs/observations/aac-sbr-tables.md, "Noise floor books").

A noise floor can't be seen in a band's level, which the envelope fixes. It shows in a band
holding a sinusoid: the sinusoid stands above the rest of its band by 3 dB more for each step
the noise floor's value rises. So every probe flags a sinusoid in the top band, inside the last
noise band, and the probed code goes in that noise band. A second sinusoid, in band 0, is the
ruler: its flag comes right after the floor, so read late it lands in another band or none.
"""

import sbr_books as sb
import sbr_probe as sp

# Noise bands 3 in the header gives 4 noise bands here (aac-sbr.md); the top band, 36 to 41
# in 64ths of the output rate, holds the sinusoid at 38.5.
NOISE_BANDS = 3
N_NOISE = 4
TOP_BAND = (36, 41)
TONE = 38.5
# One envelope in a fixed grid is in 1.5 dB steps whatever the header says (aac-sbr.md): a
# 7-bit raw value, then the 1.5 dB all-zeros codeword "00" for each further band.
ENVELOPE = format(30, "07b") + "00" * (sb.N_LOW - 1)
# A second sinusoid, in band 0 (16 to 17), inside noise band 0, which starts each floor with a
# raw value: it must sit where its flag put it for the ruler to land.
MARK_BAND = (16, 17)
MARK = 16.5
FLAGS = "1" + "0" * 10 + "1"
# Noise floor values whose sinusoid both decoders show standing clear of its band, one step
# a step (below 11 it starts to sink into the band).
LOW, HIGH = 11, 30
# A lifted floor: noise band 0 at 2 STEP, then two codes of -STEP each take bands 1 and 2 to 0,
# so band 3 can take a code up to the top while band 0's sinusoid still shows.
STEP = 8


def tone(y, d, start, n, band=TOP_BAND):
    """The band's tone over the rest of the band in dB, and where the tone is, in 64ths of
    the output rate, over n samples from `start` (frames counted from 0)."""
    s = sp.FRAME * start + sp.OFFSET[d]
    seg = (y[max(s, 0): s + n] + [0.0] * n)[:n]
    spec = sp.fft([a * w for a, w in zip(seg, sp.window(n))])
    per = n // 128
    p = [abs(spec[j]) ** 2 for j in range(band[0] * per, band[1] * per)]
    k = max(range(len(p)), key=lambda j: p[j])
    peak = sum(p[max(0, k - 4): k + 5])
    return sp.db(peak) - sp.db(sum(p) - peak + 1e-30), band[0] + (k + 0.5) / per


def frames(direction, codes, base, zero, lift=None):
    """Six frames of one envelope, flat, and one noise floor, with two sinusoids. Each
    frame's floor ends right before the sinusoid flags, so a probed code is the last before
    them. Across frequency, every frame's floor holds the codes after `base`. Across time,
    the first frame's floor is flat at `base`, the second's holds the codes across time
    (codes[0]), the third's those bringing it back (codes[1], or None), and the rest the
    all-zeros codeword."""
    hdr = sp.header(amp=1, extra1=(2, 1, NOISE_BANDS), extra2=sb.EXTRA2)

    def one(dt, floor):
        return sp.single(sp.fixfix(1, 0), "0" + dt, "00" * N_NOISE, ENVELOPE, floor,
                         harm=FLAGS)

    if direction == "f":
        if base is None:
            base = 2 * STEP
        return sp.frames(hdr, one("0", format(base, "05b") + "".join(codes)), 6)
    probe, back = codes
    if base is None:
        flat = one("0", format(2 * STEP, "05b") + lift * 2 + zero * (N_NOISE - 3))
    else:
        flat = one("0", format(base, "05b") + zero * (N_NOISE - 1))
    later = [one("1", zero * N_NOISE)] * 4
    if back is not None:
        later[0] = one("1", "".join(back))
    return [hdr + flat, "0" + one("1", "".join(probe))] + ["0" + x for x in later]


def read(direction, codes, base, zero, lift=None):
    """Each decoder's (top tone over frames 2 to 5, whether frame 1's band 5 sinusoid is
    where its flag put it, standing 6 dB clear); None where a decoder dropped a frame. The
    band 5 sinusoid's noise band stays at `base`, so it shows whatever the probed band's
    value."""
    out = {}
    for d, y in sp.run(frames(direction, codes, base, zero, lift)).items():
        if y is None:
            out[d] = None
            continue
        mark = tone(y, d, 1, 2048, MARK_BAND)
        placed = abs(mark[1] - MARK) < 0.3 and mark[0] > 6
        out[d] = (tone(y, d, 2, 8192)[0], placed)
    return out


class Prober(sb.Prober):
    """sbr_books.Prober's search and chains, over noise floors."""

    def __init__(self, direction, zero="0", across=None):
        super().__init__(sb.Book(1, direction), zero, zero)
        self.direction, self.zero = direction, zero
        self.top, self.low = HIGH, LOW
        self.known, self.lift, self.across = {}, None, across or {}

    def zero_codes(self):
        if self.direction == "f":
            return [self.zero] * (N_NOISE - 1)
        return ([self.zero] * N_NOISE, None)

    def place(self, code):
        if self.direction == "f":
            return [self.zero] * (N_NOISE - 2) + [code]
        return ([self.zero] * (N_NOISE - 1) + [code], None)

    def chain_codes(self, code, after):
        if self.direction == "f":
            if len(after) > N_NOISE - 2:
                return None
            return [self.zero] * (N_NOISE - 2 - len(after)) + [code] + after
        if len(after) != 1:
            return None
        return ([self.zero] * (N_NOISE - 1) + [code], [self.zero] * (N_NOISE - 1) + after)

    def lifted(self):
        """Lifted probes, once the codes for STEP and -STEP are known: across frequency the
        search's own; across time the frequency book's (`across`, by value) take the first
        frame's floor down, and the search's own STEP takes the calibration up."""
        down = self.known if self.direction == "f" else self.across
        if STEP in self.known and -STEP in down:
            self.lift = down[-STEP]
        return self.lift is not None

    def sum(self, codes, base):
        """As sbr_books.Prober.sum; a base of None is a lifted floor, read against a
        calibration whose probed band is at 2 STEP, so its sums count from there."""
        offset, calib_codes = 0, self.zero_codes()
        if base is None:
            up = self.known[STEP]
            offset = 2 * STEP
            if self.direction == "f":
                calib_codes = [self.zero] * (N_NOISE - 1)
                codes = [self.lift, self.lift] + list(codes[2:])
            else:
                calib_codes = ([self.zero] * (N_NOISE - 1) + [up],
                               [self.zero] * (N_NOISE - 1) + [up])
        if base not in self.calib:
            self.calib[base] = read(self.direction, calib_codes, base, self.zero, self.lift)
        got = read(self.direction, codes, base, self.zero, self.lift)
        out = {}
        for d, g in got.items():
            c = self.calib[base][d]
            if g is None or c is None:
                out[d] = None
                continue
            value = (g[0] - c[0]) / self.book.step + offset
            # Below LOW the sinusoid sinks into its band and a step reads short.
            band = value if base is None else base + value
            out[d] = (value if band > LOW - 0.5 else None, g[1])
        return out

    def chain_base(self, guess):
        """Only values far below the base need chains (the lifted probe reads high ones
        directly): a base high enough to keep the probed band in range."""
        return min(-guess + 2, self.top) if guess < 0 else None


def search(prober):
    """The noise floor tree, as sbr_books.search, adding the lifted base once the search has
    found the codes it needs: a code taking its band above what a flat base allows lands
    there. Returns the codewords, and the leaves under which nothing landed within 20 bits."""
    codes, todo, left = {}, ["0", "1"], []
    prober.known = {}
    while todo:
        p = todo.pop(0)
        if len(p) > 20:
            left.append(p[:-1])
            todo = [q for q in todo if not q.startswith(p[:-1])]
            continue
        bases = [(LOW + HIGH) // 2, LOW, HIGH] + ([None] if prober.lifted() else [])
        seen = [sb.verdict(prober.sum(prober.place(p), b)) for b in bases]
        found = [v for v in seen if isinstance(v, int)]
        if found or "landed" in seen:
            codes[p] = found[0] if found else None
            if found:
                prober.known[found[0]] = p
        else:
            todo += [p + "0", p + "1"]
    return codes, unread(codes) if left else []


def unread(codes):
    """The largest prefixes with no codeword above or below them: the leaves under which
    nothing landed."""
    out = []

    def walk(p):
        if p in codes:
            return
        if not any(c.startswith(p) or p.startswith(c) for c in codes):
            out.append(p)
            return
        walk(p + "0")
        walk(p + "1")

    walk("")
    return out
