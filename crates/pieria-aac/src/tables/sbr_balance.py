"""SBR's Huffman code books for the balance of a coupled channel pair's envelopes, found as
sbr_books.py finds the level books (used by sbr_measure.py; docs/observations/aac-sbr-tables.md,
"Balance books").

In a channel pair coded as coupled, the first channel's envelopes give each band's level and
the second's its balance: each step moves the left channel up and the right down, 6.02 dB
between them in 3 dB steps and 3.01 dB in 1.5 dB steps (aac-sbr.md). Both channels' cores are
the same lines, so the left over right ratio in a band reads its balance exactly. The probes
are sbr_books.py's, with the balance envelopes in the second channel and the ratio read where
the level was.
"""

import math

import sbr_books as sb
import sbr_probe as sp

# 1 for 3 dB steps (5-bit raw values), 0 for 1.5 dB steps (6-bit); a raw value of CENTRE is
# even between the channels.
WIDTH = {1: 5, 0: 6}
CENTRE = {1: 6, 0: 12}
# The balance values probes use, by steps and direction. Across frequency both decoders show a
# band out to these; across time the chains need the room above them, and both decoders show
# the band each chain reads (AudioToolbox drops frames at 24 and above in 3 dB steps).
REACH = {(1, "f"): (0, 12), (0, "f"): (0, 24), (1, "t"): (0, 16), (0, "t"): (0, 32)}


class Book(sb.Book):
    """A balance code tree's context."""

    def __init__(self, amp, direction):
        super().__init__(amp, direction)
        self.width = WIDTH[amp]
        self.step = 20 * math.log10(2) * (1 if amp else 0.5)


def frame(book, codes, base, zero, ruler):
    """sbr_books.frame's envelopes, as the balance of the second channel of a coupled pair
    whose first channel is flat; one noise band, its floors at 16 and even."""
    level = sb.Book(book.amp, "f")
    lzero = "0" if book.amp else "00"
    flat_level = level.raw(15 if book.amp else 30) + lzero * (sb.N_LOW - 1)
    flat = book.raw(base) + zero * (sb.N_LOW - 1)
    rule = book.raw(ruler) + zero * (sb.N_LOW - 1)
    if book.direction == "f":
        n, dt, env = 2, "00", book.raw(base) + "".join(codes) + rule
    else:
        second, third = codes
        n, dt = 4, "0110"
        env = (flat + "".join(second or [zero] * sb.N_LOW) + "".join(third or [zero] * sb.N_LOW)
               + rule)
    data = ("0" + "1" + sp.fixfix(n, 0) + "0" * n + "00" + dt + "00" + "00"
            + flat_level * n + "10000" * 2 + env + format(CENTRE[1], "05b") * 2 + "000")
    hdr = sp.header(amp=book.amp, extra1=sb.EXTRA1, extra2=sb.EXTRA2)
    return sp.frames(hdr, data)


def ratio(lr, d, part, parts, band):
    left = sp.span(lr[0], d, 2, part, parts)
    right = sp.span(lr[1], d, 2, part, parts)
    return sp.db(sum(left[k] for k in band)) - sp.db(sum(right[k] for k in band))


class Prober(sb.Prober):
    """sbr_books.Prober over balance envelopes: levels are left over right ratios."""

    def __init__(self, amp, direction, zero="0"):
        super().__init__(Book(amp, direction), zero, zero)
        self.low, self.top = REACH[(amp, direction)]
        mid = (self.low + self.top) // 2
        self.ruler = self.book.ruler(mid) if direction == "t" else None

    def read(self, codes, base):
        ruler = self.ruler if self.ruler is not None else self.book.ruler(base)
        f = self.book.direction == "f"
        rule = sp.run_pair(frame(self.book, codes, base, self.fzero, ruler))
        value = rule if f else sp.run_pair(frame(self.book, codes, base, self.fzero, base))
        part = 0 if f else (1 if codes[1] is None else 2)
        parts, last = (2, 1) if f else (4, 3)
        return {d: None if rule[d] is None or value[d] is None else
                (ratio(value[d], d, part, parts, sb.BAND_LAST),
                 ratio(rule[d], d, last, parts, sb.BAND_REF)) for d in sp.DECODERS}
