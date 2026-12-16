"""Makes the lossless 32-bit integer test files and their reference (int32.txt): short
synthetic sources encoded by WavPack's own encoder (`wavpack`), with `--optimize-int32`, which
writes the extra bitstream as sub-block 0x2C, and in its default mode, where blocks send some
bits apart and shift others in. Sources: integers made from 32-bit floats (24 significant bits
below the top one), with negative powers of two among them, with the low bit always set, with
random bits of random lengths, and a few samples long.

Two more files are crafted from `int32-random-optimized.wv`, a single block: its sub-block
0x2C rewritten with windows of 4 and 20 significant bits instead of the encoder's 0 (all of
them), one below its 8 sent bits and one above, the samples losing the bits below the window,
and the block's own checksum sub-block (0x2F) dropped with its flag. `wvunpack` must decode
each to the samples predicted here, which the reference then holds.

For each file the reference holds its name, channels, samples per channel and the FNV-1a 64
hash of the source's (or the predicted) samples, interleaved, each as 4 little-endian bytes; `wvunpack`'s decode
of each encoded file is checked against the source here. Needs `wavpack` and `wvunpack`; standard
library only. Run from this folder:

    python3 int32.py > int32.txt
"""

import math
import os
import random
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))

# name: (channels, samples, source, encoder options)
FILES = {
    "int32-float-optimized": (2, 1000, "float", "--optimize-int32"),
    "int32-float-edges-optimized": (2, 1000, "float-edges", "--optimize-int32 -hh"),
    "int32-low-one-optimized": (1, 1000, "low-one", "--optimize-int32"),
    "int32-random-optimized": (1, 500, "random", "--optimize-int32 -f"),
    "int32-low-one": (2, 1000, "low-one", ""),
    "int32-mono-2": (1, 2, "float", ""),
    "int32-surround-3": (6, 3, "float", ""),
}


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def samples(kind, channels, n, rng):
    """Interleaved 32-bit integers."""
    out = []
    for i in range(n):
        for c in range(channels):
            x = 0.4 * math.sin(2 * math.pi * 440 * (c + 1) * i / 44100) + 0.05 * rng.gauss(0, 1)
            v = round(x * 2**31)
            if kind == "float":
                v = round(f32(x) * 2**31)
            elif kind == "float-edges":
                # Powers of two of either sign, and negative ones less a float's step: the
                # lengths of a negative sample and of its magnitude differ at the first.
                k = 8 + (i * 7 + c) % 23
                v = [round(f32(x) * 2**31), -(1 << k), 1 << k,
                     -(1 << k) - (1 << max(0, k - 23))][i % 4]
            elif kind == "low-one":
                v = (v & ~0xFF) | 1
            elif kind == "random":
                v = rng.randrange(-2**31, 2**31) >> rng.randrange(31)
            out.append(max(-2**31, min(2**31 - 1, v)))
    return out


def wav(path, values, channels):
    data = struct.pack("<%di" % len(values), *values)
    fmt = struct.pack("<HHIIHH", 1, channels, 44100, 44100 * 4 * channels, 4 * channels, 32)
    if channels > 2:
        fmt = struct.pack("<HHIIHHHHI", 0xFFFE, channels, 44100, 44100 * 4 * channels,
                          4 * channels, 32, 22, 32, 0x3F) + struct.pack("<H", 1) + \
            b"\x00\x00\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71"
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt + b"data" + \
        struct.pack("<I", len(data)) + data
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", len(body)) + body)
    return data


def fnv(data):
    h = 0xCBF29CE484222325
    for byte in data:
        h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def sub_blocks(body):
    """(ID byte, the whole sub-block) for each sub-block of a block's body."""
    at, out = 0, []
    while at < len(body):
        large = body[at] & 0x80
        words = int.from_bytes(body[at + 1:at + 4], "little") if large else body[at + 1]
        end = at + (4 if large else 2) + 2 * words
        out.append((body[at], body[at:end]))
        at = end
    return out


