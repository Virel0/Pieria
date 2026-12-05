"""Measures the two code books ETSI TS 102 114 leaves out (D.10) from ffmpeg's DTS decoder, run
as a black box, and writes them as adpcm.rs and high_frequency.rs beside this script.

    python3 measure.py

docs/observations/dts-tables.md says why and how. In short: crafted core frames select one code
book entry per channel at a time, in known surroundings; ffmpeg decodes them to f32le; the
subband samples are solved back out of the PCM by least squares through the synthesis filter
bank of C.3.6 (D.8's coefficients as printed); and the entries follow from those samples. Every
entry is measured twice, in different surroundings, and must come out within a small distance
of the integer it rounds to, the same integer both times. Standard library only; it reads the
crate's printed tables (D.1.2, D.2.1, D.8) from its sources.
"""

import array
import math
import os
import random
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.dirname(HERE)
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")

# How far a measured entry may sit from its integer: a code book entry is an integer (D.10).
ADPCM_TOLERANCE = 0.25
VQ_TOLERANCE = 0.01
# ffmpeg clips subband samples to 24 bits; measurements whose samples come near that are
# dropped.
CLIP = 7e6


def printed(path, name, pattern):
    text = open(os.path.join(SRC, path)).read()
    body = text.split(name, 1)[1].split("= [", 1)[1].split("];", 1)[0]
    return [float(x) for x in re.findall(pattern, body)]


RMS_7 = printed("tables.rs", "RMS_7:", r"\d+")
STEP = printed("tables.rs", "STEP:", r"\d+")
HALF = printed("filter/coefficients.rs", "NON_PERFECT:", r"-?\d\.\d+e-?\d+")
assert len(RMS_7) == 125 and len(STEP) == 27 and len(HALF) == 256
# D.8 prints the first half; coefficient 511 - i is the negative of i.
TAPS = HALF + [-HALF[511 - i] for i in range(256, 512)]


def response(band):
    """The PCM of a unit sample in `band` at slot 0: 17 slots, as ffmpeg scales its output
    (2^-15.5, docs/observations/dts-decoding.md)."""
    x_hist = [0.0] * 512
    z = [0.0] * 64
    out = []
    for slot in range(17):
        a = [0.0] * 16
        b = [0.0] * 16
        if slot == 0:
            # One sample in `band`: x[2i] + x[2i+1] and x[2i] + x[2i-1] as C.3.6 sums them.
            for k in range(16):
                i = band // 2
                a[k] = math.cos((2 * i + 1) * (2 * k + 1) * math.pi / 64)
                i_b = band // 2 + (band % 2)
                if i_b < 16:
                    b[k] = math.cos(i_b * (2 * k + 1) * math.pi / 32)
        for k in range(16):
            x_hist[k] = 0.25 / (2 * math.cos((2 * k + 1) * math.pi / 128)) * (a[k] + b[k])
            x_hist[31 - k] = -0.25 / (2 * math.sin((2 * k + 1) * math.pi / 128)) * (a[k] - b[k])
        for i in range(32):
            k = 31 - i
            for j in range(0, 512, 64):
                z[i] += TAPS[i + j] * (x_hist[i + j] - x_hist[j + k])
                z[32 + i] += TAPS[32 + i + j] * (-x_hist[i + j] - x_hist[j + k])
        out.extend(z[:32])
        x_hist[32:] = x_hist[:480]
        z = z[32:] + [0.0] * 32
    scale = 1 / (32768 * math.sqrt(2))
    return [v * scale for v in out]


class Writer:
    def __init__(self):
        self.bits = []

    def put(self, value, n):
        self.bits.extend((value >> i) & 1 for i in range(n - 1, -1, -1))

    def signed(self, value, n):
        self.put(value & ((1 << n) - 1), n)

    def bytes(self):
        bits = self.bits + [0] * (-len(self.bits) % 8)
        return bytearray(int("".join(map(str, bits[i:i + 8])), 2) for i in range(0, len(bits), 8))


