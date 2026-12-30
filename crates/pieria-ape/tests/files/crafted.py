"""Write Monkey's Audio files of the kinds today's encoder no longer writes, each with the samples
it holds beside it as a WAV file: versions 3.93, 3.95, 3.97 and 3.98, and the 24-bit files of
versions 5.01 to 8.51, whose sums kept 64 bits. It is a small encoder, the decoder's steps undone
one by one, and only right if other decoders give the samples back, which make.sh checks. Run by
make.sh.
"""
import math
import struct
import sys
import wave
import zlib

# How many of 65,536 parts each symbol has, by version, and the filters each level runs.
OLD = [0, 14824, 28224, 39348, 47855, 53994, 58171, 60926, 62682, 63786, 64463, 64878, 65126,
       65276, 65365, 65419, 65450, 65469, 65480, 65487, 65491, 65493]
NEW = [0, 19578, 36160, 48417, 56323, 60899, 63265, 64435, 64971, 65232, 65351, 65416, 65447,
       65466, 65476, 65482, 65485, 65488, 65490, 65491, 65492, 65493]
FILTERS = {1000: [], 2000: [(16, 11)], 3000: [(64, 11)], 4000: [(256, 13), (32, 10)]}


def odds(start):
    return start + list(range(start[-1] + 1, 65537))


def i32(x):
    return (x + 2**31) % 2**32 - 2**31


def sign(x):
    return (x > 0) - (x < 0)


