"""Measures what scales MP3's spectral values and where its scale factor bands lie, from two
black-box decoders, ffmpeg's and Apple's AudioToolbox, and writes scale.rs, lsf.rs and
lsf_intensity.rs beside this script.

    python3 measure_scale.py

docs/observations/mp3-scale.md says why and how. In short: crafted granules put known values
on known lines (huffman.rs's code books), and the values the decoders give them are read back
through the measured synthesis (synthesis.rs, model.py) by least squares. Standard library
only.
"""

import math
import os
import sys

from lab import DECODERS, RATES, Granule, encode_lines, encode_pair, run_probes
from model import Model, Reader

HERE = os.path.dirname(os.path.abspath(__file__))
ZERO_GAIN = 210
LSB = 1 / 32768
# Low enough that a granule full of values stays inside AudioToolbox's 16-bit range.
EDGE_GAIN = 176
MODEL = Model()


def say(*args):
    print(*args, file=sys.stderr)


def amp(gain):
    return 2 ** ((gain - ZERO_GAIN) / 4)


def response(k, block_type=0, mixed=False, widths=None):
    key = (k, block_type, mixed, tuple(widths or ()))
    if key not in RESPONSES:
        spectrum = [0.0] * 576
        spectrum[k] = 1.0
        RESPONSES[key] = MODEL.granule(spectrum, block_type, mixed, widths)
    return RESPONSES[key]


RESPONSES = {}


def project(x, r):
    return sum(a * b for a, b in zip(x, r)) / sum(b * b for b in r)


def usable(d, x):
    """AudioToolbox's output is 16-bit and clips: its measurements count only where the output
    is well inside that range."""
    top = max(abs(v) for v in x)
    return d == "mp3float" or 300 * LSB < top < 0.9


def gain_law():
    probes = [[Granule(encode_pair(1, 1, 0), big_values=1, tables=(1, 1, 1), global_gain=g)]
              for g in range(256)]
    out = run_probes(probes)
    worst = {d: 0.0 for d in DECODERS}
    counted = {d: 0 for d in DECODERS}
    for g in range(256):
        for d in DECODERS:
            x = out[d][g][0]
            if not usable(d, x):
                continue
            value = project(x, response(0))
            worst[d] = max(worst[d], abs(value / amp(g) - 1))
            counted[d] += 1
    say("global gain: value 1 comes out as 2^((gain - %d) / 4); ffmpeg at all %d gains within "
        "%.1e, AudioToolbox at the %d it can output within %.1e (relative)" % (
            ZERO_GAIN, counted["mp3float"], worst["mp3float"], counted["mp3_at"],
            worst["mp3_at"]))
    if worst["mp3float"] > 1e-5 or worst["mp3_at"] > 2e-3:
        raise ValueError("gain law")


def requantization_law(top=15 + 8191):
    probes, gains = [], []
    for q in range(1, top + 1):
        g = max(0, min(255, round(ZERO_GAIN + 4 * math.log2(0.3 / q ** (4 / 3)))))
        gains.append(g)
        probes.append([Granule(encode_pair(31, q, 0), big_values=1, tables=(31, 31, 31),
                               global_gain=g)])
    worst = {d: 0.0 for d in DECODERS}
    counted = {d: 0 for d in DECODERS}
    r0 = response(0)
    for start in range(0, top, 2048):
        out = run_probes(probes[start:start + 2048])
        for i, x in enumerate(out["mp3float"]):
            q = start + i + 1
            for d in DECODERS:
                pcm = out[d][i][0]
                if not usable(d, pcm):
                    continue
                value = project(pcm, r0) / amp(gains[q - 1])
                worst[d] = max(worst[d], abs(value / q ** (4 / 3) - 1))
                counted[d] += 1
    say("requantization: value q comes out as q^(4/3), q = 1 to %d (table 31); ffmpeg within "
        "%.1e at all %d, AudioToolbox within %.1e at %d (relative)" % (
            top, worst["mp3float"], counted["mp3float"], worst["mp3_at"], counted["mp3_at"]))
    if worst["mp3float"] > 1e-5 or worst["mp3_at"] > 2e-3:
        raise ValueError("requantization law")


