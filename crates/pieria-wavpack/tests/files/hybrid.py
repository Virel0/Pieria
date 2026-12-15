"""Makes the hybrid test files and their reference (hybrid.txt): short synthetic sources
encoded by WavPack's own encoder (`wavpack`) in hybrid mode, with a correction file (.wvc) for
most, over the encoder's options: bitrates in bits a sample and in kbps, noise shaping fixed,
negative, dynamic or off, mid/side or not, the -h, -hh, -f, -x and -cc modes, 8, 12, 16, 24 and
32-bit integers and 32-bit floats, mono, stereo, false stereo and 5.1, and 32-bit integers that
reach the largest value.

For each file the reference holds its name, channels, sample type (bits of integers, or
"float"), samples per channel, and two FNV-1a 64 hashes of the samples, interleaved, each as 4
little-endian bytes (integers shifted up to 32 bits, floats as they are): of `wvunpack -i`'s
lossy decode, and of the lossless decode with the correction file, which must equal the source
(checked here), or "-" for a file without one. Needs `wavpack` and `wvunpack`; standard library
only. Run from this folder:

    python3 hybrid.py > hybrid.txt
"""

import math
import os
import random
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))

# name: (channels, bits, float, rate, samples, signal, encoder options)
FILES = {
    "hybrid-mono16-b3": (1, 16, False, 44100, 2000, "mix", "-b3"),
    "hybrid-mono16-kbps": (1, 16, False, 22050, 2000, "noise", "-b96"),
    "hybrid-stereo16": (2, 16, False, 44100, 3000, "mix", "-c3"),
    "hybrid-stereo16-j0-s05": (2, 16, False, 44100, 2000, "mix", "-c3 -j0 -s0.5"),
    "hybrid-stereo16-s-1": (2, 16, False, 44100, 3000, "mix", "-c3 -s-1"),
    "hybrid-stereo16-dns-hh-x6": (2, 16, False, 32000, 2000, "mix", "-c3 --use-dns -hh -x6"),
    "hybrid-stereo16-cc": (2, 16, False, 44100, 2000, "mix", "-c3 -cc"),
    "hybrid-stereo16-f-s0": (2, 16, False, 96000, 2000, "noise", "-c3 -f -s0"),
    "hybrid-stereo16-loud": (2, 16, False, 44100, 1500, "loud", "-b2.5"),
    "hybrid-stereo16-clicks": (2, 16, False, 44100, 3000, "clicks", "-c3 -h"),
    "hybrid-false-stereo": (2, 16, False, 44100, 2000, "dual", "-c3"),
    "hybrid-mono8": (1, 8, False, 8000, 2000, "mix", "-c3"),
    "hybrid-mono12": (1, 12, False, 12345, 2000, "loud", "-c2.5"),
    "hybrid-stereo24": (2, 24, False, 48000, 2000, "mix", "-c4 -f"),
    "hybrid-stereo32": (2, 32, False, 44100, 2000, "loud", "-c3"),
    "hybrid-float": (2, 32, True, 44100, 2000, "mix", "-c3"),
    "hybrid-surround": (6, 16, False, 8000, 800, "mix", "-c3 -x3"),
    "hybrid-mono32-top": (1, 32, False, 44100, 3000, "top", "-b3 -c"),
    "hybrid-stereo32-past-top": (2, 32, False, 44100, 3000, "past-top", "-c4 -s-0.5"),
}


