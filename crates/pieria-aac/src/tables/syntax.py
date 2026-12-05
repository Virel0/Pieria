"""Confirms the syntax and the measured tables together: makes ADTS files with both encoders
(ffmpeg's `aac` and Apple's `aac_at`) from tones, noise, chirps and clicks, at every rate both
decoders take, in mono, stereo and 5.1, at three bit rates, and reads every frame with the
layout docs/observations/aac-syntax.md records and the code books and bands in books.rs and
bands.rs. Each frame must end, after its end element, within the byte its length gives.

    python3 syntax.py

Prints the frames read and how often each part of the syntax was seen, by encoder. Standard
library only; it takes a few minutes.
"""

import collections
import itertools
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
RATES = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000]
SOURCES = {
    "sine": "sine=f=440:r={r}",
    "noise": "anoisesrc=r={r}:a=0.3:c=white:seed=7",
    "chirp": "aevalsrc=0.5*sin(2*PI*(100+4000*t)*t):s={r}",
    "click": "aevalsrc=if(lt(mod(t\\,0.25)\\,0.004)\\,0.9*sin(2*PI*3000*t)\\,"
             "0.01*sin(2*PI*200*t)):s={r}",
}


def rust_books():
    text = open(os.path.join(HERE, "books.rs")).read()
    out = {}
    for name, body in re.findall(r"static (\w+): \[[^=]*= \[(.*?)\];", text, re.S):
        key = "sf" if name == "SCALE_FACTORS" else int(name.split("_")[1])
        entries = {}
        for code, values in re.findall(r"\(0b([01]+), \d+, (\[[^\]]*\]|-?\d+)\)", body):
            entries[code] = [int(v) for v in re.findall(r"-?\d+", values)]
        out[key] = entries
    return out


def rust_bands():
    text = open(os.path.join(HERE, "bands.rs")).read()
    arrays = {n: [int(v) for v in re.findall(r"\d+", b)]
              for n, b in re.findall(r"static (\w+_\d+): \[u16; \d+\] = \[(.*?)\];", text, re.S)}
    out = {}
    for name in ("LONG", "SHORT"):
        body = re.search(r"static %s: \[Option.*?= \[(.*?)\];" % name, text, re.S).group(1)
        refs = re.findall(r"Some\(&(\w+)\)|None", body)
        out[name] = [arrays[r] if r else None for r in refs]
    return out


BOOKS = rust_books()
BANDS = rust_bands()
INDEX = {r: i for i, r in enumerate(RATES)}


class Reader:
    def __init__(self, data):
        self.d, self.p, self.n = data, 0, len(data) * 8

    def get(self, n):
        v = 0
        for _ in range(n):
            if self.p >= self.n:
                raise EOFError
            v = (v << 1) | (self.d[self.p >> 3] >> (7 - (self.p & 7))) & 1
            self.p += 1
        return v

    def huff(self, key):
        book, code = BOOKS[key], ""
        while code not in book:
            code += str(self.get(1))
            if len(code) > 20:
                raise ValueError("no codeword")
        return book[code]


def ics_info(r, rate, seen):
    r.get(1)
    seq, shape = r.get(2), r.get(1)
    if seq == 2:
        max_sfb, grouping = r.get(4), r.get(7)
        groups = [1]
        for i in range(7):
            if grouping >> (6 - i) & 1:
                groups[-1] += 1
            else:
                groups.append(1)
        bands = BANDS["SHORT"][INDEX[rate]]
    else:
        max_sfb, groups = r.get(6), [1]
        if r.get(1):
            raise ValueError("predictor data")
        bands = BANDS["LONG"][INDEX[rate]]
    if max_sfb > len(bands) - 1:
        raise ValueError("max_sfb past the bands")
    seen["window sequence %d" % seq] += 1
    return {"short": seq == 2, "max_sfb": max_sfb, "groups": groups, "bands": bands}