def frame(subframes, vq_start=32, subs=32):
    """One 3/2 core frame (five channels, no LFE, 48 kHz, FILTS 0, HFLAG 1). Each subframe is
    a dict: ssc, and by (channel, subband) pmode (its PVQ), abits, scale (7-bit index), samples
    (quantization indexes, plain words or block codes) and hfreq (a VQ index)."""
    w = Writer()
    blocks = sum(s["ssc"] for s in subframes) * 8
    for value, n in [(0x7FFE8001, 32), (1, 1), (31, 5), (0, 1), (blocks - 1, 7), (0, 14), (9, 6),
                     (13, 4), (15, 5), (0, 1), (0, 1), (0, 3), (0, 4), (0, 1), (0, 2), (1, 1),
                     (0, 1), (7, 4), (0, 5), (0, 1), (0, 1), (0, 4),
                     (len(subframes) - 1, 4), (4, 3)]:
        w.put(value, n)
    for value, n in [(subs - 2, 5), (vq_start - 1, 5), (0, 3), (0, 2), (6, 3), (6, 3)]:
        for _ in range(5):
            w.put(value, n)
    # SEL past every Huffman book: block codes and plain words, so no ADJ.
    for q in range(10):
        width = 1 if q == 0 else 2 if q <= 4 else 3
        for _ in range(5):
            w.put((1 << width) - 1, width)
    for sf in subframes:
        side(w, sf, vq_start, subs)
        for sub in range(sf["ssc"]):
            for ch in range(5):
                for n in range(vq_start):
                    samples(w, sf, ch, n, sub)
            if sub + 1 == sf["ssc"]:
                w.put(0xFFFF, 16)
    data = w.bytes()
    data += bytearray(max(96, len(data)) - len(data))
    data += bytearray(-len(data) % 4)
    word = int.from_bytes(data[4:8], "big") & ~(0x3FFF << 4) | (len(data) - 1) << 4
    data[4:8] = word.to_bytes(4, "big")
    return bytes(data)


def side(w, sf, vq_start, subs):
    """A subframe's side information (table 5-28) and its HFREQ indexes."""
    pmode, abits, scale = sf.get("pmode", {}), sf.get("abits", {}), sf.get("scale", {})
    w.put(sf["ssc"] - 1, 2)
    w.put(0, 3)
    every = [(ch, n) for ch in range(5) for n in range(subs)]
    coded = [(ch, n) for ch in range(5) for n in range(vq_start)]
    for key in every:
        w.put(int(key in pmode), 1)
    for key in every:
        if key in pmode:
            w.put(pmode[key], 12)
    for key in coded:
        w.put(abits.get(key, 0), 5)
    if sf["ssc"] > 1:
        for key in coded:
            if abits.get(key, 0):
                w.put(0, 1)  # TMODE 0 in book A4
    for ch, n in every:
        if n >= vq_start or abits.get((ch, n), 0):
            w.put(scale[(ch, n)], 7)
    for ch, n in every:
        if n >= vq_start:
            w.put(sf["hfreq"][(ch, n)], 10)


def samples(w, sf, ch, n, sub):
    """Subband n's eight samples of subsubframe `sub`, if it has bits."""
    a = sf.get("abits", {}).get((ch, n), 0)
    if not a:
        return
    q = sf["samples"][(ch, n)][8 * sub:8 * sub + 8]
    if a > 7:
        for x in q:
            w.signed(x, a - 3)
        return
    levels = [3, 5, 7, 9, 13, 17, 25][a - 1]
    for four in (q[:4], q[4:]):
        code = 0
        for x in reversed(four):
            code = code * levels + x + (levels - 1) // 2
        w.put(code, [7, 10, 12, 13, 15, 17, 19][a - 1])


