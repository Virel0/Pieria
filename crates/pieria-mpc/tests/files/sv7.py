"""Writes Musepack files of stream version 7, which the makers' package has no encoder for:

    python3 sv7.py DIR

Their sound isn't encoded from any: each band of each frame gets sine waves and noise in every
quantizer the format has, by codes from the tables in `src/tables/sv7.rs`, turned round.
"""
import math
import random
import re
import struct
import sys
from pathlib import Path

TABLES = Path(__file__).parents[2] / "src/tables/sv7.rs"
MIDDLE = [0, 1, 2, 3, 4, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767]
FRAME = 1152


def codebooks():
    """Each book's codewords by value, as strings of bits."""
    books = {}
    for name, body in re.findall(r"static (\w+): \[Row; \d+\] = \[(.*?)\];", TABLES.read_text(), re.S):
        rows = re.findall(r"\((0x[0-9a-f]+), (\d+), (-?\d+)\)", body)
        books[name] = {int(v): f"{int(low, 16):016b}"[:int(n)] for low, n, v in rows}
    return books


BOOKS = codebooks()


def bits(value, count):
    return f"{value:0{count}b}" if count else ""


def quantizer_bits(value, below):
    if below is None:
        return bits(value, 4)
    step = value - below
    # A step of 4 says the quantizer is written whole, which fits only up to 15 and no noise.
    if step != 4 and step in BOOKS["HEADER"]:
        return BOOKS["HEADER"][step]
    return BOOKS["HEADER"][4] + bits(value, 4)


def scale_bits(value, before):
    step = value - before
    if step != 8 and step in BOOKS["SCALE"]:
        return BOOKS["SCALE"][step]
    return BOOKS["SCALE"][8] + bits(value, 6)


def sample_bits(samples, quantizer, table):
    if quantizer > 7:
        return "".join(bits(s + MIDDLE[quantizer], quantizer - 1) for s in samples)
    book = BOOKS[f"Q{quantizer}_{'AB'[table]}"]
    together, steps = {1: (3, 3), 2: (2, 5)}.get(quantizer, (1, 0))
    out = str(table)
    for i in range(0, 36, together):
        group = samples[i:i + together]
        code = group[0] if together == 1 else sum(
            (s + steps // 2) * steps ** k for k, s in enumerate(group))
        out += book[code]
    return out


class Writer:
    def __init__(self, seed, max_band, mid_side, lowest):
        self.random = random.Random(seed)
        self.lowest = lowest
        self.max_band, self.mid_side = max_band, mid_side
        self.last = [[0, 0] for _ in range(32)]

    def quantizers(self, frame):
        """Two channels' quantizers for each band: steps the codes allow, over all of them."""
        out = []
        for band in range(self.max_band + 1):
            pair = []
            for side in range(2):
                want = (17 - (band + frame + 5 * side) % 19) if frame % 3 else max(0, 7 - band // 3)
                below = out[-1][side] if out else None
                reach = [q for q in range(self.lowest, 18) if (0 <= q <= 15 if below is None else
                         0 <= q <= 15 or (q - below in BOOKS["HEADER"] and q - below != 4))]
                pair.append(min(reach, key=lambda q: abs(q - want)))
            out.append(pair)
        return out

    def samples(self, quantizer, band, side, frame):
        top = MIDDLE[quantizer]
        turn = 0.05 + 0.031 * band + 0.4 * side
        wave = (math.sin(turn * (36 * frame + i)) * 0.8 for i in range(36))
        return [max(-top, min(top, round(top * (w + self.random.uniform(-0.2, 0.2))))) for w in wave]

    def frame(self, frame):
        quantizers = self.quantizers(frame)
        out, below = "", [None, None]
        for pair in quantizers:
            out += "".join(quantizer_bits(q, b) for q, b in zip(pair, below))
            below = pair
            if self.mid_side and any(pair):
                out += str(self.random.randint(0, 1))
        used = [(b, s) for b, pair in enumerate(quantizers) for s in range(2) if pair[s]]
        shared = [self.random.randint(0, 3) for _ in used]
        out += "".join(BOOKS["SHARED"][v] for v in shared)
        for (band, side), same in zip(used, shared):
            before = self.last[band][side]
            level = 12 + band // 2
            for third in range(3):
                if third == 1 and same & 2 or third == 2 and same & 1:
                    continue
                # Now and then further than a step reaches.
                far = self.random.random() < 0.2
                scale = min(63, level + self.random.randint(0, 40 if far else 6))
                out += scale_bits(scale, before)
                before = scale
            self.last[band][side] = before
        for band, side in used:
            quantizer = quantizers[band][side]
            if quantizer > 0:
                samples = self.samples(quantizer, band, side, frame)
                out += sample_bits(samples, quantizer, self.random.randint(0, 1))
        return out


def write(path, frames, seed, rate=0, max_band=31, mid_side=1, last=None, extra=False,
          noise=False, gain=(0, 0, 0, 0), prefix=b""):
    """`last` is how many samples of the last frame count, for a file that says so."""
    writer = Writer(seed, max_band, mid_side, -1 if noise else 0)
    level = [v & 0xFFFF for v in gain]
    out = (bits(frames, 32) + "0" + str(mid_side) + bits(max_band, 6) + bits(10, 4) + "00"
           + bits(rate, 2) + bits(0, 16) + "".join(bits(v, 16) for v in level)
           + str(int(last is not None)) + bits((last or 0) % FRAME, 11) + "1" + bits(0, 19)
           + bits(115, 8))
    for index in range(frames + extra):
        frame = writer.frame(index)
        out += bits(len(frame), 20) + frame
        if index == frames - 1:
            out += bits((last or 0) % FRAME, 11)
    out += "0" * (-len(out) % 32)
    words = [int(out[i:i + 32], 2) for i in range(0, len(out), 32)]
    path.write_bytes(prefix + b"MP+\x07" + struct.pack(f"<{len(words)}I", *words))


def main():
    folder = Path(sys.argv[1])
    write(folder / "sv7.mpc", 8, seed=1)
    write(folder / "sv7-noise.mpc", 4, seed=6, noise=True)
    write(folder / "sv7-gapless.mpc", 6, seed=2, last=500, rate=1, max_band=25)
    write(folder / "sv7-flushed.mpc", 6, seed=3, last=1000, extra=True, mid_side=0, max_band=17)
    write(folder / "sv7-unflushed.mpc", 3, seed=4, last=1152, max_band=20)
    write(folder / "sv7-gain.mpc", 2, seed=5, rate=3, max_band=9, last=1, gain=(-713, 29000, 250, 32767),
          prefix=b"ID3\x04\x00\x00\x00\x00\x00\x15" + bytes(21))


if __name__ == "__main__":
    main()