def signal(kind, channels, n, rate, rng):
    """Samples from -1 to 1, a list of frames."""
    frames = []
    for i in range(n):
        t = i / rate
        frame = []
        for c in range(channels):
            f = 220 * (c + 1.5)
            if kind == "mix":
                x = (0.4 * math.sin(2 * math.pi * f * t) + 0.2 * math.sin(2 * math.pi * 3.7 * f * t)
                     + 0.05 * rng.gauss(0, 1))
            elif kind == "noise":
                x = 0.3 * rng.gauss(0, 1)
            elif kind == "chirp":
                x = 0.7 * math.sin(2 * math.pi * (100 + 4000 * t) * t)
            elif kind == "loud":
                x = 1.4 * math.sin(2 * math.pi * f * t) + 0.1 * rng.gauss(0, 1)
            elif kind == "clicks":
                x = 0.9 if i % 997 < 3 else 0.0
            elif kind == "top":
                # Integers with their low 8 bits all ones, up to the largest: shifted in as
                # ones, which without the correction stop at 0x7FFFFF00 and with it don't.
                x = ((min(i * 4000, 0x7FFFFF) << 8) | 0xFF) / 0x7FFFFFFF
            elif kind == "past-top":
                # A sine past full scale with its low 4 bits all ones: some bits sent apart,
                # the rest shifted in as ones.
                v = round(max(-1.0, min(1.0, 1.05 * math.sin(2 * math.pi * i * (c + 2) / 300)))
                          * 0x7FFFFFFF)
                x = ((v & ~0xF) | 0xF) / 0x7FFFFFFF
            elif kind == "dual":
                x = 0.5 * math.sin(2 * math.pi * 440 * t) + 0.02 * rng.gauss(0, 1) if c == 0 \
                    else frame[0]
            frame.append(max(-1.0, min(1.0, x)))
        frames.append(frame)
    return frames


def wav(path, frames, channels, bits, is_float, rate):
    """A WAV file of the frames: integers of `bits` (12 in 16-bit words), or 32-bit floats."""
    width = 4 if is_float else (bits + 7) // 8
    data = bytearray()
    for frame in frames:
        for x in frame:
            if is_float:
                data += struct.pack("<f", x)
                continue
            top = 1 << (bits - 1)
            v = max(-top, min(top - 1, round(x * (top - 1)))) << (8 * width - bits)
            if width == 1:
                data += bytes([v + 128])
            else:
                data += (v & ((1 << (8 * width)) - 1)).to_bytes(width, "little")
    tag = 3 if is_float else 1
    align = channels * width
    if channels > 2:
        fmt = struct.pack("<HHIIHHHHI", 0xFFFE, channels, rate, rate * align, align, 8 * width,
                          22, 8 * width, 0x3F) + struct.pack("<H", tag) + \
            b"\x00\x00\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71"
    else:
        fmt = struct.pack("<HHIIHH", tag, channels, rate, rate * align, align, 8 * width)
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt + b"data" + \
        struct.pack("<I", len(data)) + bytes(data)
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", len(body)) + body)
    return bytes(data)


def as_words(raw, width, is_float):
    """Samples as 32-bit words: floats' bits, integers shifted up to 32 bits."""
    if is_float:
        return list(struct.unpack("<%dI" % (len(raw) // 4), raw))
    out = []
    for i in range(0, len(raw) - width + 1, width):
        v = int.from_bytes(raw[i:i + width], "little")
        v = v - 128 if width == 1 else v - (1 << (8 * width)) if v >> (8 * width - 1) else v
        out.append((v << (32 - 8 * width)) & 0xFFFFFFFF)
    return out


def fnv(words):
    h = 0xCBF29CE484222325
    for w in words:
        for byte in struct.pack("<I", w):
            h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def unpack(path, lossy):
    with tempfile.TemporaryDirectory() as d:
        out = os.path.join(d, "out.raw")
        subprocess.run(["wvunpack", "-q", "-y", "-r"] + (["-i"] if lossy else []) + [path, "-o", out],
                       check=True, stderr=subprocess.DEVNULL)
        with open(out, "rb") as f:
            return f.read()


def main():
    rng = random.Random(1)
    for name, (channels, bits, is_float, rate, n, kind, options) in FILES.items():
        source = os.path.join(HERE, name + ".wav")
        raw = wav(source, signal(kind, channels, n, rate, rng), channels, bits, is_float, rate)
        path = os.path.join(HERE, name + ".wv")
        subprocess.run(["wavpack", "-q", "-y"] + options.split() + [source, "-o", path], check=True)
        os.remove(source)
        width = 4 if is_float else (bits + 7) // 8
        lossy = fnv(as_words(unpack(path, True), width, is_float))
        lossless = "-"
        if os.path.exists(path + "c"):
            decoded = unpack(path, False)
            if decoded != raw:
                sys.exit("%s: wvunpack's lossless decode differs from the source" % name)
            lossless = "%016x" % fnv(as_words(decoded, width, is_float))
        kind_name = "float" if is_float else str(8 * width)
        print(name + ".wv", channels, kind_name, n, "%016x" % lossy, lossless)


if __name__ == "__main__":
    main()