def int32_checksum(values):
    crc = 0xFFFFFFFF
    for v in values:
        v &= 0xFFFFFFFF
        crc = (crc * 9 + (v & 0xFFFF) * 3 + (v >> 16)) & 0xFFFFFFFF
    return crc


def rewindowed(data, values, window):
    """The one-block file `data`, made from `values`, with its sub-block 0x2C rewritten for a
    window of `window` bits; and the samples that gives. Its 32-bit details must send bits and
    shift none in, as int32-random-optimized's do."""
    size = struct.unpack("<I", data[4:8])[0]
    body = data[32:8 + size]
    info = next(raw[2:6] for b, raw in sub_blocks(body) if b & 0x3F == 9)
    sent = info[0]
    if any(info[1:]):
        sys.exit("bits shifted in")
    bits, out = [], []

    def put(v, n):
        bits.extend((v >> k) & 1 for k in range(n))

    put(window, 5)
    for v in values:
        value = v
        high = value >> sent
        length = (high ^ (high >> 31)).bit_length() + sent
        zeros = min(sent, max(0, length - window))
        low = (value & ((1 << sent) - 1)) >> zeros
        put(low, sent - zeros)
        x = high << sent | low << zeros
        out.append((x + 2**31) % 2**32 - 2**31)
    # The encoder pads the stream to whole 16-bit words; `wvunpack` refuses a sub-block 0x2C
    # of odd length.
    bits += [0] * (-len(bits) % 16)
    stream = struct.pack("<I", int32_checksum(out)) + bytes(
        sum(bits[i + k] << k for k in range(8)) for i in range(0, len(bits), 8))
    words = len(stream) // 2
    head = bytes([0xAC, words & 255, words >> 8 & 255, words >> 16]) if words > 255 \
        else bytes([0x2C, words])
    subs = [head + stream if b & 0x3F == 0x2C else raw for b, raw in sub_blocks(body)
            if b & 0x3F != 0x2F]
    new_body = b"".join(subs)
    flags = struct.unpack("<I", data[24:28])[0] & ~(1 << 28)
    header = data[:4] + struct.pack("<I", len(new_body) + 24) + data[8:24] + \
        struct.pack("<I", flags) + data[28:32]
    return header + new_body, struct.pack("<%di" % len(out), *out)


def unpacked(path):
    with tempfile.TemporaryDirectory() as d:
        out = os.path.join(d, "out.raw")
        subprocess.run(["wvunpack", "-q", "-y", "-r", path, "-o", out], check=True,
                       stderr=subprocess.DEVNULL)
        with open(out, "rb") as f:
            return f.read()


def main():
    rng = random.Random(32)
    made = {}
    for name, (channels, n, kind, options) in FILES.items():
        source = os.path.join(HERE, name + ".wav")
        values = samples(kind, channels, n, rng)
        raw = wav(source, values, channels)
        path = os.path.join(HERE, name + ".wv")
        subprocess.run(["wavpack", "-q", "-y"] + options.split() + [source, "-o", path],
                       check=True)
        os.remove(source)
        if unpacked(path) != raw:
            sys.exit("%s: wvunpack's decode differs from the source" % name)
        made[name] = values
        print(name + ".wv", channels, n, "%016x" % fnv(raw))
    with open(os.path.join(HERE, "int32-random-optimized.wv"), "rb") as f:
        data = f.read()
    for window in (4, 20):
        name = "int32-window-%d.wv" % window
        path = os.path.join(HERE, name)
        block, expected = rewindowed(data, made["int32-random-optimized"], window)
        with open(path, "wb") as f:
            f.write(block)
        if unpacked(path) != expected:
            sys.exit("%s: wvunpack's decode differs from the prediction" % name)
        print(name, 1, len(expected) // 4, "%016x" % fnv(expected))


if __name__ == "__main__":
    main()
