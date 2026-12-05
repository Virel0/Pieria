"""Makes the FLAC files no encoder at hand writes, for the tests in this folder, from RFC 9639.

- `variable OUT FLAC=PCM...`: joins the frames of FLAC files holding consecutive stretches of
  one 16-bit stereo signal (each given with its raw PCM, for the MD5), encoded with different
  block sizes, into one variable block size stream. Each frame header gets the variable
  blocking strategy bit and its first sample's number, and new CRCs; the subframes are kept.
- `wav OUT BITS CHANNELS RATE SAMPLES`: writes a test signal (tones and a little noise) to a
  WAVE_FORMAT_EXTENSIBLE file with BITS valid bits per sample in whole bytes, for flac to
  encode at depths ffmpeg doesn't write.
- `unpad FILE...`: drops the padding blocks of FLAC files in place, as encoders leave 8 KiB of
  padding for tags to be added later and the committed files should stay small.
- `escaped OUT WAV [ORDER]`: encodes the 16-bit stereo PCM of a WAV file with fixed predictors whose
  residuals use escaped partitions and 5-bit Rice parameters, which neither ffmpeg's nor
  libFLAC's encoder writes, and wasted bits in the right channel. The last block is three
  samples long, with a predictor of order 2, or ORDER: 3 makes the whole block warm-up samples,
  as docs/observations/flac-partitions.md tried.

Standard library only. The tests compare both with ffmpeg's decoding of them.
"""

import hashlib
import math
import struct
import sys


def crc8(data):
    crc = 0
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = ((crc << 1) ^ 0x07) & 0xFF if crc & 0x80 else (crc << 1) & 0xFF
    return crc


def crc16(data):
    crc = 0
    for byte in data:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x8005) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def coded_number(n):
    """A frame or sample number, coded like UTF-8 extended to 36 bits (RFC 9639, 9.1.5)."""
    if n < 0x80:
        return bytes([n])
    length = next(k for k in range(2, 8) if n < 1 << (5 * k + 1))
    tail = [0x80 | (n >> (6 * i) & 0x3F) for i in range(length - 2, -1, -1)]
    return bytes([(0xFF << (8 - length)) & 0xFF | n >> (6 * (length - 1))] + tail)


def frame(header, body):
    """A whole frame from its header without the CRC-8, and its subframes."""
    head = header + bytes([crc8(header)])
    return head + body + crc16(head + body).to_bytes(2, "big")


def streaminfo(min_block, max_block, total, md5):
    """The marker and STREAMINFO of 44.1 kHz 16-bit stereo, as the only metadata block."""
    packed = 44100 << 44 | 1 << 41 | 15 << 36 | total
    body = struct.pack(">HH", min_block, max_block) + bytes(6) + packed.to_bytes(8, "big") + md5
    return b"fLaC" + bytes([0x80, 0, 0, 34]) + body


def frames(data):
    """Each frame of a FLAC file, as its header's third and fourth bytes, the uncommon block
    size and sample rate bytes, the subframes, and the block size."""
    at = 4
    while True:
        flags, length = data[at], int.from_bytes(data[at + 1 : at + 4], "big")
        at += 4 + length
        if flags & 0x80:
            break
    out = []
    while at < len(data):
        # A frame ends where its CRC-16 checks out, before the next sync code or the file's end.
        end = next(
            e
            for e in range(at + 8, len(data) + 1)
            if (e == len(data) or data[e] == 0xFF and data[e + 1] & 0xFE == 0xF8)
            and crc16(data[at : e - 2]) == int.from_bytes(data[e - 2 : e], "big")
        )
        f = data[at:end]
        number_length = 1 if f[4] < 0x80 else 8 - (f[4] ^ 0xFF).bit_length()
        after = 4 + number_length
        size_code, rate_code = f[2] >> 4, f[2] & 0x0F
        extra = {6: 1, 7: 2}.get(size_code, 0) + {12: 1, 13: 2, 14: 2}.get(rate_code, 0)
        uncommon = f[after : after + extra]
        if size_code == 6:
            size = uncommon[0] + 1
        elif size_code == 7:
            size = int.from_bytes(uncommon[:2], "big") + 1
        else:
            size = {1: 192, 2: 576, 3: 1152, 4: 2304, 5: 4608}.get(size_code, 1 << size_code)
        out.append((f[2:4], uncommon, f[after + extra + 1 : -2], size))
        at = end
    return out


def variable(out, pairs):
    md5 = hashlib.md5()
    written, sizes = [], []
    for pair in pairs:
        path, pcm = pair.split("=")
        md5.update(open(pcm, "rb").read())
        for fields, uncommon, body, size in frames(open(path, "rb").read()):
            header = bytes([0xFF, 0xF9]) + fields + coded_number(sum(sizes)) + uncommon
            written.append(frame(header, body))
            sizes.append(size)
    head = streaminfo(min(sizes[:-1]), max(sizes), sum(sizes), md5.digest())
    open(out, "wb").write(head + b"".join(written))


