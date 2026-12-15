"""Crafts hybrid WavPack blocks that pin details the encoder's files leave loose, has WavPack's
own decoder (`wvunpack`) decode each, and prints what Pieria must make of it
(hybrid-crafted.txt): the case, the block in hex, and the FNV-1a 64 hash of the samples
(interleaved, 4 little-endian bytes each, shifted up to 32 bits) or "refused". The 32-bit cases
at the end pin integers that pass their ends as bits shift in.

`wvunpack` gives a block whose checksum doesn't match as silence, so each block's checksum is
that of the samples ffmpeg's decoder (which ignores checksums) makes of it, and where
`wvunpack` refuses that, of the samples it accepts, found sample by sample near ffmpeg's. Each
block is a single pass of term 1 at weight 0, so its samples are its residuals. Needs
`wvunpack` and ffmpeg; standard library only. Run from this folder:

    python3 hybrid-crafted.py > hybrid-crafted.txt
"""

import os
import random
import struct
import subprocess
import tempfile

MONO, HYBRID, BITRATE, BALANCE = 1 << 2, 1 << 3, 1 << 9, 1 << 10
INITIAL, FINAL = 1 << 11, 1 << 12
# 16-bit, 44.1 kHz, a magnitude field of 20 bits, which wvunpack checks samples against.
BASE = 1 | INITIAL | FINAL | 9 << 23 | 20 << 18


def exp2s(log):
    if log < 0:
        return -exp2s(-log)
    value = round(256 * 2 ** ((log & 255) / 256)) - 256 & 255 | 256
    power = log >> 8
    return value >> (9 - power) if power <= 9 else value << (power - 9)


def log_for(value):
    """The smallest 16-bit logarithm whose value is at least `value`."""
    return next(lg for lg in range(0x2000) if exp2s(lg) >= value)


class Writer:
    """Bits, lowest first."""

    def __init__(self):
        self.bits = []

    def put(self, v, n):
        self.bits.extend((v >> k) & 1 for k in range(n))

    def count(self, c):
        """A count of ones: c ones and a zero, or 16 and a zero and a number past 16."""
        if c < 16:
            self.put((1 << c) - 1, c)
            self.put(0, 1)
            return
        self.put(0xFFFF, 16)
        self.put(0, 1)
        n = c - 16
        length = n.bit_length()
        self.put((1 << length) - 1, length)
        self.put(0, 1)
        if length > 1:
            self.put(n & ((1 << (length - 1)) - 1), length - 1)

    def bytes(self):
        b = self.bits + [0] * 64
        b += [0] * (-len(b) % 16)
        return bytes(sum(b[i + k] << k for k in range(8)) for i in range(0, len(b), 8))


def sub(id_, data):
    odd = len(data) & 1
    data = data + b"\0" * odd
    words = len(data) // 2
    head = bytes([id_ | 0x40 * odd | 0x80, words & 255, words >> 8 & 255, words >> 16]) \
        if words > 255 else bytes([id_ | 0x40 * odd, words])
    return head + data


def block(n, flags, medians, profile, bitstream, crc=0):
    stereo = not flags & MONO
    subs = [(2, b"\x06"), (3, b"\x00" * (2 if stereo else 1)), (4, b"\x00" * (4 if stereo else 2)),
            (5, struct.pack("<%dh" % len(medians), *medians))] + \
        ([(6, profile)] if profile is not None else []) + [(0xA, bitstream)]
    body = b"".join(sub(i, d) for i, d in subs)
    return b"wvpk" + struct.pack("<IHBBIIIII", len(body) + 24, 0x410, 0, 0, n, 0, n, flags, crc) + body


def with_samples(data, n, crc):
    """`data` cut to its first `n` samples a channel, with checksum `crc`."""
    return data[:12] + struct.pack("<I", n) + data[16:20] + struct.pack("<I", n) + data[24:28] \
        + struct.pack("<I", crc) + data[32:]


def checksum(values):
    crc = 0xFFFFFFFF
    for v in values:
        crc = (crc * 3 + v) & 0xFFFFFFFF
    return crc


def run(args, data):
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "x.wv")
        with open(path, "wb") as f:
            f.write(data)
        if args[0] == "ffmpeg":
            return subprocess.run(args + ["-i", path, "-f", "s16le", "-"], capture_output=True).stdout
        out = os.path.join(d, "x.raw")
        r = subprocess.run(["wvunpack", "-q", "-y", "-r", path, "-o", out], capture_output=True)
        return r.returncode == 0


