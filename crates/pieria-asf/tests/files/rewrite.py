"""Writes files of this folder again in ways ffmpeg doesn't, for the tests: other objects in the
header and around the data, other widths and orders of the data packets' fields, packets of several
sizes, several frames to a payload, and audio whose bytes are stored in another order. Each holds
the frames of the file it's made from, or one stream's. make.sh runs it, then asks ffprobe what it
reads: docs/observations/asf.md says which layouts these are."""

import struct
from collections import namedtuple

HEADER = bytes.fromhex('3026b2758e66cf11a6d900aa0062ce6c')
DATA = bytes.fromhex('3626b2758e66cf11a6d900aa0062ce6c')
FILE = bytes.fromhex('a1dcab8c47a9cf118ee400c00c205365')
MORE = bytes.fromhex('b503bf5f2ea9cf118ee300c00c205365')
STREAM = bytes.fromhex('9107dcb7b7a9cf118ee600c00c205365')
DETAILS = bytes.fromhex('cba5e61472c632438399a96952065b5a')

# A payload of ffmpeg's, or one to write.
Part = namedtuple('Part', 'stream frame offset size time data')


def num(value, width):
    return value.to_bytes(width, 'little') if width else b''


def field(data, at, width):
    return int.from_bytes(data[at:at + width], 'little')


def thing(name, content):
    """An object of the identifier `name`."""
    return name + num(24 + len(content), 8) + content


def made_up(n):
    """An object no program knows, of an identifier and size of its own."""
    return thing(bytes((n * 37 + k * 11) & 255 for k in range(16)), bytes(range(n)))


def things(data):
    """The objects `data` holds: each one's identifier and content."""
    at = 0
    while at < len(data):
        size = field(data, at + 16, 8)
        yield data[at:at + 16], data[at + 24:at + size]
        at += size


def parts(data, size):
    """The payloads of the data packets of `size` bytes in `data`, as ffmpeg lays them out."""
    for start in range(0, len(data), size):
        layout, at = data[start + 3], start + 5
        width = {0: 0, 8: 1, 16: 2}[layout & 0x18]
        end = start + size - field(data, at, width)
        at += width + 6
        count = 1
        if layout & 1:
            count = data[at] & 63
            at += 1
        for _ in range(count):
            stream, frame, offset, _, whole, time = struct.unpack_from('<BBIBII', data, at)
            at += 15
            length = end - at
            if layout & 1:
                length = field(data, at, 2)
                at += 2
            yield Part(stream, frame, offset, whole, time, data[at:at + length])
            at += length


def read(name):
    """The header's objects, the frames in the order they start, and what follows the packets."""
    (_, header), (_, data), *rest = things(open(name, 'rb').read())
    header = list(things(header[6:]))
    size = field(dict(header)[FILE], 72, 4)
    frames, held = [], {}
    for p in parts(data[26:], size):
        if p.offset == 0:
            held[p.stream] = len(frames)
            frames.append(p)
        else:
            whole = frames[held[p.stream]]
            assert (whole.frame, len(whole.data)) == (p.frame, p.offset)
            frames[held[p.stream]] = whole._replace(data=whole.data + p.data)
    assert all(len(f.data) == f.size for f in frames)
    return header, frames, b''.join(thing(*r) for r in rest)


def write(name, header, packets, sizes, before=b'', after=b''):
    """Writes the file, `sizes` the least and most a packet takes."""
    def build(size):
        content = b''
        for kind, body in header:
            if kind == FILE:
                body = bytearray(body)
                struct.pack_into('<Q', body, 16, size)
                struct.pack_into('<Q', body, 32, len(packets))
                struct.pack_into('<II', body, 68, *sizes)
            content += thing(kind, bytes(body))
        head = thing(HEADER, num(len(header), 4) + b'\x01\x02' + content)
        data = thing(DATA, bytes(16) + num(len(packets), 8) + b'\x01\x01' + b''.join(packets))
        return head + before + data + after
    with open(name, 'wb') as f:
        f.write(build(len(build(0))))


# The widths of a packet's fields, by name: its own size, one nobody reads, the unused bytes'
# number, a payload's frame number, offset and count of the bytes that follow, its data's size.
Widths = namedtuple('Widths', 'size other unused frame offset extra length')
BITS = {0: 0, 1: 1, 2: 2, 4: 3}


def packet(payloads, w, size, start=b'\x82\0\0', least=0):
    """A packet of `size` bytes; with no width for their sizes, of one payload it doesn't count.
    A payload is a stream, frame number, offset, count, the bytes the count is of, and the data."""
    body = b''
    for stream, frame, offset, count, extra, data in payloads:
        body += bytes([stream]) + num(frame & (1 << 8 * w.frame) - 1, w.frame)
        body += num(offset, w.offset) + num(count, w.extra) + extra
        body += num(len(data), w.length) + data
    counted = b'' if not w.length else num(BITS[w.length] << 6 | len(payloads), 1)
    layout = bool(counted) | BITS[w.other] << 1 | BITS[w.unused] << 3 | BITS[w.size] << 5
    widths = BITS[w.extra] | BITS[w.offset] << 2 | BITS[w.frame] << 4 | 0x40
    head = start + bytes([layout, widths]) + num(size, w.size) + num(0x33, w.other)
    unused = size - len(head) - w.unused - 6 - len(counted) - len(body)
    assert unused >= 0 and (w.unused or not unused)
    whole = head + num(unused, w.unused) + bytes(6) + counted + body + bytes(unused)
    return whole + bytes(max(0, least - size))