def long_edges(rate):
    """Each long block band's end, from where region 0 (table 1) and region 1 end: with n bands
    in the regions coded by table 1 and the rest by table 0 (which gives zeros), the lines up
    to the n-th band's end hold the values."""
    edges = []
    start = 0
    for n in range(1, 23):
        region0 = min(n - 1, 15)
        region1 = n - 2 - region0
        tables = (1, 0, 0) if region1 < 0 else (1, 1, 0)
        bits = encode_lines([1, 0] * 288, 1)
        probe = [Granule(bits, big_values=288, tables=tables, region0=region0,
                         region1=max(region1, 0), global_gain=EDGE_GAIN)]
        out = run_probes([probe], rate=rate)
        found = {}
        for d in DECODERS:
            x = out[d][0][0]
            # The model's output with value 1 on every even line below k, for each k from the
            # last band's end on: the one that matches is this band's end.
            a = amp(EDGE_GAIN)
            fit = [a * v for v in cumulative(start)]
            best = None
            for k in range(start, 578, 2):
                if k > start:
                    r = response(k - 2)
                    fit = [f + a * v for f, v in zip(fit, r)]
                error = max(abs(u - v) for u, v in zip(fit, x))
                if best is None or error < best[0]:
                    best = (error, k)
            if best[0] > (2e-6 if d == "mp3float" else 2 * LSB):
                raise ValueError("%d Hz, %d bands: no band end fits (%.2e)" % (rate, n, best[0]))
            found[d] = best[1]
        if found["mp3float"] != found["mp3_at"]:
            raise ValueError("the decoders disagree on band %d's end: %s" % (n, found))
        edges.append(found["mp3float"])
        start = found["mp3float"]
        if start >= 576:
            break
    return edges


def cumulative(k):
    """The model's output with value 1 on every even line below k."""
    total = [0.0] * 2304
    for i in range(0, k, 2):
        total = [t + v for t, v in zip(total, response(i))]
    return total


def short_widths(rate):
    """The short blocks' band widths, from where each line lands (measure_synthesis.py)."""
    import measure_synthesis
    data = measure_synthesis.lines(2, rate=rate)
    found = {d: measure_synthesis.short_widths(MODEL, data[d], amp(measure_synthesis.GAIN))
             for d in ("mp3float",)}
    widths = found["mp3float"]
    # AudioToolbox: every line where ffmpeg's lands, within its 16-bit steps.
    a = amp(measure_synthesis.GAIN)
    worst = 0.0
    for k in range(0, 576, 5):
        spectrum = [0.0] * 576
        spectrum[k] = a
        predicted = MODEL.granule(spectrum, 2, False, widths)
        worst = max(worst, max(abs(u - v) for u, v in zip(predicted, data["mp3_at"][k])))
    if worst > 2 * LSB:
        raise ValueError("AudioToolbox's short lines land elsewhere at %d Hz" % rate)
    return widths


SF_GAIN = 190


def spectrum_bits(lines, block_type=0):
    """Table 1 bits putting value 1 on each of `lines`, and the big_values that hold them."""
    top = max(lines) // 2 + 1
    values = [1 if k in lines else 0 for k in range(2 * top)]
    return encode_lines(values, 1), top


READERS = {}


def reader(lines, block_type=0, mixed=False, widths=None):
    key = (tuple(lines), block_type, mixed, tuple(widths or ()))
    if key not in READERS:
        READERS[key] = Reader(MODEL, lines, block_type, mixed, widths, amp(SF_GAIN))
    return READERS[key]


def read_values(out, lines, block_type=0, mixed=False, widths=None, check=True):
    """Each decoder's values on `lines` (1 for value 1 at SF_GAIN), checked to agree."""
    r = reader(lines, block_type, mixed, widths)
    found = {}
    for d in DECODERS:
        values, residual = r.read(out[d])
        if check and residual > (2e-6 if d == "mp3float" else 3 * LSB):
            raise ValueError("%s's output isn't on the lines (%.2e)" % (d, residual))
        found[d] = values
    for a, b in zip(found["mp3float"], found["mp3_at"]):
        if abs(a - b) > 0.01 * max(1.0, abs(a)) + 60 * LSB / amp(SF_GAIN):
            raise ValueError("the decoders disagree: %s" % found)
    return found["mp3float"]


def granule(part2, lines, block_type=0, mixed=0, **fields):
    huffman, top = spectrum_bits(lines)
    if block_type:
        return Granule(list(part2) + huffman, big_values=top, tables=(1, 1),
                       block_type=block_type, mixed=mixed, global_gain=SF_GAIN, **fields)
    return Granule(list(part2) + huffman, big_values=top, tables=(1, 1, 1),
                   global_gain=SF_GAIN, **fields)


def following(block_type, mixed):
    """The granule after a probe, as encoders' streams have it (mp3-synthesis.md)."""
    if block_type == 2:
        return Granule(block_type=2, mixed=1) if mixed else Granule(block_type=3)
    if block_type == 1:
        return Granule(block_type=2)
    return None


def run(granules, rate=44100, block_type=0, mixed=0):
    after = following(block_type, mixed)
    extra = (lambda i: (None, 0, [after])) if after else None
    out = run_probes([[g] for g in granules], rate=rate, extra=extra)
    return [{d: out[d][i][0] for d in DECODERS} for i in range(len(granules))]