def sections(r, info, seen):
    bits, esc = (3, 7) if info["short"] else (5, 31)
    out = []
    for _ in info["groups"]:
        row = []
        while len(row) < info["max_sfb"]:
            book, n = r.get(4), 0
            while True:
                x = r.get(bits)
                n += x
                if x != esc:
                    break
            if book == 12 or n == 0 or len(row) + n > info["max_sfb"]:
                raise ValueError("section")
            row += [book] * n
            seen["book %d" % book] += 1
        out.append(row)
    return out


def scale_factors(r, books_by_group, seen):
    first_noise = True
    for row in books_by_group:
        for book in row:
            if book == 13 and first_noise:
                r.get(9)
                first_noise = False
            elif book:
                r.huff("sf")
            if book in (13, 14, 15):
                seen["noise band" if book == 13 else "intensity band"] += 1


def tools(r, info, seen):
    if r.get(1):
        if info["short"]:
            raise ValueError("pulses in short windows")
        n = r.get(2) + 1
        r.get(6 + 9 * n)
        seen["pulse data"] += 1
    if r.get(1):
        seen["tns data"] += 1
        for _ in range(8 if info["short"] else 1):
            n = r.get(1 if info["short"] else 2)
            res = r.get(1) if n else 0
            for _ in range(n):
                r.get(4 if info["short"] else 6)
                order = r.get(3 if info["short"] else 5)
                if order:
                    r.get(1)
                    r.get((res + 3 - r.get(1)) * order)
    if r.get(1):
        raise ValueError("gain control data")