class Bits:
    def __init__(self):
        self.value, self.count = 0, 0

    def put(self, value, n):
        self.value = self.value << n | (value & ((1 << n) - 1))
        self.count += n

    def unary(self, q):
        self.put(1, q + 1)

    def bytes(self):
        pad = -self.count % 8
        return (self.value << pad).to_bytes((self.count + pad) // 8, "big")


def residual(bits, values, order, block):
    """Rice codes with 5-bit parameters, in two partitions where the block allows; the first
    partition escaped, with as many bits per residual as the largest needs."""
    partition_order = 1 if block % 2 == 0 and block // 2 > order else 0
    bits.put(1, 2)
    bits.put(partition_order, 4)
    first = (block >> partition_order) - order
    width = max([v.bit_length() + 1 for v in values[:first]] + [0])
    bits.put(31, 5)
    bits.put(width, 5)
    for v in values[:first]:
        bits.put(v, width)
    if partition_order:
        folded = [2 * v if v >= 0 else -2 * v - 1 for v in values[first:]]
        k = min(30, max(1, sum(folded) // max(1, len(folded))).bit_length() - 1)
        bits.put(k, 5)
        for f in folded:
            bits.unary(f >> k)
            bits.put(f, k)


def subframe(bits, samples, wasted, last_order):
    """A fixed predictor subframe: order 2, or `last_order` for a block shorter than four
    samples."""
    order = 2 if len(samples) > 3 else last_order
    stored = [s >> wasted for s in samples]
    bits.put(8 + order, 7)
    bits.put(1 if wasted else 0, 1)
    if wasted:
        bits.unary(wasted - 1)
    for s in stored[:order]:
        bits.put(s, 16 - wasted)
    predict = {0: [], 1: [1], 2: [2, -1], 3: [3, -3, 1], 4: [4, -6, 4, -1]}[order]
    values = [
        stored[i] - sum(c * stored[i - 1 - j] for j, c in enumerate(predict))
        for i in range(order, len(stored))
    ]
    residual(bits, values, order, len(stored))


def escaped(out, wav, last_order=2):
    data = open(wav, "rb").read()
    at = data.index(b"data") + 8
    pcm = data[at : at + int.from_bytes(data[at - 4 : at], "little")]
    samples = struct.unpack("<%dh" % (len(pcm) // 2), pcm)
    left = list(samples[0::2])
    right = [s & ~7 for s in samples[1::2]]
    n = (len(left) - 3) // 1000 * 1000 + 3
    left, right = left[:n], right[:n]
    interleaved = [v for pair in zip(left, right) for v in pair]
    md5 = hashlib.md5(struct.pack("<%dh" % len(interleaved), *interleaved)).digest()
    # Blocks of 1000 samples, then a last block of three, as the stream has a fixed block size.
    starts = list(range(0, n - 3, 1000)) + [n - 3, n]
    written = []
    for number, (begin, end) in enumerate(zip(starts, starts[1:])):
        header = bytes([0xFF, 0xF8, 0x79, 0x18]) + coded_number(number)
        bits = Bits()
        subframe(bits, left[begin:end], 0, last_order)
        subframe(bits, right[begin:end], 3, last_order)
        written.append(frame(header + (end - begin - 1).to_bytes(2, "big"), bits.bytes()))
    sizes = [b - a for a, b in zip(starts, starts[1:])]
    open(out, "wb").write(streaminfo(min(sizes[:-1]), max(sizes), n, md5) + b"".join(written))


def unpad(path):
    data = open(path, "rb").read()
    at, kept = 4, []
    while True:
        flags, length = data[at], int.from_bytes(data[at + 1 : at + 4], "big")
        if flags & 0x7F != 1:
            kept.append(bytearray(data[at : at + 4 + length]))
        at += 4 + length
        if flags & 0x80:
            break
    for block in kept:
        block[0] &= 0x7F
    kept[-1][0] |= 0x80
    open(path, "wb").write(data[:4] + b"".join(kept) + data[at:])


def wav(out, bits, channels, rate, n):
    width = (bits + 7) // 8
    peak = (1 << (bits - 1)) - 1
    seed = 1
    data = bytearray()
    for i in range(n):
        for c in range(channels):
            # A small linear congruential generator, so the noise is the same everywhere.
            seed = (seed * 1103515245 + 12345) % (1 << 31)
            noise = seed / (1 << 30) - 1
            t = i / rate
            v = 0.4 * math.sin(2 * math.pi * (440 + 110 * c) * t) + 0.1 * math.sin(6000 * t)
            s = max(-peak - 1, min(peak, round((v + 0.01 * noise) * peak)))
            data += (s << (width * 8 - bits)).to_bytes(width, "little", signed=True)
    subformat = bytes.fromhex("0100000000001000800000aa00389b71")
    fmt = struct.pack(
        "<HHIIHHHHI", 0xFFFE, channels, rate, rate * channels * width, channels * width,
        width * 8, 22, bits, (1 << channels) - 1,
    ) + subformat
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt
    body += b"data" + struct.pack("<I", len(data)) + data
    open(out, "wb").write(b"RIFF" + struct.pack("<I", len(body)) + body)


if __name__ == "__main__":
    command, out, args = sys.argv[1], sys.argv[2], sys.argv[3:]
    if command == "variable":
        variable(out, args)
    elif command == "unpad":
        for path in [out] + args:
            unpad(path)
    elif command == "wav":
        wav(out, *(int(a) for a in args))
    else:
        escaped(out, args[0], *(int(a) for a in args[1:]))