def part2_lengths(lines, compress_values, lsf=False, rate=44100, block_type=0, mixed=0,
                  most=130, **fields):
    """For each scalefac_compress value, the number of scale factor bits: the length of zeros
    before the Huffman data that puts the values on `lines` and nowhere else (scale factors of
    0 leave them whole steps of 2^-1/2 from 1)."""
    probes = []
    for c in compress_values:
        for n in range(most):
            probes.append(granule([0] * n, lines, block_type, mixed, scalefac_compress=c,
                                  **fields))
    outs = run(probes, rate, block_type, mixed)
    expected = None
    lengths = {}
    for i, c in enumerate(compress_values):
        fits = []
        for n in range(most):
            out = outs[i * most + n]
            try:
                values = read_values(out, lines, block_type, mixed, WIDTHS[rate], check=True)
            except ValueError:
                continue
            # Whole steps of 2^-1/2 on every line (a preflag from scalefac_compress may lower
            # some), and nothing on other lines.
            if all(v > 0 and abs(-2 * math.log2(v) - round(-2 * math.log2(v))) < 1e-3
                   for v in values):
                fits.append(n)
        if len(fits) != 1:
            raise ValueError("scalefac_compress %d: lengths that fit: %s" % (c, fits))
        lengths[c] = fits[0]
    return lengths


WIDTHS = {}


def bit_layout(lines, c, length, block_type=0, mixed=0, rate=44100, **fields):
    """Sets each scale factor bit alone and reads which line's value it lowers and by how much:
    gives, per bit, (index into `lines`, the step in log2 of the value)."""
    probes = []
    for i in range(length):
        part2 = [0] * length
        part2[i] = 1
        probes.append(granule(part2, lines, block_type, mixed, scalefac_compress=c, **fields))
    outs = run(probes, rate, block_type, mixed)
    layout = []
    for i, out in enumerate(outs):
        values = read_values(out, lines, block_type, mixed, WIDTHS[rate])
        moved = [(j, math.log2(v)) for j, v in enumerate(values) if abs(v - 1) > 1e-4]
        if len(moved) != 1:
            raise ValueError("bit %d moves %s" % (i, moved))
        layout.append(moved[0])
    return layout


def explain_layout(layout, names):
    """Groups consecutive bits by what they scale: [(name, bits, steps of the first bit)]."""
    groups = []
    for j, step in layout:
        if groups and groups[-1][0] == names[j]:
            groups[-1][1] += 1
            groups[-1][2].append(step)
        else:
            groups.append([names[j], 1, [step]])
    return groups


def all_ones_steps(lines, compress_lengths, block_type=0, mixed=0, rate=44100, **fields):
    """With every scale factor bit set: each line's value, as steps of 2^-1/2, per
    scalefac_compress value."""
    cs = sorted(compress_lengths)
    probes = [granule([1] * compress_lengths[c], lines, block_type, mixed, scalefac_compress=c,
                      **fields) for c in cs]
    outs = run(probes, rate, block_type, mixed)
    found = {}
    for c, out in zip(cs, outs):
        values = read_values(out, lines, block_type, mixed, WIDTHS[rate])
        found[c] = [whole_steps(-2 * math.log2(v)) for v in values]
    return found


def whole_steps(x, tolerance=1e-3):
    n = round(x)
    if abs(x - n) > tolerance:
        raise ValueError("%.4f isn't a whole number of steps" % x)
    return n


def slen_from_max(steps):
    """A scale factor of n bits read as all ones is 2^n - 1."""
    out = []
    for s in steps:
        n = (s + 1).bit_length() - 1
        if (1 << n) - 1 != s:
            raise ValueError("%d steps isn't 2^n - 1" % s)
        out.append(n)
    return out


def pretab(lines, rate=44100):
    """preflag 1 with every scale factor 0: each band's steps, with scalefac_scale 0 and 1."""
    probes = [granule([], lines, preflag=1, scalefac_scale=s) for s in (0, 1)]
    outs = run(probes, rate)
    steps = []
    for out in outs:
        values = read_values(out, lines, 0, 0, WIDTHS[rate])
        steps.append([-2 * math.log2(v) for v in values])
    return steps


