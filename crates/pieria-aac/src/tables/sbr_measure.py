"""Measures SBR's Huffman code books from two black-box decoders, ffmpeg's (`aac`) and
Apple's AudioToolbox (through `afconvert`), and writes them as Rust beside this script:
sbr_books.rs. Envelope levels, envelope balances and noise floor levels, each across frequency
and across time.

    python3 sbr_measure.py

SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source: crafted frames select each codeword in known surroundings, both decoders
decode them, and a codeword is taken only where both read the same value
(docs/decisions/mp3-and-aac-sources.md). docs/observations/aac-sbr-tables.md says how each book
is found, and what this script printed when it wrote them. Standard library only; it takes
about 25 minutes.
"""

import os
import sys

import sbr_balance
import sbr_bands
import sbr_books as sb
import sbr_noise
import sbr_probe as sp

# Noise floor values run from 0 to 30 (aac-sbr.md), so their differences from -30 to 30.
NOISE_REACH = 30
# The noise floor codewords no frame both decoders take could show, by direction, and the
# book across frequency, which lifts the probes across time.
UNREAD = {}
NOISE_F = {}
HERE = os.path.dirname(os.path.abspath(__file__))
HEADER = ("//! {what}\n//! Measured from ffmpeg's and Apple's AudioToolbox decoders by "
          "`sbr_measure.py`, which wrote this\n//! file (`docs/observations/aac-sbr-tables.md`)."
          "\n\n")
# (name, what, kind, steps (1: 3 dB, 0: 1.5 dB), direction, the values each must cover)
BOOKS = [
    ("ENVELOPE_1_5_FREQUENCY", "Envelopes in 1.5 dB steps, across frequency", "level", 0, "f",
     60),
    ("ENVELOPE_1_5_TIME", "Envelopes in 1.5 dB steps, across time", "level", 0, "t", 60),
    ("ENVELOPE_3_FREQUENCY", "Envelopes in 3 dB steps, across frequency", "level", 1, "f", 31),
    ("ENVELOPE_3_TIME", "Envelopes in 3 dB steps, across time", "level", 1, "t", 31),
    ("BALANCE_1_5_FREQUENCY", "Envelope balances in 1.5 dB steps, across frequency",
     "balance", 0, "f", 24),
    ("BALANCE_1_5_TIME", "Envelope balances in 1.5 dB steps, across time", "balance", 0, "t",
     24),
    ("BALANCE_3_FREQUENCY", "Envelope balances in 3 dB steps, across frequency", "balance", 1,
     "f", 12),
    ("BALANCE_3_TIME", "Envelope balances in 3 dB steps, across time", "balance", 1, "t", 12),
    ("NOISE_FREQUENCY", "Noise floors, across frequency", "noise", 1, "f", NOISE_REACH),
    ("NOISE_TIME", "Noise floors, across time", "noise", 1, "t", NOISE_REACH),
]


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


def measure(kind, amp, direction, reach):
    """One book: the tree searched with probes, and values out of a single probe's reach
    read in chains."""
    if kind == "balance":
        prober = sbr_balance.Prober(amp, direction)
        codes, left = sb.search(prober, [(prober.low + prober.top) // 2, prober.low,
                                         prober.top])
        return finish(prober, codes, left, kind, amp, direction, reach)
    if kind == "noise":
        prober = sbr_noise.Prober(direction, across={v: c for c, v in NOISE_F.items()})
        codes, unread = sbr_noise.search(prober)
        say("noise", direction, "codewords landing in no frame both decoders take:", unread)
        UNREAD[direction] = unread
        codes = finish(prober, codes, [], kind, amp, direction, reach, unread)
        if direction == "f":
            NOISE_F.update(codes)
        return codes
    return level(amp, direction, reach)