def accepted(data, values):
    width = 1 if struct.unpack("<I", data[24:28])[0] & MONO else 2
    return run(["wvunpack"], with_samples(data, len(values) // width, checksum(values)))


def judged(data):
    """The samples wvunpack accepts for `data`, starting from ffmpeg's."""
    raw = run(["ffmpeg", "-v", "quiet"], data)
    hint = list(struct.unpack("<%dh" % (len(raw) // 2), raw))
    if accepted(data, hint):
        return hint
    flags = struct.unpack("<I", data[24:28])[0]
    width = 1 if flags & MONO else 2
    n = struct.unpack("<I", data[20:24])[0]
    hint += [0] * (n * width - len(hint))
    found = []
    for i in range(n * width):
        frame_end = (i // width + 1) * width
        for guess in sorted(range(-1024, 1025), key=lambda g: abs(g - hint[i])):
            values = found + [guess] + hint[i + 1:frame_end]
            if accepted(data, values):
                found.append(guess)
                break
        else:
            raise SystemExit("no sample wvunpack accepts")
    return found


def fnv(values, shift=16):
    h = 0xCBF29CE484222325
    for v in values:
        for byte in struct.pack("<i", v << shift):
            h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def ones_then(pattern):
    w = Writer()
    for c in pattern:
        w.put(int(c), 1)
    return w.bytes()


def cases():
    flags = BASE | MONO | HYBRID | BITRATE
    # The widest range left whole: [0, 256] and [0, 257] under a limit of 256 (slow level
    # word 0x1400, no bitrate); the bits after the count are all ones.
    for width in (256, 257):
        yield "limit-%d" % width, block(1, flags, (log_for(16 * width), 0, 0),
                                       struct.pack("<hH", 0x1400, 0), ones_then("0" + "1" * 40))
    # Without flag bit 9 the profile's one word is the limit's logarithm: 0x900 is 256.
    yield "limit-by-bitrate", block(1, BASE | MONO | HYBRID, (log_for(16 * 257), 0, 0),
                                    struct.pack("<H", 0x900), ones_then("0" + "1" * 40))
    # A bitrate word past 0x7FFF is a large bitrate, not a negative one: no limit.
    yield "bitrate-word-high", block(1, flags, (log_for(16 * 300), 0, 0),
                                     struct.pack("<hH", 0x1400, 0xFE18), ones_then("0" + "1" * 40))
    # The slow level after a residual of 6004 or 6005, read by the limit of the next sample:
    # their logarithms are 3469 and 3470, where 256 times log2 is 3469.4 for both.
    for value in (6004, 6005):
        m0 = next(m for m in range(32, 48) if exp2s(log_for(m)) == m and
                  (m + (m + 128) // 128 * 5) >> 4 == 2)
        s0 = (m0 >> 4) + 1
        ones = value - s0 - 1 + 2
        w = Writer()
        w.count(2 * ones)
        w.put(0, 1)
        w.put(0xFF, 8)
        k = 270
        word = next(0x1100 | j for j in range(256) if exp2s(0x1100 | j) >> 8 == k)
        profile = struct.pack("<hH", word, k - 255 + 12)
        yield "log-%d" % value, block(2, flags, (log_for(m0), 0x200, 0x200), profile, w.bytes())
    # Balance between the channels, and the same profile without flag bit 10.
    stereo = BASE | HYBRID | BITRATE
    profile = struct.pack("<hhHH", 0x1400, 0x1300, 0x200, 0x100)
    medians = (log_for(16 * 23), 0, 0, log_for(16 * 12), 0, 0)
    for name, extra in (("balance", BALANCE), ("no-balance", 0)):
        yield name, block(1, stereo | extra, medians, profile, ones_then("0" + "1" * 60))
    # Bitrate steps (-2^15 a sample) through runs of zeros: a sample of a run doesn't step.
    rng = random.Random(38)
    data = bytes(rng.randrange(256) for _ in range(1500))
    profile = struct.pack("<hHh", 0x1574, 0x04DC, -0x1000)
    yield "bitrate-steps-zero-runs", block(470, flags, (0x700, 0x700, 0x700), profile, data)


def int32_checksum(values):
    crc = 0xFFFFFFFF
    for s in values:
        v = s & 0xFFFFFFFF
        crc = (crc * 9 + (v & 0xFFFF) * 3 + (v >> 16)) & 0xFFFFFFFF
    return crc


def int32_block(value, info, extra_crc, mag=23):
    """A mono 32-bit block of one residual, `value`, read whole (the bitrate word leaves no
    limit), with 32-bit integer details `info` and, where bits are sent, a 1 for the sample's
    first in the extra bitstream. Its magnitude field is the 23 of the encoder's 32-bit files:
    `wvunpack` refuses crafted values past it, and with 30 or 31 behaves by no rule observed."""
    m0 = log_for(16 * (value + 1))
    most = exp2s(m0) >> 4
    width = most.bit_length()
    extras = (1 << width) - most - 1
    w = Writer()
    w.count(0)
    if value < extras:
        w.put(value, width - 1)
    else:
        w.put((value + extras) >> 1, width - 1)
        w.put((value + extras) & 1, 1)
    w.put(0, 1)
    flags = 3 | 1 << 8 | MONO | HYBRID | BITRATE | INITIAL | FINAL | 9 << 23 | mag << 18
    subs = [(2, b"\x06"), (3, b"\x00"), (4, b"\x00\x00"), (5, struct.pack("<3h", m0, 0x200, 0x200)),
            (6, struct.pack("<hH", 0x1000, 0xF000)), (9, bytes(info))]
    if info[0]:
        subs.append((0xC, struct.pack("<I", extra_crc) + b"\x01" + b"\0" * 7))
    subs.append((0xA, w.bytes()))
    body = b"".join(sub(i, d) for i, d in subs)
    return b"wvpk" + struct.pack("<IHBBIIIII", len(body) + 24, 0x410, 0, 0, 1, 0, 1, flags,
                                 checksum([value])) + body


def int32_cases():
    """32-bit integers past their ends as bits shift in: whatever the extra bitstream's
    checksum, the samples wvunpack accepts with it."""
    for name, value, info, mag in (("int32-sent-ones-32", 5, (1, 0, 32, 0), 23),
                                   ("int32-sent-dups-32", 5, (1, 0, 0, 32), 23),
                                   ("int32-sent-ones-31", 5, (1, 0, 31, 0), 23),
                                   ("int32-ones-31", 11, (0, 0, 31, 0), 23),
                                   ("int32-ones-32", 11, (0, 0, 32, 0), 23),
                                   ("int32-zeros-20", 3000, (0, 20, 0, 0), 11)):
        sent = ((value << 1) | 1) if info[0] else value
        for guess in (sent, -1, 0x7FFFFFFF, 0x7FFFFF00, -2**31, (sent << 1) & 0xFFFFFFFF):
            data = int32_block(value, info, int32_checksum([guess]), mag)
            with tempfile.TemporaryDirectory() as d:
                path, out = os.path.join(d, "x.wv"), os.path.join(d, "x.raw")
                with open(path, "wb") as f:
                    f.write(data)
                r = subprocess.run(["wvunpack", "-q", "-y", "-r", path, "-o", out], capture_output=True)
                if r.returncode == 0:
                    with open(out, "rb") as f:
                        raw = f.read()
                    yield name, data, list(struct.unpack("<%di" % (len(raw) // 4), raw))
                    break
        else:
            raise SystemExit("%s: wvunpack accepts none" % name)


def int32_overflow(mode):
    """A residual of 2^30 - 1 that its one sent bit, a 1, takes to the largest 32-bit value,
    then 32 ones or duplicates shifted in, the extra bitstream's checksum 0 and the 32-bit
    integer flag clear. `wvunpack` gives it as silence for a checksum error."""
    w = Writer()
    w.put(0, 1)
    w.count(2 * (2**30 - 1))
    w.put(0, 1)
    info = bytes([1, 0, 32, 0]) if mode == "ones" else bytes([1, 0, 0, 32])
    extra = struct.pack("<I", 0) + b"\x01" + b"\0" * 7
    subs = [(2, b"\x06"), (3, b"\x00"), (4, b"\x00\x00"), (5, b"\0" * 6), (6, b"\0\0"), (9, info),
            (0xC, extra), (0xA, w.bytes())]
    body = b"".join(sub(i, d) for i, d in subs)
    flags = 3 | MONO | HYBRID | INITIAL | FINAL | 9 << 23 | 31 << 18
    return b"wvpk" + struct.pack("<IHBBIIIII", len(body) + 24, 0x410, 0, 0, 1, 0, 1, flags,
                                 checksum([2**30 - 1])) + body


def main():
    # A lossless block flagged hybrid, without a hybrid profile: wvunpack decodes it as
    # lossless, but no encoder writes one, and Pieria refuses it.
    w = Writer()
    w.count(0)
    w.put(0, 9)
    lossless = block(1, BASE | MONO | HYBRID, (0x600, 0, 0), None, w.bytes(), checksum([0]))
    print("profile-missing", lossless.hex(), "refused")
    for name, data in cases():
        values = judged(data)
        n = struct.unpack("<I", data[20:24])[0]
        print(name, with_samples(data, n, checksum(values)).hex(), "%016x" % fnv(values))
    for name, data, values in int32_cases():
        print(name, data.hex(), "%016x" % fnv(values, 0))
    for mode in ("ones", "dups"):
        data = int32_overflow(mode)
        if run(["wvunpack"], data):
            raise SystemExit("wvunpack decodes int32-overflow-%s" % mode)
        print("int32-overflow-%s" % mode, data.hex(), "refused")


if __name__ == "__main__":
    main()