def scfsi_groups(lines, c, length):
    """For each scfsi bit set alone: the second granule's scale factor bits (zeros) that make
    the output whole, and which bands then take the first granule's scale factors (all ones,
    the first granule holding no values)."""
    groups = []
    for flag in range(4):
        scfsi = [1 if i == flag else 0 for i in range(4)]
        first = Granule([1] * length, scalefac_compress=c, global_gain=SF_GAIN)
        probes = [granule([0] * n, lines, scalefac_compress=c) for n in range(length + 1)]
        out = run_probes([[first] for _ in probes], extra=lambda i: (scfsi, 0, [probes[i]]),
                         offset=576)
        fits = []
        for n in range(length + 1):
            try:
                values = read_values({d: out[d][n][0] for d in DECODERS}, lines, 0, 0,
                                     WIDTHS[44100])
            except ValueError:
                continue
            copied = [b for b, v in enumerate(values) if abs(v - 1) > 1e-4]
            if all(abs(v - 1) < 1e-4 or abs(v - 2 ** -7.5) < 1e-4 * 2 ** -7.5
                   or abs(v - 2 ** -3.5) < 1e-4 * 2 ** -3.5 for v in values):
                fits.append((n, copied))
        if len(fits) != 1:
            raise ValueError("scfsi bit %d: %s" % (flag, fits))
        groups.append(fits[0])
    return groups


def short_lines(widths, first_band=0, start=0):
    """The first line of each (band, window) of a short block, and their names."""
    lines, names = [], []
    k = 0
    for b, width in enumerate(widths):
        for win in range(3):
            if b >= first_band and k >= start:
                lines.append(k)
                names.append("band %d window %d" % (b, win))
            k += width
    return lines, names


def subblock_gain(lines, rate=44100):
    """Each window's subblock_gain from 0 to 7, alone: steps of 2^-1/2 it takes off."""
    found = {}
    widths = WIDTHS[rate]
    probes = []
    for win in range(3):
        for g in range(8):
            gains = [0, 0, 0]
            gains[win] = g
            probes.append(granule([], lines, 2, 0, subblock_gain=tuple(gains)))
    outs = run(probes, rate, 2, 0)
    for i, out in enumerate(outs):
        win, g = divmod(i, 8)
        values = read_values(out, lines, 2, 0, widths)
        found[(win, g)] = [-2 * math.log2(v) for v in values]
    return found


def positions(rate, config):
    """One line per scale factor position of a block, and its name: long bands, short bands'
    windows, or a mixed block's long bands then short bands from the first short band at or
    above line 36."""
    edges = EDGES[rate]
    if config == "long":
        return edges[:-2], ["band %d" % b for b in range(len(edges) - 2)]
    widths = WIDTHS[rate]
    if config == "short":
        return short_lines(widths[:-1])
    longs = [e for e in edges[:-1] if e < 36]
    first = 0
    k = 0
    while k < 36:
        k += 3 * widths[first]
        first += 1
    lines, names = short_lines(widths[:-1], first)
    return longs + lines, ["long band %d" % b for b in range(len(longs))] + names


EDGES = {}
CONFIG = {"long": (0, 0), "short": (2, 0), "mixed": (2, 1)}


def first_line(out, block_type, mixed, widths, most):
    """The even line a single value landed on: the best normalised correlation."""
    best = (-1.0, -1)
    norm_x = math.sqrt(sum(v * v for v in out))
    if norm_x == 0:
        raise ValueError("silent output")
    for k in range(0, 2 * most + 2, 2):
        r = response(k, block_type, mixed == 1, widths)
        c = abs(sum(a * b for a, b in zip(out, r))) / (norm_x * math.sqrt(sum(b * b for b in r)))
        best = max(best, (c, k))
    if best[0] < 0.999:
        raise ValueError("no single line (%.4f)" % best[0])
    return best[1]


LSF_ONES = 220


def lsf_probe_bits(part2, lines):
    huffman, top = spectrum_bits(lines)
    return list(part2) + huffman, top


def lsf_run(rate, config, intensity, part2s, lines):
    """Runs LSF probes; each part2 is followed by the Huffman data for `lines`. With
    `intensity`, the probe is the right channel of a joint stereo frame with intensity stereo
    on (the left channel silent), and that channel's output is read."""
    block_type, mixed = CONFIG[config]
    granules = []
    for part2, c in part2s:
        bits, top = lsf_probe_bits(part2, lines) if lines is not None else part2
        fields = dict(scalefac_compress=c, global_gain=SF_GAIN, big_values=top)
        if block_type:
            g = Granule(bits, tables=(1, 1), block_type=block_type, mixed=mixed, **fields)
        else:
            g = Granule(bits, tables=(1, 1, 1), **fields)
        granules.append(g)
    after = following(block_type, mixed)
    if intensity:
        probes = [[Granule(block_type=block_type, mixed=mixed), g] for g in granules]
        second = [Granule(block_type=after.block_type, mixed=after.mixed)] * 2 if after else None
        extra = lambda i: (None, 1, second)
        out = run_probes(probes, rate=rate, channels=2, mode=1, extra=extra)
        return [{d: out[d][i][1] for d in DECODERS} for i in range(len(granules))]
    extra = (lambda i: (None, 0, [after])) if after else None
    out = run_probes([[g] for g in granules], rate=rate, extra=extra)
    return [{d: out[d][i][0] for d in DECODERS} for i in range(len(granules))]


