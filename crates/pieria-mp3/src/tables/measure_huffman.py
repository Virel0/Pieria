"""Measures MP3's Huffman code books from two black-box decoders, ffmpeg's and Apple's
AudioToolbox, and writes them as huffman.rs beside this script.

    python3 measure_huffman.py

docs/observations/mp3-huffman.md says why and how. In short: a crafted granule holds one pair
(or quadruple) of spectral values, coded with the table under test from bits chosen by a tree
walk. A bit string is a whole codeword when the decoders' output doesn't depend on the bits
after it; otherwise the walk extends it by one bit each way. Each whole codeword's values are
read from the output by least squares against the measured responses of the lines they land
on. Both decoders must agree on every step. Standard library only.
"""

import collections
import random
import math
import os
import sys

from lab import (DECODERS, Granule, bitstring, distance, least_squares, peak, run_probes)

HERE = os.path.dirname(os.path.abspath(__file__))
GAIN = 180
FILL = 24
# ffmpeg's decoder gives floats; AudioToolbox's are 16-bit steps, 2^-15.
SAME = {"mp3float": 1e-9, "mp3_at": 1e-9}
AGREE = 4.0 / 32768


def say(*args):
    print(*args, file=sys.stderr)


def pair_probe(bits, fill, table, gain=GAIN):
    return [Granule(bits + [fill] * FILL, part2_3_length=len(bits), big_values=1,
                    tables=(table, table, table), global_gain=gain)]


def walk(make, classify, depth_limit=24):
    """Walks a code tree. make(bits, fill) gives a probe; a node whose output is the same for
    both fills is a whole codeword. Gives {bits: output per decoder}."""
    frontier = [(0,), (1,)]
    leaves = {}
    depth = 1
    while frontier:
        if depth > depth_limit:
            raise ValueError("code deeper than %d bits" % depth_limit)
        probes = []
        for bits in frontier:
            probes.append(make(list(bits), 0))
            probes.append(make(list(bits), 1))
        out = run_probes(probes)
        following = []
        for i, bits in enumerate(frontier):
            whole = [distance(out[d][2 * i][0], out[d][2 * i + 1][0]) <= SAME[d] for d in DECODERS]
            if whole[0] != whole[1]:
                raise ValueError("the decoders disagree on %s" % "".join(map(str, bits)))
            if whole[0]:
                leaves[bits] = {d: out[d][2 * i][0] for d in DECODERS}
            else:
                following += [bits + (0,), bits + (1,)]
        frontier = classify(following, leaves) if classify else following
        depth += 1
    return leaves


def peak_frequency(v, rate=44100):
    best = (0.0, 0.0)
    for tenth in range(10, 2000, 5):
        f = tenth / 10
        c = sum(x * math.cos(2 * math.pi * f * j / rate) for j, x in enumerate(v))
        s = sum(x * math.sin(2 * math.pi * f * j / rate) for j, x in enumerate(v))
        best = max(best, (c * c + s * s, f))
    return best[1]


def text(bits):
    return "".join(map(str, bits))


def negated(a, b, tolerance):
    return distance(a, [-x for x in b]) <= tolerance


def line_codes():
    """Walks table 1 and finds, from its outputs alone, the codeword of a zero pair and of a
    single value in each of the pair's two lines (the lower-frequency line first)."""
    leaves = walk(lambda bits, fill: pair_probe(bits, fill, 1), None)
    ff = {bits: out["mp3float"] for bits, out in leaves.items()}
    zero = [b for b, v in ff.items() if peak(v) == 0]
    loud = sorted((b for b in ff if peak(ff[b]) > 0), key=lambda b: sum(x * x for x in ff[b]))
    singles = loud[:4]
    assert len(zero) == 1 and len(loud) == 8, (zero, len(loud))
    lines = []
    for b in singles:
        if b[-1] == 0:
            partner = b[:-1] + (1,)
            assert partner in singles and negated(ff[b], ff[partner], 1e-9)
            lines.append((peak_frequency(ff[b]), b))
    lines.sort()
    say("table 1: zero pair %s; lines by frequency %s" %
        (text(zero[0]), ", ".join("%s at %.1f Hz" % (text(b), f) for f, b in lines)))
    return zero[0], [b for _, b in lines]