class Coder:
    """A range coder with a low end as long as the frame, so nothing is ever carried."""

    def __init__(self):
        self.low, self.range, self.bytes = 0, 128, 0

    def take(self, start, parts, width=1):
        while self.range <= 1 << 23:
            self.low, self.range, self.bytes = self.low << 8, self.range << 8, self.bytes + 1
        self.range //= parts
        self.low += self.range * start
        self.range *= width

    def symbol(self, s, table):
        self.take(table[s], 65536, table[s + 1] - table[s])

    def done(self):
        # Any number in the range will do; its 7 bits and `bytes` bytes follow a zero byte.
        for _ in range(4):
            self.low, self.range, self.bytes = self.low << 8, self.range << 8, self.bytes + 1
        return bytes(1) + ((self.low + self.range // 2) << 1).to_bytes(self.bytes + 1, "big")


class Numbers:
    def __init__(self, version):
        self.new, self.k, self.sum = version >= 3990, 10, 16384

    def put(self, coder, value):
        u = 2 * value - 1 if value > 0 else -2 * value
        if self.new:
            size = max(self.sum // 32, 1)
            times, rest = divmod(u, size)
            coder.symbol(min(times, 63), odds(NEW))
            if times >= 63:
                coder.take(times >> 16, 65536)
                coder.take(times & 65535, 65536)
            if size < 65536:
                coder.take(rest, size)
            else:
                shift = size.bit_length() - 16
                coder.take(rest >> shift, (size >> shift) + 1)
                coder.take(rest & ((1 << shift) - 1), 1 << shift)
        else:
            bits = max(self.k - 1, 0)
            times = u >> bits
            if times >= 63:
                coder.symbol(63, odds(OLD))
                bits, times = u.bit_length(), 0
                coder.take(bits, 32)
            else:
                coder.symbol(times, odds(OLD))
            rest = u - (times << bits)
            if bits <= 16:
                coder.take(rest, 1 << bits)
            else:
                coder.take(rest & 65535, 65536)
                coder.take(rest >> 16, 1 << (bits - 16))
        self.sum += (u + 1) // 2 - ((self.sum + 16) >> 5)
        if self.k and self.sum < 16 << self.k:
            self.k -= 1
        elif self.sum >= 32 << self.k:
            self.k += 1


class Filter:
    def __init__(self, order, shift, version, mixed):
        self.order, self.shift, self.old, self.mixed = order, shift, version < 3980, mixed
        self.weights, self.inputs, self.moves = [0] * order, [0] * order, [0] * order
        self.average = 0

    def put(self, x):
        total = i32(sum(w * i for w, i in zip(self.weights, self.inputs)))
        half = 1 << (self.shift - 1)
        total = total + half if self.mixed else i32(total + half)
        out = i32(x - (total >> self.shift))
        self.weights = [(w - sign(out) * m + 32768) % 65536 - 32768
                        for w, m in zip(self.weights, self.moves)]
        self.inputs = self.inputs[1:] + [max(-32768, min(32767, x))]
        way = -sign(x)
        moves = self.moves + [0]
        if self.old:
            moves[-1] = 4 * way
            halved = (-5, -9)
        else:
            far = abs(x)
            step = 32 if far > self.average * 3 else 16 if far > self.average * 4 // 3 else 8
            moves[-1] = step * way
            self.average += int((far - self.average) / 16)
            halved = (-2, -3, -9)
        for at in halved:
            moves[at] >>= 1
        self.moves = moves[1:]
        return out


class Channel:
    def __init__(self, level, version, mixed):
        self.version, self.mixed = version, mixed
        self.filters = [Filter(o, s, version, mixed) for o, s in FILTERS[level]]
        self.own, self.other = [360, 317, -109, 98], [0] * 5
        self.a, self.b = [0] * 4, [0] * 5
        self.last = self.last_sample = self.last_other = 0

    def put(self, sample, other):
        now = i32(sample - (i32(self.last_sample * 31) >> 5))
        if self.version < 3950:
            a, b, c, d = self.a
            terms = [a, i32(a - b), i32(b - c), i32(c - d)]
            x = i32(now - (i32(sum(t * w for t, w in zip(terms, self.own))) >> 9))
            self.own = [w - (1 if t < 0 else -1) * sign(x) for t, w in zip(terms, self.own)]
            self.a = [now, a, b, c]
        else:
            self.a = [self.last, i32(self.last - self.a[0]), *self.a[1:3]]
            step = i32(other - (i32(self.last_other * 31) >> 5))
            self.b = [step, i32(step - self.b[0]), *self.b[1:4]]
            a = sum(t * w for t, w in zip(self.a, self.own))
            b = sum(t * w for t, w in zip(self.b, self.other))
            if self.mixed:
                guess = i32((a + (b >> 1)) >> 10)
            else:
                guess = i32(i32(a) + (i32(b) >> 1)) >> 10
            x = i32(now - guess)
            self.own = [w + sign(t) * sign(x) for t, w in zip(self.a, self.own)]
            self.other = [w + sign(t) * sign(x) for t, w in zip(self.b, self.other)]
        self.last, self.last_sample, self.last_other = now, sample, other
        for f in self.filters:
            x = f.put(x)
        return x


def frame(blocks, channels, bits, version, level, mixed):
    """One frame: its checksum, any codes, and its numbers."""
    width = bits // 8
    pcm = b"".join((s + (128 if bits == 8 else 0)).to_bytes(4, "little", signed=True)[:width]
                   for block in blocks for s in block)
    checksum = zlib.crc32(pcm) >> 1
    if not any(any(b) for b in blocks):
        return struct.pack(">II", checksum | 1 << 31, 3), pcm
    coder = Coder()
    chain = [Channel(level, version, mixed) for _ in range(channels)]
    numbers = [Numbers(version) for _ in range(channels)]
    before = 0
    for block in blocks:
        if channels == 1:
            numbers[0].put(coder, chain[0].put(block[0], 0))
            continue
        y = block[1] - block[0]
        x = block[0] + int(y / 2)
        if version < 3950:
            numbers[0].put(coder, chain[0].put(x, 0))
            numbers[1].put(coder, chain[1].put(y, 0))
        else:
            numbers[1].put(coder, chain[1].put(y, before))
            numbers[0].put(coder, chain[0].put(x, y))
            before = x
    return struct.pack(">I", checksum) + coder.done(), pcm


def write(name, version, level, rate, bits, blocks, frame_blocks, mixed=False):
    channels = len(blocks[0])
    parts = [blocks[i:i + frame_blocks] for i in range(0, len(blocks), frame_blocks)]
    coded = [frame(p, channels, bits, version, level, mixed) for p in parts]
    pcm = b"".join(p for _, p in coded)
    with wave.open(name + ".wav", "wb") as w:
        w.setparams((channels, bits // 8, rate, 0, "NONE", ""))
        w.writeframes(pcm)
    stored = open(name + ".wav", "rb").read()[:44]
    data, starts = b"", []
    for part, _ in coded:
        starts.append(len(data))
        data += part
    data += bytes(-len(data) % 4 + 4)
    words = struct.unpack(">%dI" % (len(data) // 4), data)
    data = struct.pack("<%dI" % len(words), *words)
    if version >= 3980:
        at = 52 + 24 + 4 * len(starts) + 44
        head = struct.pack("<4sHHIIIIIII16s", b"MAC ", version, 0, 52, 24, 4 * len(starts), 44,
                           len(data), 0, 0, bytes(16))
        head += struct.pack("<HHIIIHHI", level, 0, frame_blocks, len(parts[-1]), len(parts), bits,
                            channels, rate)
        table = struct.pack("<%dI" % len(starts), *(at + s for s in starts))
        head += table + stored
    else:
        flags = {8: 1, 16: 0, 24: 8}[bits] | 16
        at = 36 + 44 + 4 * len(starts)
        head = struct.pack("<4sHHHHIIIII", b"MAC ", version, level, flags, channels, rate, 44, 0,
                           len(parts), len(parts[-1]))
        head += struct.pack("<I", len(starts)) + stored
        head += struct.pack("<%dI" % len(starts), *(at + s for s in starts))
    open(name + ".ape", "wb").write(head + data)


def sound(n, channels, peak):
    """A tone with some noise, a click, silence, and full-scale steps."""
    noise = 12345
    blocks = []
    for i in range(n):
        block = []
        for c in range(channels):
            noise = (noise * 1103515245 + 12345) % 2**31
            v = 0.6 * math.sin(i / (9 + 4 * c)) + 0.2 * math.sin(i / 3) + (noise / 2**31 - 0.5) / 9
            if i % 400 == 399:
                v = 0.99
            if 500 <= i < 600:
                v = 0
            if 700 <= i < 730:
                v = 1 if i // 5 % 2 else -1
            block.append(max(-peak, min(peak - 1, round(v * peak))))
        blocks.append(block)
    return blocks


def main():
    for level in FILTERS:
        k = level // 1000
        write(f"v393-{k}", 3930, level, 44100, 16, sound(900, 2, 1 << 15), 73728)
        write(f"v395-{k}", 3950, level, 44100, 16, sound(900, 2, 1 << 15), 294912)
        write(f"v398-{k}", 3980, level, 44100, 16, sound(900, 2, 1 << 15), 294912)
        write(f"mixed-{k}", 3990, level, 96000, 24, sound(900, 2, 1 << 23), 294912, True)
    write("v393-mono8", 3940, 2000, 8000, 8, sound(900, 1, 1 << 7), 73728)
    write("v397-mono24", 3970, 3000, 48000, 24, sound(900, 1, 1 << 23), 294912)
    # A silent frame, then one that starts in the middle of a word.
    write("v394-frames", 3940, 2000, 44100, 16, [[0, 0]] * 73728 + sound(500, 2, 1 << 15), 73728)
    write("v399-frames", 3990, 3000, 44100, 16, sound(800, 2, 1 << 15), 301)


if __name__ == "__main__":
    sys.exit(main())
