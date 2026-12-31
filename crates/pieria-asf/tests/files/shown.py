"""Writes files of shown/ that ffmpeg's ASF writer doesn't: H.264 that doesn't say how many frames
it reorders, MPEG-2 that says it reorders none, HEVC, and VC-1 frames without their start code.
shown.sh runs it."""

import re

from rewrite import FILE, STREAM, Part, Widths, described, field, num, packet, read, split, write

START = b'\0\0\1'


def load(name):
    """The frames of the one stream of the file `name` (data, time, keyframe), and its setup data."""
    header, frames, _ = read(name)
    preroll = [field(b, 56, 4) for k, b in header if k == FILE][0]
    stream = [b for k, b in header if k == STREAM][0]
    setup = stream[54:54 + field(stream, 40, 4)]
    return [(f.data, f.time - preroll, f.stream >> 7) for f in frames], setup[51:]


def save(name, like, frames, extra, code=None):
    """Writes `frames` to the file `name` on the header of the file `like`, of the codec `code`."""
    header, _, _ = read(like)
    new = []
    for kind, b in header:
        if kind == STREAM:
            setup = b[54:54 + field(b, 40, 4)]
            bitmap = num(40 + len(extra), 4) + setup[15:27] + (code or setup[27:31]) + setup[31:51] + extra
            setup = setup[:9] + num(len(bitmap), 2) + bitmap
            b = b[:40] + num(len(setup), 4) + b[44:54] + setup
            number = b[48]
        new.append((kind, b))
    preroll = [field(b, 56, 4) for k, b in header if k == FILE][0]
    parts = [Part(number | key << 7, n & 255, 0, len(data), time + preroll, data)
             for n, (data, time, key) in enumerate(frames)]
    widths = Widths(0, 0, 2, 1, 4, 1, 2)
    size = 3200
    packets = [packet([described(p) for p in group], widths, size) for group in split(parts, size - 300, 10)]
    write(name, new, packets, (size, size))


def units(data):
    """The units after start codes in `data`."""
    starts = [m.end() for m in re.finditer(START, data)]
    ends = [at - 3 for at in starts[1:]] + [len(data)]
    return [data[a:b].rstrip(b'\0') for a, b in zip(starts, ends)]


class Bits:
    """Reads bits, first the highest of each byte."""

    def __init__(self, data):
        self.bits, self.at = ''.join(f'{b:08b}' for b in data), 0

    def take(self, n):
        self.at += n
        return int(self.bits[self.at - n:self.at], 2)

    def golomb(self):
        zeros = self.bits.index('1', self.at) - self.at
        self.at += zeros
        return self.take(zeros + 1) - 1


def silent(sps):
    """An H.264 sequence parameter set (7.3.2.1.1) of the High profile without its VUI."""
    b = Bits(sps[1:].replace(b'\0\0\3', b'\0\0'))
    b.take(24)
    for _ in range(4):
        b.golomb()
    b.take(2)
    b.golomb()
    if b.golomb() == 0:
        b.golomb()
    b.golomb()
    b.take(1)
    b.golomb()
    b.golomb()
    if not b.take(1):
        b.take(1)
    b.take(1)
    if b.take(1):
        for _ in range(4):
            b.golomb()
    bits = b.bits[:b.at] + '01'
    bits += '0' * (-len(bits) % 8)
    body = bytes(int(bits[i:i + 8], 2) for i in range(0, len(bits), 8))
    assert not re.search(b'\0\0[\0-\3]', body)
    return sps[:1] + body


def without_vui(data):
    return b''.join(b'\0' + START + (silent(u) if u[0] & 31 == 7 else u) for u in units(data))


def hevc_frames(data):
    """The access units of an HEVC stream: each from its first unit that isn't a slice, or a slice
    that starts a picture."""
    frames, sliced = [[]], False
    for unit in units(data):
        kind = unit[0] >> 1 & 63
        if sliced and (32 <= kind < 40 or kind < 32 and unit[2] & 0x80):
            frames.append([])
            sliced = False
        frames[-1].append(unit)
        sliced |= kind < 32
    return frames


if __name__ == '__main__':
    frames, extra = load('shown/h264.wmv')
    frames = [(without_vui(d), t, k) for d, t, k in frames]
    save('shown/h264-silent.wmv', 'shown/h264.wmv', frames, without_vui(extra))

    # The bit after the bit rate, a one and the buffer size of the sequence extension.
    def low_delay(data):
        at = data.find(START + b'\xb5\x14')
        return data if at < 0 else data[:at + 9] + bytes([data[at + 9] | 0x80]) + data[at + 10:]
    frames, extra = load('shown/mpeg2-none.wmv')
    frames = [(low_delay(d), t, k) for d, t, k in frames]
    save('shown/mpeg2-low-delay.wmv', 'shown/mpeg2-none.wmv', frames, extra)

    with open('shown/hevc.h265', 'rb') as f:
        pictures = hevc_frames(f.read())
    whole = [b''.join(b'\0' + START + u for u in p) for p in pictures]
    keys = [any(16 <= u[0] >> 1 & 63 <= 23 for u in p) for p in pictures]
    frames = [(d, n * 40, k) for n, (d, k) in enumerate(zip(whole, keys))]
    save('shown/hevc.wmv', 'shown/h264.wmv', frames, b'', b'HEVC')

    frames, extra = load('vc1-advanced.wmv')
    code = START + b'\x0d'
    frames = [(d[d.index(code) + 4:], t, k) for d, t, k in frames]
    save('shown/vc1-bare.wmv', 'vc1-advanced.wmv', frames, extra)