def lsf_lengths(rate, config, intensity, cs):
    """Each value's scale factor bits, found by putting LSF_ONES one bits first: the scale
    factors take theirs, table 1 reads the rest as zero pairs ('1' is (0, 0)), and the value
    after them lands that many pairs on (ffmpeg's decoder; the length is checked by the
    readings that follow)."""
    block_type, mixed = CONFIG[config]
    pairs = LSF_ONES + 2
    part2s = []
    for c in cs:
        bits = [1] * LSF_ONES + encode_pair(1, 1, 0) + [1] * pairs
        part2s.append(((bits, pairs), c))
    outs = lsf_run(rate, config, intensity, part2s, None)
    lengths = {}
    for c, out in zip(cs, outs):
        k = first_line(out["mp3float"], block_type, mixed, WIDTHS[rate], LSF_ONES)
        lengths[c] = LSF_ONES - k // 2
    return lengths


DISPUTED = []
# How far from a whole step a reading may be: AudioToolbox's 16-bit output reads a value
# lowered by 15 steps to within about a sixth of a step.
TOLERANCE = {"mp3float": 0.05, "mp3_at": 0.25}


def read_each(out, lines, block_type, mixed, widths):
    """Each decoder's values on `lines`, each checked to sit on them."""
    r = reader(lines, block_type, mixed, widths)
    found = {}
    for d in DECODERS:
        values, residual = r.read(out[d])
        if residual > (2e-6 if d == "mp3float" else 3 * LSB):
            raise ValueError("%s's output isn't on the lines (%.2e)" % (d, residual))
        found[d] = values
    return found


def lsf_measure(job):
    """Bits of each scale factor position, and the steps zero scale factors leave (a preflag),
    for scalefac_compress values `cs`."""
    try:
        return lsf_job(job)
    except ValueError as e:
        raise ValueError("%d Hz %s%s: %s" % (job[0], job[1], " intensity" if job[2] else "", e))


def lsf_job(job):
    rate, config, intensity, cs = job
    lines, names = positions(rate, config)
    block_type, mixed = CONFIG[config]
    lengths = lsf_lengths(rate, config, intensity, cs)
    part2s = []
    for c in cs:
        part2s += [([0] * lengths[c], c), ([1] * lengths[c], c)]
    outs = lsf_run(rate, config, intensity, part2s, lines)
    found = {}
    for i, c in enumerate(cs):
        zero = read_each(outs[2 * i], lines, block_type, mixed == 1, WIDTHS[rate])
        ones = read_each(outs[2 * i + 1], lines, block_type, mixed == 1, WIDTHS[rate])
        base = {d: [whole_steps(-2 * math.log2(v), TOLERANCE[d]) for v in zero[d]]
                for d in DECODERS}
        steps = {d: [whole_steps(-2 * math.log2(v), TOLERANCE[d]) - b
                     if d == "mp3float" or v * amp(SF_GAIN) > 16 * LSB else None
                     for v, b in zip(ones[d], base[d])] for d in DECODERS}
        # Where AudioToolbox's 16-bit output can't show the lowered value, the check with a
        # scale factor of 1 below stands for it.
        if any(a is not None and a != f for f, a in zip(steps["mp3float"], steps["mp3_at"])):
            raise ValueError("%s %d: the decoders disagree on the bits" % (config, c))
        if base["mp3float"] != base["mp3_at"]:
            DISPUTED.append((rate, config, intensity, c, base["mp3float"], base["mp3_at"]))
        base = base["mp3float"]
        top = steps["mp3float"]
        bits = slen_from_max(top)
        if sum(bits) != lengths[c]:
            raise ValueError("%s %d: bits %s don't add up to %d" % (config, c, bits, lengths[c]))
        found[c] = (bits, base)
    # Check the order of the positions in the stream: a scale factor of 1 in each.
    part2s = []
    for c in cs:
        part2 = []
        for n in found[c][0]:
            part2 += [0] * (n - 1) + [1] if n else []
        part2s.append((part2, c))
    outs = lsf_run(rate, config, intensity, part2s, lines)
    for i, (c, out) in enumerate(zip(cs, outs)):
        values = read_each(out, lines, block_type, mixed == 1, WIDTHS[rate])
        bits, base = found[c]
        for d in DECODERS:
            own = base if d == "mp3float" else [b for b in base]
            disputed = [x for x in DISPUTED if x[:4] == (rate, config, intensity, c)]
            if disputed and d == "mp3_at":
                own = disputed[0][5]
            for v, n, b in zip(values[d], bits, own):
                if abs(-2 * math.log2(v) - b - (1 if n else 0)) > TOLERANCE[d]:
                    raise ValueError("%s %d: positions out of order" % (config, c))
    return found, [x for x in DISPUTED if x[:3] == (rate, config, intensity)]