def responses(zero, lines, count=8, gain=GAIN):
    """The output of value 1 (sign bit 0) at each of the first `count` lines, by decoder."""
    probes = []
    for k in range(count):
        bits = list(zero) * (k // 2) + list(lines[k % 2])
        probes.append([Granule(bits, big_values=k // 2 + 1, tables=(1, 1, 1), global_gain=gain)])
    out = run_probes(probes)
    return {d: [out[d][k][0] for k in range(count)] for d in DECODERS}


def values(outputs, basis, lines):
    """Each decoder's least-squares values on `lines`, checked to agree."""
    found = {}
    for d in DECODERS:
        c, residual = least_squares([basis[d][k] for k in lines], outputs[d])
        limit = 1e-5 + 1e-4 * peak(outputs[d]) if d == "mp3float" else 3 * AGREE + 0.03 * peak(outputs[d])
        if residual > limit:
            raise ValueError("output not on the lines (%s, residual %.3g)" % (d, residual))
        found[d] = c
    scale = max([1.0] + [abs(a) for a in found["mp3float"]])
    for a, b in zip(found["mp3float"], found["mp3_at"]):
        if abs(a - b) > 0.02 * scale:
            raise ValueError("the decoders disagree on a value: %s" % found)
    return found["mp3float"]


def pair_table(table, basis, gain=GAIN):
    leaves = walk(lambda bits, fill: pair_probe(bits, fill, table, gain), None)
    return {bits: values(out, basis, (0, 1)) for bits, out in leaves.items()}


def quad_table(select, basis, depth_limit=16):
    """Walks a count1 table. The count1 region ends where part2_3_length does. ffmpeg's decoder
    drops a codeword cut there, AudioToolbox's reads on past the end; so a node is a whole
    nonzero codeword when both decoders put it on lines 0 to 3 whatever bits follow, and passes
    a whole zero codeword when they put it on lines 4 to 7 only."""
    frontier = [(0,), (1,)]
    leaves = {}
    zero = None
    for _ in range(depth_limit):
        if not frontier:
            break
        probes = []
        for bits in frontier:
            for fill in (0, 1):
                probes.append([Granule(list(bits) + [fill] * FILL, part2_3_length=len(bits),
                                       big_values=0, count1table=select, global_gain=GAIN)])
        out = run_probes(probes)
        following = []
        for i, bits in enumerate(frontier):
            seen = []
            for d in DECODERS:
                a, b = out[d][2 * i][0], out[d][2 * i + 1][0]
                if distance(a, b) > SAME[d]:
                    seen.append(None)  # read past the end: not whole
                    continue
                c, _ = least_squares([basis[d][k] for k in range(8)], a)
                seen.append(tuple(round(x, 2) for x in c))
            kinds = []
            for c in seen:
                if c is None or not any(c):
                    kinds.append("prefix")
                elif any(c[:4]):
                    kinds.append("first")
                else:
                    kinds.append("second")
            if kinds[0] != kinds[1] or (kinds[0] != "prefix" and seen[0] != seen[1]):
                raise ValueError("the decoders disagree on %s: %s" % (text(bits), seen))
            if kinds[0] == "first":
                leaves[bits] = list(seen[0][:4])
            elif kinds[0] == "second":
                for cut in range(1, len(bits)):
                    rest = bits[cut:]
                    if rest in leaves and tuple(leaves[rest]) == seen[0][4:]:
                        if zero not in (None, bits[:cut]):
                            raise ValueError("two zero codewords")
                        zero = bits[:cut]
                        break
                else:
                    raise ValueError("unexplained output at %s" % text(bits))
            else:
                following += [bits + (0,), bits + (1,)]
        if zero is not None:
            leaves[zero] = [0.0] * 4
            following = [b for b in following if b[:len(zero)] != zero]
        frontier = following
    if frontier:
        raise ValueError("count1 table %d deeper than %d bits" % (select, depth_limit))
    return leaves



def levels(found_tables):
    """Every magnitude seen, clustered: level q is the q-th smallest."""
    seen = sorted({abs(x) for found in found_tables for c in found.values() for x in c})
    out = [0.0]
    for x in seen:
        if x > 0.5 and abs(x - out[-1]) > 0.01 * x:
            out.append(x)
    return out


def level(x, table):
    q = min(range(len(table)), key=lambda i: abs(table[i] - abs(x)))
    if abs(table[q] - abs(x)) > 0.01 * max(1.0, abs(x)):
        raise ValueError("%.4f is no level" % x)
    return q


def codewords(found, table, linbits, signs_of):
    """Splits whole codewords into the code proper and the bits after it, and checks the bits
    after follow one rule for every codeword: for each value in order, its linbits (an escaped
    value, with linbits) then its sign bit (a value not zero). Gives {code: values}."""
    groups = collections.defaultdict(list)
    for bits, c in found.items():
        q = [level(x, table) for x in c]
        key = tuple(min(v, 15) if linbits else v for v in q)
        groups[key].append((bits, q, c))
    codes = {}
    for key, members in groups.items():
        prefix = members[0][0]
        for bits, _, _ in members:
            n = 0
            while n < min(len(prefix), len(bits)) and prefix[n] == bits[n]:
                n += 1
            prefix = prefix[:n]
        if len(members) == 1:
            prefix = members[0][0][:len(members[0][0]) - signs_of(key, linbits)]
        for bits, q, c in members:
            rest = list(bits[len(prefix):])
            # Rebuild the trailing bits from the values and compare.
            rebuilt = []
            for k, v, x in zip(key, q, c):
                if linbits and k == 15:
                    rebuilt += [((v - 15) >> (linbits - 1 - i)) & 1 for i in range(linbits)]
                if v:
                    rebuilt.append(1 if x < 0 else 0)
            if rebuilt != rest:
                raise ValueError("trailing bits %s don't follow the rule (%s)" % (text(bits), q))
        codes[prefix] = key
    kraft = sum(2.0 ** -len(code) for code in codes)
    if abs(kraft - 1.0) > 1e-12:
        raise ValueError("the code isn't complete (Kraft sum %.6f)" % kraft)
    return codes


def signs(key, linbits):
    return sum(1 for v in key if v) + sum(linbits for v in key if linbits and v == 15)


def whole(probes, first_only=False):
    """For pairs of probes (fill 0, fill 1): whether both decoders find each whole. With
    first_only, the probes are one codeword with more and more bits, and only those up to the
    first whole one count (past it, the rest are read as count1 values, which the decoders end
    differently)."""
    out = run_probes([p for pair in probes for p in pair])
    verdicts = []
    for i in range(len(probes)):
        w = [distance(out[d][2 * i][0], out[d][2 * i + 1][0]) <= SAME[d] for d in DECODERS]
        if w[0] != w[1]:
            raise ValueError("the decoders disagree on whether a codeword is whole")
        verdicts.append(w[0])
        if first_only and w[0]:
            break
    return verdicts, out


def find_linbits(table, base):
    """The linbits of `table`, from the code of (15, 0) in its base table: the number of zeros
    after it, then a sign bit, that first make a whole codeword. (Zeros keep the value 15, which
    both decoders can output at this gain.)"""
    escape = [code for code, key in base.items() if key == (15, 0)][0]
    tries = [list(escape) + [0] * k + [0] for k in range(16)]
    verdicts, _ = whole([(pair_probe(b, 0, table, 170), pair_probe(b, 1, table, 170))
                         for b in tries], first_only=True)
    return verdicts.index(True)


def check_shared(table, base, linbits, basis, table_levels):
    """Checks every codeword of the base table decodes in `table` to the same values, with
    linbits read most significant bit first."""
    rng = random.Random(table)
    probes, expected = [], []
    for code, key in sorted(base.items()):
        for extra in ((1, 2) if 15 in key else (0,)):
            bits, values_ = list(code), []
            for k in key:
                v = k + (extra if k == 15 else 0)
                if k == 15:
                    bits += [(extra >> (linbits - 1 - i)) & 1 for i in range(linbits)]
                sign = rng.randrange(2) if v else 0
                if v:
                    bits.append(sign)
                values_.append(-v if sign else v)
            probes.append((pair_probe(bits, 0, table, 170), pair_probe(bits, 1, table, 170)))
            expected.append(values_)
    verdicts, out = whole(probes)
    if not all(verdicts):
        raise ValueError("table %d: a codeword isn't whole" % table)
    for i, values_ in enumerate(expected):
        c = values({d: out[d][2 * i][0] for d in DECODERS}, basis, (0, 1))
        got = [level(x, table_levels) * (-1 if x < 0 else 1) for x in c]
        if got != values_:
            raise ValueError("table %d: %s decodes to %s" % (table, values_, got))
    return len(expected)


def rust_codes(name, doc, codes, width):
    rows = []
    for code, key in sorted(codes.items(), key=lambda kv: (len(kv[0]), kv[0])):
        value = 0
        for k in key:
            value = value * (1 << width) + k
        rows.append("(0b%s, %d, 0x%02x)" % (text(code) or "0", len(code), value))
    lines = ["    " + ", ".join(rows[i:i + 6]) + "," for i in range(0, len(rows), 6)]
    return ("%s\n#[rustfmt::skip]\npub(crate) static %s: [(u32, u8, u8); %d] = [\n%s\n];\n"
            % (doc, name, len(rows), "\n".join(lines)))


def main():
    zero, lines = line_codes()
    basis = responses(zero, lines)
    low = responses(zero, lines, gain=170)
    found = {}
    for table in list(range(0, 17)) + [24]:
        found[table] = pair_table(table, low if table == 24 else basis, 170 if table == 24 else GAIN)
        say("table %d: %d whole codewords" % (table, len(found[table])))
    quads = {select: quad_table(select, basis) for select in (0, 1)}
    table_levels = levels(list(found.values()))
    say("levels: %s" % ", ".join("%.4f" % x for x in table_levels))
    empty = [t for t in found if all(len(b) == 1 for b in found[t]) and
             all(not any(c) for c in found[t].values())]
    say("tables reading no bits: %s" % empty)
    codes, linbits = {}, {}
    for table in found:
        if table in empty:
            continue
        top = max(level(x, table_levels) for c in found[table].values() for x in c)
        linbits[table] = 0 if top <= 15 else (top - 14).bit_length() - 1
        if linbits[table] and top != 15 + (1 << linbits[table]) - 1:
            raise ValueError("table %d: top level %d" % (table, top))
        codes[table] = codewords(found[table], table_levels, linbits[table], signs)
        say("table %d: %d codes, values up to %d, linbits %d, longest %d bits" %
            (table, len(codes[table]), top, linbits[table], max(map(len, codes[table]))))
    quad_codes = {s: codewords(quads[s], [0.0, 1.0], 0, signs) for s in quads}
    shared = {}
    for table in list(range(17, 24)) + list(range(25, 32)):
        base = 16 if table < 24 else 24
        linbits[table] = find_linbits(table, codes[base])
        count = check_shared(table, codes[base], linbits[table], low, table_levels)
        shared[table] = base
        say("table %d: code of table %d, linbits %d, %d codewords checked" %
            (table, base, linbits[table], count))
    write(codes, quad_codes, linbits, shared, empty)


def write(codes, quad_codes, linbits, shared, empty):
    out = ["//! MP3's Huffman code books, measured from two black-box decoders by",
           "//! `measure_huffman.py`, which wrote this file (`docs/observations/mp3-huffman.md`).",
           "//! Each entry is (codeword, length in bits, values), the values packed four bits",
           "//! each, first value highest; sign bits and linbits follow the codeword.", ""]
    for table in sorted(codes):
        out.append(rust_codes("PAIRS_%d" % table,
                              "/// The code book `table_select` %d names." % table,
                              codes[table], 4))
    names = ["count1 table 0 (`count1table_select` 0)", "count1 table 1"]
    for select in (0, 1):
        out.append(rust_codes("QUADS_%d" % select, "/// The code book of %s, four values "
                              "of 0 or 1 packed a bit each." % names[select],
                              quad_codes[select], 1))
    rows = []
    for table in range(32):
        if table in empty:
            rows.append("    None,")
        else:
            base = shared.get(table, table)
            rows.append("    Some((&PAIRS_%d, %d)),  // %d" % (base, linbits[table], table))
    out.append("/// A code book: (codeword, length, values) for each codeword.\n"
               "pub(crate) type Codes = &'static [(u32, u8, u8)];\n")
    out.append("/// Each `table_select` value's code book and linbits; `None` reads no bits and"
               "\n/// gives zeros.\n#[rustfmt::skip]\npub(crate) static PAIR_TABLES: "
               "[Option<(Codes, u8)>; 32] = [\n%s\n];\n" % "\n".join(rows))
    with open(os.path.join(HERE, "huffman.rs"), "w") as f:
        f.write("\n".join(out))


if __name__ == "__main__":
    main()