def split(frames, room, most):
    """The frames in parts, for packets of at most `room` bytes of them and `most` parts."""
    packet, left = [], room
    for f in frames:
        at = 0
        while at < f.size:
            if left == 0 or len(packet) == most:
                yield packet
                packet, left = [], room
            data = f.data[at:at + left]
            packet.append(f._replace(offset=at, data=data))
            at, left = at + len(data), left - len(data)
    yield packet


def described(p, more=0):
    """A payload of the part `p`, its frame's size and time followed by `more` other bytes."""
    extra = num(p.size, 4) + num(p.time, 4) + bytes(range(more))
    return p.stream, p.frame, p.offset, len(extra), extra, p.data


def objects():
    """Made-up objects wherever one can be, and a stream described inside its details, after the
    two lists they can hold."""
    header, frames, after = read('wmv1-mp3-ac3.wmv')
    streams = {body[48]: body for kind, body in header if kind == STREAM}
    out = []
    for n, (kind, body) in enumerate(header):
        out.append(made_up(n))
        if kind == MORE:
            inner = b''
            for name, content in things(body[22:]):
                if name == DETAILS:
                    lists = num(7, 2) + num(4, 2) + b'n\0m\0' + bytes(18) + num(3, 4) + b'abc'
                    content = content[:60] + num(1, 2) + num(1, 2) + lists
                    content += made_up(5) + thing(STREAM, streams.pop(content[48]))
                inner += made_up(3) + thing(name, content)
            body = body[:18] + num(len(inner), 4) + inner
        if kind != STREAM or body[48] in streams:
            out.append(thing(kind, body))
    out.append(made_up(9))
    w = Widths(0, 0, 2, 1, 4, 1, 2)
    packets = [packet([described(p) for p in ps], w, 1000) for ps in split(frames, 800, 6)]
    header = [next(things(o)) for o in out]
    write('objects.wmv', header, packets, (1000, 1000), made_up(30), made_up(40) + after + made_up(0))


def widths():
    """Every width of every field, a combination to a packet, in packets of several sizes; parts
    of a frame that leave its size out or come before the one they follow."""
    header, frames, _ = read('msmpeg4-wmav1.wmv')
    parted = list(split(frames, 300, 4))
    packets = []
    for n, ps in enumerate(parted):
        w = Widths((2, 4)[n % 2], (0, 1, 2, 4)[n // 2 % 4], (1, 2, 4)[n % 3], (1, 2, 4)[n // 3 % 3],
                   (2, 4)[n // 2 % 2], (1, 2, 4)[n // 4 % 3], (1, 2, 4)[n // 5 % 3])
        # One byte holds neither a longer part's size nor the number of more unused bytes.
        if max(len(p.data) for p in ps) > 255:
            w = w._replace(length=max(w.length, 2))
        if sum(len(p.data) for p in ps) < 280:
            w = w._replace(unused=max(w.unused, 2))
        payloads = [described(p, n % 5) for p in ps]
        payloads = [(*p[:3], 0, b'', p[5]) if p[2] and n % 2 else p for p in payloads]
        packets.append(packet(payloads, w, 450 + n % 7 * 5, least=460))
    write('widths.wmv', header, packets, (460, 480))


def alone():
    """Packets without a start or a count, of one payload each, and frames in small parts, those
    after the first the wrong way round."""
    header, frames, _ = read('msmpeg4-wmav1.wmv')
    w = Widths(0, 0, 1, 1, 4, 1, 0)
    packets = []
    for f in frames:
        parts = [p for ps in split([f], 150, 1) for p in ps]
        for p in parts[:1] + parts[:0:-1]:
            packets.append(packet([described(p)], w, 200, start=b''))
    write('alone.wmv', header, packets, (200, 200))


def several():
    """Several frames to a payload, each after its size, and the time from one to the next."""
    header, frames, _ = read('mp3.wma')
    w = Widths(0, 0, 2, 1, 4, 1, 2)
    packets = []
    for n in range(0, len(frames), 4):
        group = frames[n:n + 4]
        data = b''.join(bytes([f.size]) + f.data for f in group)
        payload = group[0].stream, n // 4, group[0].time, 1, bytes([26]), data
        packets.append(packet([payload], w, 600))
    write('several.wma', header, packets, (600, 600))


def spread():
    """AC-3 whose frames are each stored as rows, the pieces of a column next to each other when
    it's read."""
    rows, piece = 4, 16
    header, frames, _ = read('wmv1-mp3-ac3.wmv')
    number = [body[48] for kind, body in header if kind == STREAM][-1]
    frames = [f for f in frames if f.stream & 127 == number]
    size = frames[0].size
    row = size // rows
    out = []
    for kind, body in header:
        if kind == STREAM:
            if body[48] != number:
                continue
            body = body[:-8] + bytes([rows]) + num(row, 2) + num(piece, 2) + body[-3:]
        out.append((kind, body))
    stored = []
    for f in frames:
        pieces = [f.data[at:at + piece] for at in range(0, size, piece)]
        stored.append(f._replace(data=b''.join(p for r in range(rows) for p in pieces[r::rows])))
    w = Widths(0, 0, 2, 1, 4, 1, 2)
    packets = [packet([described(p) for p in ps], w, 700) for ps in split(stored, 600, 4)]
    write('spread.wma', out, packets, (700, 700))


if __name__ == '__main__':
    for make in (objects, widths, alone, several, spread):
        make()
