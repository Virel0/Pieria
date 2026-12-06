"""Measures MP3's joint stereo from two black-box decoders, ffmpeg's and Apple's AudioToolbox:
mid/side's scale, intensity stereo's ratios by position, and where intensity stereo starts.
Writes stereo.rs beside this script.

    python3 measure_stereo.py

docs/observations/mp3-stereo.md says why and how. In short: crafted joint stereo frames put
known values on the left (or mid) channel's lines and known scale factors (intensity positions)
on the right channel, and both channels' values are read back through the measured synthesis
(synthesis.rs, model.py) by least squares. Standard library only.
"""

import math
import os
import sys

import measure_scale as scale
from lab import DECODERS, Granule, encode_lines, run_probes
from model import Reader

HERE = os.path.dirname(os.path.abspath(__file__))
GAIN = 190
LSB = 1 / 32768


def say(*args):
    print(*args, file=sys.stderr)


def granule(part2, lines, values=None, block_type=0, mixed=0, **fields):
    top = (max(lines) // 2 + 1) if lines else 0
    spectrum = [0] * (2 * top)
    for i, k in enumerate(lines):
        spectrum[k] = values[i] if values else 1
    bits = list(part2) + encode_lines(spectrum, 1 if all(abs(v) <= 1 for v in spectrum) else 15)
    table = 1 if all(abs(v) <= 1 for v in spectrum) else 15
    if block_type:
        return Granule(bits, big_values=top, tables=(table, table), block_type=block_type,
                       mixed=mixed, global_gain=GAIN, **fields)
    return Granule(bits, big_values=top, tables=(table,) * 3, global_gain=GAIN, **fields)


def stereo(pairs, mode_extension, rate=44100, block_type=0, mixed=0):
    """Runs joint stereo probes, each a (left, right) pair of granules."""
    after = scale.following(block_type, mixed)
    second = [Granule(block_type=after.block_type, mixed=after.mixed)] * 2 if after else None
    out = run_probes([list(p) for p in pairs], rate=rate, channels=2, mode=1,
                     extra=lambda i: (None, mode_extension, second))
    return [{d: out[d][i] for d in DECODERS} for i in range(len(pairs))]


READERS = {}


def read(out, lines, block_type=0, mixed=False, widths=None):
    """Both channels' values on `lines`, per decoder, each checked to sit on them."""
    key = (tuple(lines), block_type, mixed, tuple(widths or ()))
    if key not in READERS:
        READERS[key] = Reader(scale.MODEL, lines, block_type, mixed, widths,
                              2 ** ((GAIN - 210) / 4))
    r = READERS[key]
    found = {}
    for d in DECODERS:
        found[d] = []
        for ch in (0, 1):
            values, residual = r.read(out[d][ch])
            if residual > (2e-6 if d == "mp3float" else 3 * LSB):
                raise ValueError("%s channel %d isn't on the lines (%.2e)" % (d, ch, residual))
            found[d].append(values)
    return found


def agree(found, tolerance=2e-3):
    for ch in (0, 1):
        for a, b in zip(found["mp3float"][ch], found["mp3_at"][ch]):
            if abs(a - b) > tolerance + 2e-3 * abs(a):
                raise ValueError("the decoders disagree: %s" % found)
    return found["mp3float"]


EDGES = [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288,
         342, 418, 576]
WIDTHS = [4, 4, 4, 4, 6, 8, 10, 12, 14, 18, 22, 30, 56]


def read_scale():
    """44.1 kHz's bands, from scale.rs (measure_scale.py)."""
    import re
    text = open(os.path.join(HERE, "scale.rs")).read()
    edges = text.split("LONG_EDGES", 1)[1].split("= [", 1)[1]
    first = [int(x) for x in re.findall(r"\d+", edges.split("]", 1)[0])]
    widths = text.split("SHORT_WIDTHS", 1)[1].split("= [", 1)[1]
    short = [int(x) for x in re.findall(r"\d+", widths.split("]", 1)[0])]
    if first != EDGES or short != WIDTHS:
        raise ValueError("scale.rs's 44.1 kHz bands differ from the ones here")


def positions_bits(v, bands=21, bits=3):
    out = []
    for _ in range(bands):
        out += [(v >> (bits - 1 - i)) & 1 for i in range(bits)]
    return out


def mid_side():
    lines = [10, 100, 300]
    pairs = [(granule([], lines), granule([], [])), (granule([], []), granule([], lines))]
    outs = [agree(read(o, lines)) for o in stereo(pairs, 2)]
    mid, side = outs
    values = mid[0] + mid[1] + side[0] + [-v for v in side[1]]
    worst = max(abs(v - 1 / math.sqrt(2)) for v in values)
    say("mid/side (mode extension 2): left = (mid + side) k, right = (mid - side) k, "
        "k within %.1e of 1/sqrt(2)" % worst)
    global MS_WORST
    MS_WORST = worst
    if worst > 1e-5:
        raise ValueError("mid/side scale")
    return 1 / math.sqrt(2)


def intensity_mpeg1():
    """Ratios by position, every band at once (scalefac_compress 13: three bits a band), with
    and without mid/side."""
    lines = EDGES[:-1]
    ratios = []
    for mode_extension in (1, 3):
        pairs = [(granule([], lines), Granule(positions_bits(v), scalefac_compress=13,
                                              global_gain=GAIN)) for v in range(8)]
        for v, out in enumerate(stereo(pairs, mode_extension)):
            left, right = agree(read(out, lines))
            pair = (left[0], right[0])
            if any(abs(a - pair[0]) > 1e-5 or abs(b - pair[1]) > 1e-5 for a, b in zip(left, right)):
                raise ValueError("position %d differs between bands" % v)
            if mode_extension == 1 and v < 7:
                ratios.append(pair)
            say("intensity, mode extension %d, position %d: left %.6f, right %.6f (all 22 bands)"
                % (mode_extension, v, pair[0], pair[1]))
    for v, (kl, kr) in enumerate(ratios):
        t = math.tan(v * math.pi / 12)
        form = (t / (1 + t), 1 / (1 + t)) if v < 6 else (1.0, 0.0)
        if abs(kl - form[0]) > 1e-5 or abs(kr - form[1]) > 1e-5:
            raise ValueError("position %d isn't tan/(1 + tan)" % v)
    return ratios


def bound_long():
    """Right channel values at line x: intensity starts at the band after x's."""
    lines = EDGES[:-1]
    starts = []
    xs = [1, 3, 5, 13, 31, 37, 89, 135, 343, 417, 419, 575]
    pairs = []
    for x in xs:
        top = x // 2 + 1
        spectrum = [0] * (2 * top)
        spectrum[x] = 1
        right = Granule(positions_bits(3) + encode_lines(spectrum, 1), big_values=top,
                        tables=(1, 1, 1), scalefac_compress=13, global_gain=GAIN)
        pairs.append((granule([], lines), right))
    for x, out in zip(xs, stereo(pairs, 1)):
        left, _ = agree(read(out, lines + [x]))
        first = next((b for b in range(22) if abs(left[b] - 0.5) < 1e-4), 22)
        band = max(b for b in range(22) if EDGES[b] <= x)
        if first != band + 1:
            raise ValueError("value at line %d: intensity from band %d" % (x, first))
        starts.append((x, first))
    say("intensity starts at the band after the right channel's last value: %s" % starts)


def last_band():
    """Band 21 (no scale factor) takes band 20's position."""
    lines = EDGES[:-1]
    right = Granule(positions_bits(3, 20) + [0, 0, 1], scalefac_compress=13, global_gain=GAIN)
    out = stereo([(granule([], lines), right)], 1)[0]
    left, _ = agree(read(out, lines))
    if abs(left[21] - left[20]) > 1e-5 or abs(left[21] - left[19]) < 1e-3:
        raise ValueError("band 21: %s" % left[19:])
    say("band 21 takes band 20's position")


def short_positions(v, band11=None):
    out = []
    for b in range(12):
        for w in range(3):
            value = band11 if (b == 11 and band11 is not None) else v
            out += [(value >> 2) & 1, (value >> 1) & 1, value & 1]
    return out


def bound_short():
    """Short blocks: each window's intensity starts at the band after its own last value; band
    12 (no scale factor) takes band 11's position."""
    lines, k = [], 0
    for width in WIDTHS:
        for w in range(3):
            lines.append(k)
            k += width
    found = []
    cases = [(None, None), (2, 1), (5, 0), (9, 2)]
    pairs = []
    for case in cases:
        part2 = short_positions(3, 1)
        if case[0] is None:
            pairs.append((granule([], lines, block_type=2),
                          Granule(part2, scalefac_compress=13, global_gain=GAIN, block_type=2)))
            continue
        b, w = case
        x = sum(3 * n for n in WIDTHS[:b]) + w * WIDTHS[b] + 1
        top = x // 2 + 1
        spectrum = [0] * (2 * top)
        spectrum[x] = 1
        right = Granule(part2 + encode_lines(spectrum, 1), big_values=top, tables=(1, 1),
                        scalefac_compress=13, global_gain=GAIN, block_type=2)
        pairs.append((granule([], lines, block_type=2), right))
    widths = WIDTHS
    for case, out in zip(cases, stereo(pairs, 1, block_type=2)):
        extra = [] if case[0] is None else [sum(3 * n for n in WIDTHS[:case[0]]) +
                                             case[1] * WIDTHS[case[0]] + 1]
        left, _ = agree(read(out, lines + extra, 2, False, widths))
        starts = []
        for w in range(3):
            column = [left[3 * b + w] for b in range(13)]
            first = next((b for b in range(13) if column[b] < 0.99), 13)
            starts.append(first)
            expect = 0 if case[0] is None or case[1] != w else case[0] + 1
            if first != expect:
                raise ValueError("short case %s window %d: from band %d" % (case, w, first))
            if abs(column[12] - column[11]) > 1e-5:
                raise ValueError("band 12 doesn't take band 11's position")
        found.append((case, starts))
    say("short blocks: each window's intensity starts after its own last value (band, window "
        "-> starts by window): %s; band 12 takes band 11's position" % found)


def lsf_ratios():
    """MPEG-2's intensity positions: which `scalefac_compress` values give which family, and each
    family's ratios, from the right channel's tables in lsf_intensity.rs."""
    import measure_scale as scale
    text = open(os.path.join(HERE, "lsf_intensity.rs")).read()
    body = text.split("LSF_LONG_INTENSITY:", 1)[1].split("= [", 1)[1].split("];", 1)[0]
    import re
    packed = [int(x, 16) for x in re.findall(r"0x([0-9a-f]+)", body)]
    def bits_of(c):
        out = []
        for i in range(4):
            run = (packed[c] >> (16 * i)) & 0xFFFF
            out += [run >> 8] * (run & 0xFF)
        return out
    edges = [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336,
             396, 464, 522, 576]
    lines = edges[:-1]
    families = {}
    probes = []
    swept = set()
    for c in range(512):
        bits = bits_of(c)
        # The first of the longest positions carries the probe; the rest stay 0.
        at = max(range(len(bits)), key=lambda i: (bits[i], -i)) if bits else 0
        n = bits[at] if bits else 0
        largest = (1 << n) - 1
        # Every position for the first value of each parity and length; the first, second and
        # largest for the rest.
        if (c & 1, n) in swept:
            values = sorted({0, min(1, largest), largest})
        else:
            swept.add((c & 1, n))
            values = range(largest + 1)
        for v in values:
            part2 = []
            for i, m in enumerate(bits):
                value = v if i == at else 0
                part2 += [(value >> (m - 1 - j)) & 1 for j in range(m)]
            probes.append((c, v, (n, at), part2))
    pairs = [(granule([], lines), Granule(p, scalefac_compress=c, global_gain=GAIN))
             for c, v, bits, p in probes]
    outs = []
    for start in range(0, len(pairs), 400):
        outs += stereo(pairs[start:start + 400], 1, rate=22050)
    table = {}
    disputes = {}
    for (c, v, bits, _), out in zip(probes, outs):
        found = read(out, lines)
        n, at = bits
        pairs = {d: (round(found[d][0][at], 4), round(found[d][1][at], 4)) for d in DECODERS}
        key = (c & 1, n, v)
        if abs(pairs["mp3float"][0] - pairs["mp3_at"][0]) > 2e-3 or \
                abs(pairs["mp3float"][1] - pairs["mp3_at"][1]) > 2e-3:
            disputes.setdefault(key, set()).add((pairs["mp3float"], pairs["mp3_at"]))
        table.setdefault(key, set()).add(pairs["mp3float"])
    for key in sorted(table):
        if len(table[key]) != 1:
            raise ValueError("position %s isn't one ratio: %s" % (key, table[key]))
    for key in sorted(disputes):
        say("disputed: MPEG-2 intensity, parity %d, %d bits, position %d: %s"
            % (key + (sorted(disputes[key]),)))
    return {k: next(iter(v)) for k, v in table.items()}


def illegal_mpeg1():
    """Which MPEG-1 position isn't intensity stereo: 7 whatever the length, or each length's
    largest? Positions 7 in 4- and 3-bit bands (scalefac_compress 15), 3 in 2-bit ones (9)."""
    lines = EDGES[:-1]
    seven = []
    for _ in range(11):
        seven += [0, 1, 1, 1]
    for _ in range(10):
        seven += [1, 1, 1]
    pairs = [(granule([], lines), Granule(seven, scalefac_compress=15, global_gain=GAIN)),
             (granule([], lines), Granule([1] * 42, scalefac_compress=9, global_gain=GAIN))]
    outs = stereo(pairs, 1)
    left, _ = agree(read(outs[0], lines))
    if any(abs(v - 1) > 1e-5 for v in left):
        raise ValueError("position 7 in 4-bit bands: %s" % left)
    left, _ = agree(read(outs[1], lines))
    if any(abs(v - INTENSITY_3[0]) > 1e-5 for v in left):
        raise ValueError("position 3 in 2-bit bands: %s" % left)
    say("MPEG-1: position 7 isn't intensity stereo in 3- and 4-bit bands; 3 in 2-bit bands is")


INTENSITY_3 = [0.5]
MS_WORST = None


def main():
    read_scale()
    illegal_mpeg1()
    ms = mid_side()
    ratios = intensity_mpeg1()
    bound_long()
    last_band()
    bound_short()
    lsf = lsf_ratios()
    merged = {}
    for (family, n, v), pair in lsf.items():
        if merged.setdefault((family, v), pair) != pair:
            raise ValueError("position %d differs between lengths" % v)
    for key in sorted(merged):
        say("MPEG-2 intensity, scalefac_compress parity %d, position %d: left %.4f, right %.4f"
            % (key + merged[key]))
    write(ms, ratios, merged)


def lsf_form(family, v):
    """2^(-k/4) (family 0) or 2^(-k/2) (family 1) with k = (v + 1) / 2, on the left for odd
    positions and the right for even ones."""
    k = (v + 1) // 2
    r = 2 ** (-k / (4 if family == 0 else 2))
    return (r, 1.0) if v % 2 else (1.0, r)


def write(ms, ratios, lsf):
    # ffmpeg's decoder: positions 0 to 15 follow the form, 16 and up aren't intensity stereo
    # (left keeps the mid, right its own lines, here none).
    worst = max(abs(a - b) for key, pair in lsf.items() if key[1] < 16
                for a, b in zip(pair, lsf_form(*key)))
    say("MPEG-2 intensity ratios, positions 0 to 15: within %.1e of the form in lsf_form"
        % worst)
    if worst > 1e-4 or any(pair != (1.0, 0.0) for key, pair in lsf.items() if key[1] >= 16):
        raise ValueError("MPEG-2 intensity ratios don't follow the form")
    lsf = {key: lsf_form(*key) for key in lsf if key[1] < 16}
    ratios = [((t / (1 + t)), 1 / (1 + t)) if v < 6 else (1.0, 0.0)
              for v, t in ((v, math.tan(v * math.pi / 12)) for v in range(7))]
    rows = []
    for family in (0, 1):
        steps = []
        for v in range(16):
            if (family, v) not in lsf:
                raise ValueError("a position wasn't measured")
            # As steps of 2^-1/4 for each side.
            left, right = (-4 * math.log2(r) for r in lsf[(family, v)])
            steps.append("(%d, %d)" % (round(left), round(right)))
        rows.append("    [%s]," % ", ".join(steps))
    text = ["//! MP3's joint stereo constants, measured from two black-box decoders by",
            "//! `measure_stereo.py`, which wrote this file (`docs/observations/mp3-stereo.md`).",
            "",
            "/// Mid/side: left = (mid + side) k, right = (mid - side) k; k measured within %.0e of"
            % MS_WORST, "/// 1/sqrt(2).",
            "pub(crate) const MID_SIDE: f64 = std::f64::consts::FRAC_1_SQRT_2;", "",
            "/// MPEG-1 intensity stereo: (left, right) from the mid by position 0 to 6, measured"
            " within\n/// 1e-5 of tan(p pi / 12) / (1 + tan(p pi / 12)) and 1 / (1 + tan(p pi / "
            "12)).",
            "pub(crate) static INTENSITY: [(f64, f64); 7] = [%s];" %
            ", ".join("(%.9f, %.9f)" % r for r in ratios), "",
            "/// MPEG-2 and 2.5 intensity stereo: (left, right) as steps of 2^-1/4, by"
            " `scalefac_compress`'s\n/// lowest bit and position, as ffmpeg's decoder gives them:"
            " positions from 16 aren't\n/// intensity stereo (AudioToolbox's continues the "
            "ratios, and takes a band's largest\n/// position as none).",
            "#[rustfmt::skip]",
            "pub(crate) static INTENSITY_LSF: [[(u8, u8); 16]; 2] = ["] + rows + ["];\n"]
    with open(os.path.join(HERE, "stereo.rs"), "w") as f:
        f.write("\n".join(text))


if __name__ == "__main__":
    main()