def spectral(r, info, books_by_group, seen):
    edges = info["bands"]
    for size, row in zip(info["groups"], books_by_group):
        for band, book in enumerate(row):
            if book in (0, 13, 14, 15):
                continue
            dim = 4 if book <= 4 else 2
            for _ in range((edges[band + 1] - edges[band]) * size // dim):
                values = r.huff(book)
                if book in (3, 4, 7, 8, 9, 10, 11):
                    r.get(sum(1 for v in values if v))
                for v in values:
                    if book == 11 and v == 16:
                        n = 0
                        while r.get(1):
                            n += 1
                        if n > 8:
                            raise ValueError("escape")
                        r.get(n + 4)
                        seen["escape"] += 1


def channel(r, rate, seen, info=None):
    r.get(8)
    info = info or ics_info(r, rate, seen)
    books_by_group = sections(r, info, seen)
    scale_factors(r, books_by_group, seen)
    tools(r, info, seen)
    spectral(r, info, books_by_group, seen)


def raw_data_block(r, rate, seen):
    while True:
        element = r.get(3)
        if element == 7:
            return
        tag = r.get(4)
        seen["element %d" % element] += 1
        if element in (0, 3):
            channel(r, rate, seen)
        elif element == 1:
            info = None
            if r.get(1):
                info = ics_info(r, rate, seen)
                mask = r.get(2)
                seen["M/S mask %d" % mask] += 1
                if mask == 1:
                    r.get(len(info["groups"]) * info["max_sfb"])
                elif mask == 3:
                    raise ValueError("M/S mask 3")
            channel(r, rate, seen, info)
            channel(r, rate, seen, info)
        elif element == 6:
            n = tag + (r.get(8) - 1 if tag == 15 else 0)
            r.get(8 * n)
        else:
            raise ValueError("element %d" % element)


def frames(data):
    i = 0
    while i + 7 <= len(data):
        rate = RATES[(data[i + 2] >> 2) & 15]
        size = (data[i + 3] & 3) << 11 | data[i + 4] << 3 | data[i + 5] >> 5
        yield rate, data[i + (7 if data[i + 1] & 1 else 9): i + size]
        i += size


def encode(tmp, source, rate, layout, encoder, rate_bits):
    path = os.path.join(tmp, "x.aac")
    p = subprocess.run(
        [FFMPEG, "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i",
         SOURCES[source].format(r=rate), "-t", "0.6", "-af", "aformat=channel_layouts=" + layout,
         "-c:a", encoder, "-b:a", rate_bits, path], capture_output=True)
    return open(path, "rb").read() if p.returncode == 0 else None


def read_file(data, seen):
    for frame_rate, payload in frames(data):
        r = Reader(payload)
        try:
            raw_data_block(r, frame_rate, seen)
            if r.n - r.p >= 8:
                raise ValueError("bytes left")
            seen["frames read"] += 1
        except (ValueError, EOFError) as e:
            seen["frames failed: %s" % e] += 1


def crafted():
    """Parts no encoder wrote, built into frames both decoders must decode as built: data
    stream elements, and the order of lines in a group of short windows."""
    import probe
    one = {tuple(v): c for c, v in BOOKS[1].items()}

    def sce(before, after):
        x = probe.Bits()
        before(x)
        x.put(0, 3).put(0, 4)
        probe.ics_long(x, 180, 1)
        probe.section(x, 1, 1)
        x.raw("0").raw("000").raw(one[(1, 0, 0, 0)])
        after(x)
        x.put(7, 3)
        return x.bytes()

    def dse(count, align):
        def write(x):
            x.put(4, 3).put(0, 4).put(align, 1)
            x.put(min(count, 255), 8)
            if count >= 255:
                x.put(count - 255, 8)
            if align:
                x.put(0, -len(x) % 8)
            for i in range(count):
                x.put(i * 37 & 255, 8)
        return write

    def none(x):
        pass

    frames = [sce(none, none)] + [sce(dse(n, a), none) for n in (0, 3, 300) for a in (0, 1)]
    frames += [sce(none, dse(300, 1))]
    for d in probe.DECODERS:
        values = [probe.lines(y, [0])[0] if y else None for y in probe.mono(frames, d)]
        if any(v is None or abs(v - values[0]) > 1e-6 for v in values):
            raise SystemExit("data stream elements: %s gave %s" % (d, values))
    print("data stream elements: %d frames decode as without them in both" % (len(frames) - 1))
    # Four grouped windows over two bands, a different codeword in each place.
    cws = [(1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1), (1, 1, 0, 0), (0, 1, 1, 0),
           (1, 0, 0, 1), (-1, 0, 0, 0)]
    x = probe.Bits()
    x.put(0, 3).put(0, 4)
    probe.ics_short(x, 168, 2, 0b1110000)
    for g in range(5):
        probe.section(x, 1 if g == 0 else 0, 2, True)
    x.raw("00").raw("000").raw("".join(one[c] for c in cws)).put(7, 3)
    want = [[cws[w][k] if k < 4 else cws[4 + w][k - 4] for k in range(8)] for w in range(4)]
    for d in probe.DECODERS:
        y = probe.mono([x.bytes()], d)[0]
        got = [[round(v) for v in probe.quantized(probe.lines(y, range(8), 256, 448 + 128 * w),
                                                  168, True)] for w in range(4)]
        if got != want:
            raise SystemExit("grouped windows: %s gave %s" % (d, got))
    print("grouped windows: band 0 of each window, then band 1 of each, in both")


def main():
    crafted()
    counts = {}
    cases = list(itertools.product(SOURCES, RATES, ("mono", "stereo", "5.1"), ("32k", "96k", "256k")))
    with tempfile.TemporaryDirectory() as tmp:
        for encoder in ("aac", "aac_at"):
            seen = collections.Counter()
            for source, rate, layout, rate_bits in cases:
                data = encode(tmp, source, rate, layout, encoder, rate_bits)
                if data is None:
                    seen["files refused"] += 1
                    continue
                seen["files"] += 1
                read_file(data, seen)
            counts[encoder] = seen
    for encoder, seen in counts.items():
        print(encoder)
        for key, value in sorted(seen.items()):
            print("  %s: %d" % (key, value))
    if any(k.startswith("frames failed") for seen in counts.values() for k in seen):
        sys.exit(1)


if __name__ == "__main__":
    main()