ORDER = (44100, 48000, 32000, 22050, 24000, 16000, 11025, 12000, 8000)


def mpeg1_scale_factors():
    """MPEG-1's scale factors at 44.1 kHz: bits per scalefac_compress, layout, scalefac_scale,
    pretab, scfsi groups, short and mixed blocks, subblock gain."""
    rate = 44100
    report = {}
    for config in ("long", "short", "mixed"):
        lines, names = positions(rate, config)
        block_type, mixed = CONFIG[config]
        lengths = part2_lengths(lines, range(16), block_type=block_type, mixed=mixed)
        layout = bit_layout(lines, 15, lengths[15], block_type, mixed)
        groups = explain_layout(layout, names)
        for name, count, steps in groups:
            # Most significant bit first; one step of the scale factor is 2^-1/2.
            if [round(s, 3) for s in steps] != [-(2 ** (count - 1 - i)) / 2
                                                for i in range(count)]:
                raise ValueError("%s %s: steps %s" % (config, name, steps))
        if [g[0] for g in groups] != names:
            raise ValueError("%s: positions out of order" % config)
        found = all_ones_steps(lines, lengths, block_type, mixed)
        bits = {c: slen_from_max(found[c]) for c in range(16)}
        for c in range(16):
            if sum(bits[c]) != lengths[c]:
                raise ValueError("%s %d: bits don't add up" % (config, c))
        # Which of the two lengths each position takes: the first where c 15 gives 4 bits.
        which = [1 if n == 4 else 2 for n in bits[15]]
        slen = {}
        for c in range(16):
            pair = [None, None]
            for w, n in zip(which, bits[c]):
                if pair[w - 1] not in (None, n):
                    raise ValueError("%s %d: two lengths in one group" % (config, c))
                pair[w - 1] = n
            slen[c] = tuple(p or 0 for p in pair)
        say("MPEG-1 %s: %d positions, %d bits at scalefac_compress 15, lengths by value %s" % (
            config, len(lines), lengths[15], [slen[c] for c in range(16)]))
        report[config] = (which, slen)
    if report["long"][1] != report["short"][1] or report["long"][1] != report["mixed"][1]:
        raise ValueError("block types give different lengths")
    lines, _ = positions(rate, "long")
    scaled = all_ones_steps(lines, {5: 21, 9: 42}, scalefac_scale=1)
    if scaled[5] != [2] * 21 or scaled[9] != [6] * 21:
        raise ValueError("scalefac_scale: %s" % scaled)
    say("scalefac_scale 1: each scale factor step is 2^-1 instead of 2^-1/2")
    steps = pretab(lines)
    table = [whole_steps(s) for s in steps[0]]
    if [whole_steps(s) for s in steps[1]] != [2 * t for t in table]:
        raise ValueError("pretab with scalefac_scale 1")
    say("pretab (steps of the scale factor) by band: %s" % table)
    groups = scfsi_groups(lines, 15, 74)
    say("scfsi: %s" % groups)
    short, _ = positions(rate, "short")
    gains = subblock_gain(short)
    for (win, g), s in gains.items():
        expect = [4 * g if i % 3 == win else 0 for i in range(len(short))]
        if any(abs(a - b) > 1e-2 for a, b in zip(s, expect)):
            raise ValueError("subblock gain %d window %d: %s" % (g, win, s))
    say("subblock_gain g lowers its window by 2^-2g")
    return report, table, groups


def lsf_scale_factors(workers=8):
    """LSF scale factors at 22.05 kHz for every value, block and channel kind; the same at
    16 and 8 kHz for every seventh value."""
    import multiprocessing
    jobs = []
    for config in ("long", "short", "mixed"):
        for intensity in (False, True):
            for start in range(0, 512, 32):
                jobs.append((22050, config, intensity, list(range(start, start + 32))))
    for rate in (16000, 8000):
        for intensity in (False, True):
            jobs.append((rate, "long", intensity, list(range(0, 512, 7))))
            jobs.append((rate, "short", intensity, list(range(3, 512, 7))))
    multiprocessing.set_start_method("fork", force=True)
    with multiprocessing.Pool(workers) as pool:
        results = pool.map(lsf_measure, jobs)
    found = {}
    disputed = []
    for (rate, config, intensity, _), (part, dis) in zip(jobs, results):
        disputed += dis
        for c, value in part.items():
            key = (config, intensity, c)
            if rate == 22050:
                found[key] = value
    for (rate, config, intensity, _), (part, _) in zip(jobs, results):
        if rate != 22050:
            for c, (bits, base) in part.items():
                ref = found[(config, intensity, c)]
                if config == "long" and (bits[:21] != ref[0] or bool(any(base)) !=
                                         bool(any(ref[1]))):
                    raise ValueError("%d Hz: %s %d differs" % (rate, config, c))
                if config == "short" and bits != ref[0]:
                    raise ValueError("%d Hz: %s %d differs" % (rate, config, c))
    return found, disputed


