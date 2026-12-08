"""Measures the tables AAC's format fixes from two black-box decoders, ffmpeg's (`aac`) and
Apple's AudioToolbox (`aac_at`, through ffmpeg), and writes them as Rust beside this script:
books.rs, bands.rs and tools.rs.

    python3 measure.py

AAC is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source: crafted frames select each entry in known surroundings, both decoders decode
them, and an entry is taken only where both agree and every measurement lands on the same value
(docs/decisions/mp3-and-aac-sources.md). docs/observations/aac-tables.md says how each table is
found, and what this script printed when it wrote the tables. Standard library only; it takes
about five minutes.
"""

import math
import os
import struct
import sys

import books
import layout
import tns
from probe import RATES

HERE = os.path.dirname(os.path.abspath(__file__))
# How far a measured TNS coefficient may sit from the form it fits: AudioToolbox's 16 bits.
TNS_TOLERANCE = 2e-3
HEADER = ("//! {what}\n//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `measure.py`, "
          "which wrote this\n//! file (`docs/observations/aac-tables.md`).\n\n")


def say(*parts):
    print(*parts, file=sys.stderr, flush=True)


def spectral():
    """Books 1 to 11: the tree searches, then every codeword again in other surroundings."""
    found = {}
    for book in range(1, 12):
        codes, left = books.search_spectral(book)
        if book == 11:
            codes.update(books.search_escapes(codes, left))
        elif left:
            raise SystemExit("book %d: escapes where none were expected" % book)
        kraft = sum(2.0 ** -len(c) for c in codes)
        values = {tuple(v) for v in codes.values()}
        if abs(kraft - 1) > 1e-12 or len(values) != len(codes):
            raise SystemExit("book %d: Kraft sum %r, %d values" % (book, kraft, len(values)))
        found[book] = codes
        say("book", book, len(codes), "codewords, longest", max(map(len, codes)),
            "values", min(min(v) for v in values), "to", max(max(v) for v in values))
    return found


def rust_books(spec, sf):
    out = [HEADER.format(what="AAC's Huffman code books: spectral books 1 to 11 and the scale "
                         "factor book.")]
    for book in range(1, 12):
        dim = books.DIM[book]
        rows = sorted(spec[book].items(), key=lambda cv: (len(cv[0]), cv[0]))
        cells = ["(0b%s, %d, [%s])" % (c, len(c), ", ".join(str(v) for v in values))
                 for c, values in rows]
        signed = "signed" if book in books.SIGNED else "unsigned, a sign bit after each value but 0"
        out.append("/// Book %d: codeword, length, values (%d each, %s), shortest first.\n"
                   % (book, dim, signed))
        out.append("#[rustfmt::skip]\npub static BOOK_%d: [(u32, u8, [i8; %d]); %d] = [\n"
                   % (book, dim, len(rows)))
        for i in range(0, len(cells), 6):
            out.append("    " + ", ".join(cells[i:i + 6]) + ",\n")
        out.append("];\n\n")
    rows = sorted(sf.items(), key=lambda cv: (len(cv[0]), cv[0]))
    cells = ["(0b%s, %d, %d)" % (c, len(c), d) for c, d in rows]
    out.append("/// The scale factor book: codeword, length, difference, shortest first.\n")
    out.append("#[rustfmt::skip]\npub static SCALE_FACTORS: [(u32, u8, i8); %d] = [\n"
               % len(rows))
    for i in range(0, len(cells), 6):
        out.append("    " + ", ".join(cells[i:i + 6]) + ",\n")
    out.append("];\n")
    return "".join(out)


def rust_bands(edges, tns_long, tns_short):
    out = [HEADER.format(what="AAC's scale factor bands by sample rate, and the bands TNS "
                         "reaches; at 7350 Hz, which\n//! AudioToolbox refuses, from ffmpeg's "
                         "decoder alone.")]
    for name, which, n in (("LONG", 0, 1024), ("SHORT", 1, 128)):
        distinct = []
        for rate in RATES:
            if edges[rate] is not None and edges[rate][which] not in distinct:
                distinct.append(edges[rate][which])
        for j, e in enumerate(distinct):
            rates = [str(r) for r in RATES if edges[r] is not None and edges[r][which] == e]
            out.append("/// %s-window band edges at %s Hz: %d bands of %d lines.\n"
                       % ("Long" if which == 0 else "Short", ", ".join(rates), len(e) - 1, n))
            out.append("#[rustfmt::skip]\nstatic %s_%d: [u16; %d] = [\n" % (name, j, len(e)))
            for i in range(0, len(e), 16):
                out.append("    " + ", ".join(str(v) for v in e[i:i + 16]) + ",\n")
            out.append("];\n\n")
        refs = ["Some(&%s_%d)" % (name, distinct.index(edges[r][which]))
                if edges[r] is not None else "None" for r in RATES]
        out.append("/// %s-window band edges by sample rate index; `None` where no decoder "
                   "decodes the rate.\n" % ("Long" if which == 0 else "Short"))
        out.append("pub static %s: [Option<&[u16]>; %d] = [\n    %s,\n];\n\n"
                   % (name, len(RATES), ",\n    ".join(refs)))
    for name, table, what in (("TNS_LONG", tns_long, "long"), ("TNS_SHORT", tns_short, "short")):
        vals = [str(table.get(r) or 0) for r in RATES]
        out.append("/// The band below which TNS filters reach in %s windows, by sample rate "
                   "index (0 where unmeasured).\n" % what)
        out.append("pub static %s: [u8; %d] = [%s];\n\n" % (name, len(RATES), ", ".join(vals)))
    return "".join(out).rstrip("\n") + "\n"