def level(amp, direction, reach):
    """An envelope level book: its all-zeros codeword first."""
    fzero = sb.zero_run(sb.Book(amp, "f"))[0]
    book = sb.Book(amp, direction)
    zero, value = sb.zero_run(book, fzero)
    if value is None or any(abs(v) > sb.TOLERANCE for v in value.values()):
        raise SystemExit("%s %s: the all-zeros codeword reads %r" % (amp, direction, value))
    say("steps", amp, direction, "all-zeros codeword", zero, "value per band",
        {d: round(v, 3) for d, v in value.items()})
    prober = sb.Prober(book, fzero, zero)
    codes, left = sb.search(prober, [prober.top // 2, 0, prober.top])
    return finish(prober, codes, left, "level", amp, direction, reach)


def finish(prober, codes, left, kind, amp, direction, reach, unread=()):
    """Reads in chains the values single probes couldn't, and checks the book is complete,
    with the `unread` codewords."""
    chained = sum(1 for v in codes.values() if v is None)
    left += sb.resolve(prober, codes, range(-reach, reach + 1))
    kraft = sum(2.0 ** -len(c) for c in list(codes) + list(unread))
    values = sorted(v for v in codes.values() if v is not None)
    if left or abs(kraft - 1) > 1e-12 or values != list(range(-reach, reach + 1)):
        raise SystemExit("%s %d %s: %d codewords, Kraft %r, values %s to %s, left %r" % (
            kind, amp, direction, len(codes), kraft, values[0], values[-1], left))
    say(kind, amp, direction, len(codes), "codewords,", chained, "read in chains")
    return codes


def rust(found):
    out = [HEADER.format(what="SBR's Huffman code books: envelope levels and balances in 1.5 dB "
                         "and 3 dB steps, and\n//! noise floors, across frequency and across "
                         "time.")]
    for name, what, _, _, _, _ in BOOKS:
        rows = sorted(found[name].items(), key=lambda cv: (len(cv[0]), cv[0]))
        cells = ["(0b%s, %d, %d)" % (c, len(c), v) for c, v in rows]
        out.append("/// %s: codeword, length, value in steps, shortest first.\n" % what)
        out.append("#[rustfmt::skip]\npub static %s: [(u32, u8, i8); %d] = [\n"
                   % (name, len(rows)))
        for i in range(0, len(cells), 6):
            out.append("    " + ", ".join(cells[i:i + 6]) + ",\n")
        out.append("];\n\n")
        if name.startswith("NOISE_"):
            unread = UNREAD["f" if name.endswith("FREQUENCY") else "t"]
            out.append("/// The rest of the noise floor codewords (codeword, length): no value from -30 to "
                       "30 is left for\n/// them, so each takes a floor out of the 0 to 30 ffmpeg "
                       "decodes, and a frame holding one is\n/// refused.\n")
            out.append("#[rustfmt::skip]\npub static %s_UNREAD: [(u32, u8); %d] = [%s];\n\n" % (
                name, len(unread), ", ".join("(0b%s, %d)" % (c, len(c)) for c in unread)))
    return "".join(out).rstrip("\n") + "\n"


def main():
    found = {}
    for name, _, kind, amp, direction, reach in BOOKS:
        codes = measure(kind, amp, direction, reach)
        found[name] = codes
        say(name, len(codes), "codewords, longest", max(map(len, codes)), "values",
            min(codes.values()), "to", max(codes.values()))
    for a, b in ((n, m) for n in found for m in found if n < m):
        if found[a] == found[b]:
            say(a, "and", b, "are the same book")
    with open(os.path.join(HERE, "sbr_books.rs"), "w") as f:
        f.write(rust(found))
    bands(found["ENVELOPE_3_FREQUENCY"])
    limiter(found["ENVELOPE_3_FREQUENCY"])


def limiter(book):
    """Why the probes set limiter gains 3: the last band 4 steps below the others reads as 4
    steps with it, and as less with the other settings and with no second extra fields."""
    by_value = {v: c for c, v in book.items()}
    for extra2 in ((2, 0, 1, 1), (2, 1, 1, 1), (2, 2, 1, 1), None, (2, 3, 1, 1)):
        sb.EXTRA2 = extra2
        prober = sb.Prober(sb.Book(1, "f"))
        got = prober.sum(prober.place(by_value[-4]), 15)
        say("limiter fields", extra2, "read -4 as",
            {d: None if r is None else round(r[0], 2) for d, r in got.items()})
    sb.EXTRA2 = (2, 3, 1, 1)


def bands(book):
    """The probes' header, checked: its band counts and edges at both resolutions, and its
    noise band counts (aac-sbr.md, "Frequency bands")."""
    by_value = {v: c for c, v in book.items()}
    sbr_bands.CODES.update({8: by_value[8], -8: by_value[-8]})
    for nb in range(4):
        low, high, nq, cover = sbr_bands.counts(sp.CORE_RATE, 8, 8, 0, 2, 1, nb)
        say("noise bands", nb, "gives", nq, "noise floor bands")
    hdr = sp.header(amp=1, extra1=sb.EXTRA1, extra2=sb.EXTRA2)
    for res, n in ((0, low), (1, high)):
        edges = sbr_bands.edges(hdr, res, n, cover)
        if edges is None or edges["aac"] != edges["at"]:
            raise SystemExit("band edges differ: %r" % edges)
        say("resolution", res, n, "bands, edges", edges["aac"])
    if low != sb.N_LOW:
        raise SystemExit("the probes assume %d bands, not %d" % (sb.N_LOW, low))


if __name__ == "__main__":
    main()