def rle(bits):
    """Up to four (count, bits) runs, packed 16 bits each (count low), first run lowest."""
    out = []
    for n in bits:
        if out and out[-1][1] == n:
            out[-1][0] += 1
        else:
            out.append([1, n])
    if len(out) > 4:
        raise ValueError("more than four runs: %s" % bits)
    packed = 0
    for i, (count, n) in enumerate(out):
        packed |= (count | n << 8) << (16 * i)
    return packed


def main():
    gain_law()
    requantization_law()
    for rate in ORDER:
        EDGES[rate] = [0] + long_edges(rate)
        WIDTHS[rate] = short_widths(rate)
        say("%d Hz: long band ends %s; short band widths %s" % (rate, EDGES[rate][1:],
                                                               WIDTHS[rate]))
    regions = {}
    for rate in ORDER:
        regions[rate] = []
        for block_type, mixed in ((1, 0), (3, 0), (2, 0), (2, 1)):
            if not mixed_measurable(rate) and mixed:
                say("%d Hz: the decoders disagree on mixed blocks' lines; not measured" % rate)
                regions[rate].append(0)
                continue
            found = switched_region(rate, block_type, mixed)
            if found["mp3float"] != found["mp3_at"]:
                say("disputed: %d Hz block type %d%s: region 0 ends at line %d (ffmpeg) or %d "
                    "(AudioToolbox)" % (rate, block_type, " mixed" if mixed else "",
                                        found["mp3float"], found["mp3_at"]))
            regions[rate].append(found["mp3float"])
        say("%d Hz: region 0 of start, stop, short and mixed blocks ends at line %s"
            % (rate, regions[rate]))
    report, table, groups = mpeg1_scale_factors()
    found, disputed = lsf_scale_factors()
    for rate, config, intensity, c, ff, at in disputed:
        say("disputed: %d Hz %s%s scalefac_compress %d: zero scale factors give steps %s "
            "(ffmpeg) and %s (AudioToolbox)" % (rate, config, " intensity" if intensity else "",
                                                c, ff, at))
    write(report, table, groups, found, regions)


def mixed_measurable(rate):
    """Whether both decoders put a mixed block's lines where the model with that rate's band
    widths does (the short part from line 36 on)."""
    import measure_synthesis
    data = measure_synthesis.lines(2, 1, which=list(range(0, 120, 3)), rate=rate)
    a = amp(measure_synthesis.GAIN)
    for k in range(0, 120, 3):
        spectrum = [0.0] * 576
        spectrum[k] = a
        try:
            predicted = MODEL.granule(spectrum, 2, True, WIDTHS[rate])
        except KeyError:
            return False
        for d in DECODERS:
            if max(abs(u - v) for u, v in zip(predicted, data[d][k])) > 2 * LSB:
                return False
    return True