def fit_tns(coefs):
    """TNS coefficients by index: each resolution's positive indexes fit sin(i pi / d) for one
    d, its negative ones for another; the fit must hold for every measurement of both
    decoders, compressed or not. Returns the tables and divisors."""
    tables, divisors, worst = {}, {}, 0.0
    for res in (0, 1):
        for sign in (1, -1):
            pts = [(i, k) for (r, _), got in coefs.items() if r == res
                   for i, ks in got.items() if i * sign > 0 for k in ks]
            # Each measurement gives a divisor i pi / asin(k); their median, which near |k| = 1
            # (where asin magnifies AudioToolbox's 16-bit rounding) the rest outvote.
            ds = sorted(i * math.pi / math.asin(k) for i, k in pts)
            d = ds[len(ds) // 2]
            if abs(d - round(d)) > 0.01:
                raise SystemExit("TNS res %d sign %d: divisor %f" % (res, sign, d))
            divisors[(res, sign)] = round(d)
            for i, k in pts:
                worst = max(worst, abs(math.sin(i * math.pi / round(d)) - k))
            if worst > TNS_TOLERANCE:
                raise SystemExit("TNS res %d sign %d: off by %f" % (res, sign, worst))
        n = 1 << (res + 3)
        tables[res] = [math.sin(i * math.pi / divisors[(res, 1 if i > 0 else -1)]) if i else 0.0
                       for i in range(-(n // 2), n // 2)]
    return tables, divisors, worst


def f32_literal(v):
    """The shortest decimal that reads back as the same f32."""
    f32 = struct.unpack("f", struct.pack("f", v))[0]
    for digits in range(1, 12):
        text = "%.*g" % (digits, f32)
        if struct.unpack("f", struct.pack("f", float(text)))[0] == f32:
            return text if "." in text or "e" in text else text + ".0"
    raise SystemExit("no literal for %r" % v)


def rust_tools(tables, divisors, alphas):
    out = [HEADER.format(what="The rest of AAC's measured constants: TNS coefficients and the "
                         "windows' parameters.")]
    for res, n in ((0, 8), (1, 16)):
        out.append("/// TNS reflection coefficients for %d-bit indexes, from index %d up:\n"
                   "/// sin(i pi / %d) for i above 0, sin(i pi / %d) below.\n"
                   % (res + 3, -(n // 2), divisors[(res, 1)], divisors[(res, -1)]))
        out.append("#[rustfmt::skip]\npub static TNS_%d: [f32; %d] = [\n" % (res + 3, n))
        vals = [f32_literal(v) for v in tables[res]]
        for i in range(0, n, 8):
            out.append("    " + ", ".join(vals[i:i + 8]) + ",\n")
        out.append("];\n\n")
    out.append("/// The Kaiser-Bessel-derived windows' alpha: long (2048 samples), short (256).\n")
    out.append("pub const KBD_ALPHA: (f64, f64) = (%.1f, %.1f);\n" % alphas)
    return "".join(out)


def main():
    spec = spectral()
    books.ONE = [c for c, v in spec[1].items() if v == [1, 0, 0, 0]][0]
    by_value = {tuple(v): c for c, v in spec[1].items()}
    layout.BOOK1.update(by_value)
    tns.BOOK1.update(by_value)
    sf, sf_worst = books.search_sf()
    if sf.get(books.SF_ZERO) != 0 or len(sf) != 121 or set(sf.values()) != set(range(-60, 61)):
        raise SystemExit("scale factors: %d codewords" % len(sf))
    say("scale factors", len(sf), "codewords, longest", max(map(len, sf)),
        "worst %.4f" % sf_worst)
    say("gain law worst relative error %.2e" % layout.gain_law())
    say("escapes worst %.2e in %d checks" % books.check_escapes(spec[11]))
    edges = layout.all_bands()
    for rate in RATES:
        if edges[rate] is None:
            say(rate, "refused by a decoder")
        else:
            say(rate, "long", len(edges[rate][0]) - 1, "bands, short", len(edges[rate][1]) - 1)
    for book in range(1, 12):
        say("book", book, "verified, worst %.4f" % books.verify_spectral(
            book, spec[book], edges[48000][0], book))
    found = layout.windows()
    for key, value in sorted(found.items()):
        say("window", key, value)
    alphas = (round(found[("kbd", 2048)][0][1], 1), round(found[("kbd", 256)][0][1], 1))
    say("sequences worst %.2e in %d checks" % layout.sequences(*alphas))
    coefs, geo = tns.coefficients(edges[48000][0])
    tables, divisors, tns_worst = fit_tns(coefs)
    say("TNS divisors", divisors, "worst %.2e, geometric %.2e" % (tns_worst, geo))
    tns_long = tns.max_bands(edges, False, layout.decoders_at)
    tns_short = tns.max_bands(edges, True, layout.decoders_at)
    say("TNS long", tns_long)
    say("TNS short", tns_short)
    table = {(res, i): v for res in (0, 1)
             for i, v in zip(range(-(4 << res), 4 << res), tables[res])}
    worst, refused, checks = tns.check_orders(edges[48000][0], table, tns_long[48000])
    say("TNS orders worst %.2e in %d checks, refused" % (worst, checks), refused)
    for name, text in (("books.rs", rust_books(spec, sf)),
                       ("bands.rs", rust_bands(edges, tns_long, tns_short)),
                       ("tools.rs", rust_tools(tables, divisors, alphas))):
        open(os.path.join(HERE, name), "w").write(text)


if __name__ == "__main__":
    main()