def decode(frames):
    """ffmpeg's decode of `frames` and a silent frame after them, by coded channel (C, L, R,
    SL, SR; ffmpeg gives L, R, C, SL, SR)."""
    data = b"".join(frames) + frame([{"ssc": 1}] * 16)
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "probe.dts")
        open(path, "wb").write(data)
        command = [FFMPEG, "-hide_banner", "-loglevel", "error", "-f", "dts", "-i", path,
                   "-f", "f32le", "-"]
        out = subprocess.run(command, capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return [list(samples[j::5]) for j in (2, 0, 1, 3, 4)]


def solve(pcm, r, slots):
    """The samples of one subband at `slots` (sorted) that best give `pcm` through the filter
    bank whose unit response is `r`, all others zero: the normal equations, banded because a
    slot's response reaches 16 slots on, by Cholesky."""
    lag = [sum(r[k] * r[k + 32 * d] for k in range(len(r) - 32 * d)) for d in range(17)]
    n = len(slots)
    rhs = []
    for t in slots:
        seg = pcm[32 * t:32 * t + len(r)]
        rhs.append(sum(a * b for a, b in zip(seg, r)))
    # L, row i holding columns i-16 to i.
    low = [[0.0] * 17 for _ in range(n)]
    for i in range(n):
        for j in range(max(0, i - 16), i + 1):
            d = slots[i] - slots[j]
            s = lag[d] if d <= 16 else 0.0
            for k in range(max(0, i - 16), j):
                s -= low[i][k - i + 16] * low[j][k - j + 16]
            if i == j:
                low[i][16] = math.sqrt(s)
            else:
                low[i][j - i + 16] = s / low[j][16]
    y = [0.0] * n
    for i in range(n):
        s = rhs[i] - sum(low[i][k - i + 16] * y[k] for k in range(max(0, i - 16), i))
        y[i] = s / low[i][16]
    x = [0.0] * n
    for i in range(n - 1, -1, -1):
        s = y[i] - sum(low[k][i - k + 16] * x[k] for k in range(i + 1, min(n, i + 17)))
        x[i] = s / low[i][16]
    return dict(zip(slots, x))


def predictor(x, d, history):
    """The four coefficients, times 2^13, that best give samples `x` from residuals `d` and the
    four samples before, `history`, by C.3.3: x[m] = d[m] + sum c[n] x[m-n-1]."""
    full = list(history) + list(x)
    rows = [[full[4 + m - k - 1] for k in range(4)] for m in range(len(x))]
    rhs = [x[m] - d[m] for m in range(len(x))]
    a = [[sum(r[i] * r[j] for r in rows) for j in range(4)] for i in range(4)]
    b = [sum(r[i] * v for r, v in zip(rows, rhs)) for i in range(4)]
    # Gaussian elimination with partial pivoting on the 4x4 normal equations.
    for i in range(4):
        p = max(range(i, 4), key=lambda k: abs(a[k][i]))
        a[i], a[p], b[i], b[p] = a[p], a[i], b[p], b[i]
        for k in range(i + 1, 4):
            f = a[k][i] / a[i][i]
            a[k] = [u - f * v for u, v in zip(a[k], a[i])]
            b[k] -= f * b[i]
    c = [0.0] * 4
    for i in range(3, -1, -1):
        c[i] = (b[i] - sum(a[i][k] * c[k] for k in range(i + 1, 4))) / a[i][i]
    return [v * 8192 for v in c]


def unit(abits, scale):
    """The value of quantization index 1 at `abits` and 7-bit scale factor index `scale`, in
    the units the filter bank takes (D.2.1 times D.1.2)."""
    return STEP[abits] / (1 << 22) * RMS_7[scale]


def adpcm_impulses(band=2, abits=16, scale=100, q=1000):
    """First pass: in every other subframe of one subsubframe, each channel's `band` predicts
    with one entry from a single residual sample after silence, so its eight samples are the
    entry's impulse response."""
    out = {}
    r = response(band)
    per = 40
    entries = list(range(4096))
    frames, plan = [], []
    for f in range(0, 4096, per):
        subframes = []
        for s in range(16):
            sf = {"ssc": 1, "pmode": {}, "abits": {}, "scale": {}, "samples": {}}
            if s % 2:
                for ch in range(5):
                    k = entries[min(4095, f + (s // 2) * 5 + ch)]
                    key = (ch, band)
                    sf["pmode"][key], sf["abits"][key], sf["scale"][key] = k, abits, scale
                    sf["samples"][key] = [q] + [0] * 7
                    plan.append((len(frames) * 128 + 8 * s, ch, k))
            subframes.append(sf)
        frames.append(frame(subframes))
    pcm = decode(frames)
    slots = sorted({t + m for t, _, _ in plan for m in range(8)})
    x = [solve(pcm[ch], r, slots) for ch in range(5)]
    d = q * unit(abits, scale)
    for t, ch, k in plan:
        samples = [x[ch][t + m] / d for m in range(8)]
        out.setdefault(k, []).append(predictor(samples, [1] + [0] * 7, [0] * 4))
    return out


def adpcm_chained(seed, band=27, abits=20):
    """Second pass: every subframe of one subsubframe predicts, each channel's `band` with an
    entry in a shuffled order, from random residuals and the samples before it."""
    rng = random.Random(seed)
    order = list(range(4096))
    rng.shuffle(order)
    order += order[:(-len(order)) % 80]
    r = response(band)
    frames, plan = [], []
    for f in range(0, len(order), 80):
        subframes = []
        for s in range(16):
            sf = {"ssc": 1, "pmode": {}, "abits": {}, "scale": {}, "samples": {}}
            for ch in range(5):
                k = order[f + s * 5 + ch]
                key = (ch, band)
                scale = rng.randrange(80, 91)
                q = [rng.choice((-1, 1)) * rng.randrange(10000, 20001) for _ in range(8)]
                sf["pmode"][key], sf["abits"][key], sf["scale"][key] = k, abits, scale
                sf["samples"][key] = q
                plan.append((len(frames) * 128 + 8 * s, ch, k, [v * unit(abits, scale) for v in q]))
            subframes.append(sf)
        frames.append(frame(subframes))
    pcm = decode(frames)
    slots = list(range(len(frames) * 128))
    x = [solve(pcm[ch], r, slots) for ch in range(5)]
    out = {}
    for t, ch, k, d in plan:
        samples = [x[ch][t + m] for m in range(8)]
        history = [x[ch][t - 4 + m] if t - 4 + m >= 0 else 0.0 for m in range(4)]
        if max(abs(v) for v in samples + history) > CLIP:
            continue
        norm = max(abs(v) for v in d)
        out.setdefault(k, []).append(predictor([v / norm for v in samples],
                                               [v / norm for v in d],
                                               [v / norm for v in history]))
    return out


def vq_pass(order, vq_start, scales, seed):
    """Four subframes of four subsubframes a frame; each channel's subband `vq_start` is the
    only one coded, by vector quantization, with the next index of `order`."""
    rng = random.Random(seed)
    order = order + order[:(-len(order)) % 20]
    band = vq_start
    r = response(band)
    frames, plan = [], []
    for f in range(0, len(order), 20):
        subframes = []
        for s in range(4):
            sf = {"ssc": 4, "scale": {}, "hfreq": {}}
            for ch in range(5):
                k = order[f + s * 5 + ch]
                sf["scale"][(ch, band)] = rng.randrange(*scales)
                sf["hfreq"][(ch, band)] = k
                plan.append((len(frames) * 128 + 32 * s, ch, k, sf["scale"][(ch, band)]))
            subframes.append(sf)
        frames.append(frame(subframes, vq_start=vq_start, subs=vq_start + 1))
    pcm = decode(frames)
    slots = list(range(len(frames) * 128))
    x = [solve(pcm[ch], r, slots) for ch in range(5)]
    out = {}
    for t, ch, k, scale in plan:
        # D.10.2: elements are 8-bit integers divided by 2^4, scaled by the scale factor.
        out.setdefault(k, []).append([x[ch][t + m] / RMS_7[scale] * 16 for m in range(32)])
    return out


def settle(passes, size, tolerance, what):
    """Each entry's integers: every measurement of it within `tolerance` of the same ones, in
    both passes."""
    table, worst = [], 0.0
    for k in range(size):
        first = passes[0].get(k, [])
        rest = [m for p in passes[1:] for m in p.get(k, [])]
        if not first or not rest:
            sys.exit(f"{what} entry {k} wasn't measured in every pass")
        values = [round(v) for v in first[0]]
        for m in first + rest:
            for v, want in zip(m, values):
                worst = max(worst, abs(v - want))
                if abs(v - want) > tolerance:
                    sys.exit(f"{what} entry {k}: {m} isn't {values}")
        table.append(values)
    count = sum(len(p.get(k, [])) for p in passes for k in range(size))
    print(f"{what}: {size} entries, {count} measurements, farthest {worst:.4f} from its integer",
          file=sys.stderr)
    return table


def write(name, header, rows, per_line, kind, count, width):
    lines = []
    for i in range(0, len(rows), per_line):
        lines.append("    " + " ".join("[" + ", ".join(str(v) for v in row) + "],"
                                       for row in rows[i:i + per_line]))
    text = header + f"#[rustfmt::skip]\npub(crate) static {name}: [[{kind}; {width}]; {count}] = [\n"
    text += "\n".join(lines) + "\n];\n"
    return text


def adpcm_quiet(entries):
    """Entries the chained pass couldn't settle: the chained pass again on them alone, at
    quantizer 12 with small residuals, in subband 13."""
    rng = random.Random(99)
    band, abits = 13, 12
    r = response(band)
    order = [entries[i % len(entries)] for i in range(80)]
    frames, plan = [], []
    subframes = []
    for s in range(16):
        sf = {"ssc": 1, "pmode": {}, "abits": {}, "scale": {}, "samples": {}}
        for ch in range(5):
            k = order[s * 5 + ch]
            key = (ch, band)
            scale = rng.randrange(70, 80)
            q = [rng.choice((-1, 1)) * rng.randrange(100, 256) for _ in range(8)]
            sf["pmode"][key], sf["abits"][key], sf["scale"][key] = k, abits, scale
            sf["samples"][key] = q
            plan.append((8 * s, ch, k, [v * unit(abits, scale) for v in q]))
        subframes.append(sf)
    frames.append(frame(subframes))
    pcm = decode(frames)
    x = [solve(pcm[ch], r, list(range(128))) for ch in range(5)]
    out = {}
    for t, ch, k, d in plan:
        samples = [x[ch][t + m] for m in range(8)]
        history = [x[ch][t - 4 + m] if t - 4 + m >= 0 else 0.0 for m in range(4)]
        if max(abs(v) for v in samples + history) > CLIP:
            continue
        norm = max(abs(v) for v in d)
        out.setdefault(k, []).append(predictor([v / norm for v in samples],
                                               [v / norm for v in d],
                                               [v / norm for v in history]))
    return out


def main():
    first = adpcm_impulses()
    seconds, seed = [], 1
    while seed <= 8:
        seconds.append(adpcm_chained(seed))
        seed += 1
        if all(any(k in p for p in seconds) for k in range(4096)):
            break
    # Entries whose chained samples always came near the clip: again, quieter.
    missing = [k for k in range(4096) if not any(k in p for p in seconds)]
    if missing:
        seconds.append(adpcm_quiet(missing))
    adpcm = settle([first] + seconds, 4096, ADPCM_TOLERANCE, "ADPCM")
    vq_first = vq_pass(list(range(1024)), 31, (100, 101), 1)
    order = list(range(1024))
    random.Random(2).shuffle(order)
    vq_second = vq_pass(order, 11, (80, 96), 3)
    vq = settle([vq_first, vq_second], 1024, VQ_TOLERANCE, "VQ")
    header = ("//! ETSI TS 102 114's D.10.1, which the specification leaves out: the ADPCM code\n"
              "//! book, 4096 vectors of four prediction coefficients times 2^13, by `PVQ`.\n"
              "//! Measured from ffmpeg's decoder by `measure.py`, which wrote this file\n"
              "//! (`docs/observations/dts-tables.md`).\n\n"
              "/// The prediction coefficients of each `PVQ` index, times 2^13: 16 vectors a line.\n")
    open(os.path.join(HERE, "adpcm.rs"), "w").write(
        write("ADPCM", header, adpcm, 16, "i16", 4096, 4))
    header = ("//! ETSI TS 102 114's D.10.2, which the specification leaves out: the code book\n"
              "//! of high-frequency subbands, 1024 vectors of 32 samples times 2^4, by `HFREQ`.\n"
              "//! Measured from ffmpeg's decoder by `measure.py`, which wrote this file\n"
              "//! (`docs/observations/dts-tables.md`).\n\n"
              "/// The 32 samples of each `HFREQ` index, times 2^4: 4 vectors a line.\n")
    open(os.path.join(HERE, "high_frequency.rs"), "w").write(
        write("HIGH_FREQUENCY", header, vq, 4, "i8", 1024, 32))


main()