def write(report, table, groups, found, regions):
    out = ["//! MP3's scale factor bands and scale factor layouts, measured from two black-box",
           "//! decoders by `measure_scale.py`, which wrote this file",
           "//! (`docs/observations/mp3-scale.md`). Sample rates go 44.1, 48, 32, 22.05, 24, 16,",
           "//! 11.025, 12 and 8 kHz.", ""]
    rows = ["    [%s]," % ", ".join(str(e) for e in EDGES[r]) for r in ORDER]
    out.append("/// Long blocks' band edges by sample rate: band b is lines EDGES[b] to EDGES[b + 1]."
               "\n#[rustfmt::skip]\npub(crate) static LONG_EDGES: [[u16; 23]; 9] = [\n%s\n];\n"
               % "\n".join(rows))
    rows = ["    [%s]," % ", ".join(str(n) for n in regions[r]) for r in ORDER]
    out.append("/// Where region 0 ends in granules with window switching, by sample rate: start and "
               "stop\n/// blocks, short blocks, mixed blocks (0: not decoded, the decoders "
               "disagree).\n#[rustfmt::skip]\npub(crate) static SWITCHED_REGION0: [[u16; 4]; 9] "
               "= [\n%s\n];\n" % "\n".join(rows))
    rows = ["    [%s]," % ", ".join(str(w) for w in WIDTHS[r]) for r in ORDER]
    out.append("/// Short blocks' band widths by sample rate, in each window.\n#[rustfmt::skip]\n"
               "pub(crate) static SHORT_WIDTHS: [[u8; 13]; 9] = [\n%s\n];\n" % "\n".join(rows))
    slen = report["long"][1]
    out.append("/// MPEG-1's two scale factor lengths by `scalefac_compress`.\n"
               "pub(crate) static SLEN: [(u8, u8); 16] = [%s];\n"
               % ", ".join("(%d, %d)" % slen[c] for c in range(16)))
    for config in ("long", "short", "mixed"):
        which = report[config][0]
        out.append("/// Which of the two lengths each MPEG-1 %s block scale factor takes, in "
                   "stream order.\n#[rustfmt::skip]\npub(crate) static MPEG1_%s: [u8; %d] = [%s];\n"
                   % (config, config.upper(), len(which), ", ".join(map(str, which))))
    out.append("/// What `preflag` adds to each long band's scale factor.\n#[rustfmt::skip]\n"
               "pub(crate) static PRETAB: [u8; 21] = [%s];\n" % ", ".join(map(str, table)))
    bounds = [g[1][0] for g in groups] + [groups[-1][1][-1] + 1]
    out.append("/// The long bands each `scfsi` bit covers: bit i covers SCFSI_BANDS[i] to "
               "SCFSI_BANDS[i + 1].\npub(crate) static SCFSI_BANDS: [usize; 5] = [%s];\n"
               % ", ".join(map(str, bounds)))
    files = {False: ["//! MPEG-2 and 2.5's scale factor lengths, measured from two black-box decoders",
                     "//! by `measure_scale.py`, which wrote this file "
                     "(`docs/observations/mp3-scale.md`).", ""],
             True: ["//! MPEG-2 and 2.5's scale factor lengths in a right channel with intensity "
                    "stereo,", "//! measured from two black-box decoders by `measure_scale.py`, "
                    "which wrote this file", "//! (`docs/observations/mp3-scale.md`).", ""]}
    names = []
    for config in ("long", "short", "mixed"):
        for intensity in (False, True):
            name = "LSF_%s%s" % (config.upper(), "_INTENSITY" if intensity else "")
            names.append(name)
            packed = [rle(found[(config, intensity, c)][0]) for c in range(512)]
            rows = ["    " + ", ".join("0x%016x" % v for v in packed[i:i + 6]) + ","
                    for i in range(0, 512, 6)]
            mask = [0] * 8
            for c in range(512):
                if any(found[(config, intensity, c)][1]):
                    mask[c // 64] |= 1 << (c % 64)
            lsf = files[intensity]
            lsf.append("/// LSF %s blocks%s: each `scalefac_compress` value's scale factor bits, "
                       "as up to four\n/// runs of (count, bits), 16 bits each (count in the low "
                       "byte), first run lowest.\n#[rustfmt::skip]\n"
                       "pub(crate) static %s: [u64; 512] = [\n%s\n];\n"
                       % (config, " (a right channel with intensity stereo)" if intensity else "",
                          name, "\n".join(rows)))
            lsf.append("/// The values of %s whose zero scale factors still take `PRETAB`.\n"
                       "pub(crate) static %s_PREFLAG: [u64; 8] = [%s];\n"
                       % (name, name, ", ".join("0x%016x" % m for m in mask)))
    with open(os.path.join(HERE, "scale.rs"), "w") as f:
        f.write("\n".join(out))
    for intensity, name in ((False, "lsf.rs"), (True, "lsf_intensity.rs")):
        with open(os.path.join(HERE, name), "w") as f:
            f.write("\n".join(files[intensity]))



def switched_region(rate, block_type, mixed):
    """Where region 0 ends in a granule with window switching, which has no region counts: with
    region 0 coded by table 1 and region 1 by table 0 (zeros), the line after the last value."""
    widths = WIDTHS[rate]
    bits = encode_lines([1, 0] * 288, 1)
    probe = Granule(bits, big_values=288, tables=(1, 0), block_type=block_type, mixed=mixed,
                    global_gain=EDGE_GAIN)
    out = run([probe], rate, block_type, mixed)[0]
    found = {}
    a = amp(EDGE_GAIN)
    for d in DECODERS:
        fit = [0.0] * 2304
        best = None
        for k in range(0, 578, 2):
            if k:
                r = response(k - 2, block_type, mixed == 1, widths)
                fit = [f + a * v for f, v in zip(fit, r)]
            error = max(abs(u - v) for u, v in zip(fit, out[d]))
            if best is None or error < best[0]:
                best = (error, k)
        if best[0] > (2e-6 if d == "mp3float" else 2 * LSB):
            raise ValueError("%d Hz block type %d: no region end fits (%.2e)"
                             % (rate, block_type, best[0]))
        found[d] = best[1]
    return found


if __name__ == "__main__":
    main()
