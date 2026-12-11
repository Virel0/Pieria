"""Builds a VobSub pair (.idx and .sub) in the folder given, from the community description of
DVD sub-pictures: sub-picture units in MPEG program stream packets, and the index of their
times and places. make.sh runs it, and has ffmpeg copy the result into Matroska."""
import struct
import sys

def codes(row, to_end=False):
    """A line's nibbles: runs of 1 to 3, 4 to 15, 16 to 63 and 64 to 255 pixels, and with
    `to_end` the last run as a 16-bit code of length 0 (to the line's end)."""
    end = len(row)
    if to_end:
        while end > 0 and row[end - 1] == row[-1]:
            end -= 1
    out, i = [], 0
    while i < end:
        value, n = row[i], 1
        while i + n < end and row[i + n] == value and n < 255:
            n += 1
        code, size = (n << 2) | value, 1 if n < 4 else 2 if n < 16 else 3 if n < 64 else 4
        out += [(code >> (4 * k)) & 15 for k in reversed(range(size))]
        i += n
    if to_end:
        out += [0, 0, 0, row[-1]]
    return out + [0] * (len(out) % 2)

def field(rows, to_end):
    nibbles = [n for row in rows for n in codes(row, to_end)]
    return bytes((nibbles[k] << 4) | nibbles[k + 1] for k in range(0, len(nibbles), 2))

def unit(rows, x, y, sequences, colours=(0, 1, 2, 3), contrast=(0, 15, 15, 15), to_end=False):
    """A sub-picture unit: `sequences` are (delay in 1024ths of the 90 kHz clock, commands)."""
    top, bottom = field(rows[0::2], to_end), field(rows[1::2], to_end)
    right, low = x + len(rows[0]) - 1, y + len(rows) - 1
    bodies = []
    for delay, commands in sequences:
        body = bytearray()
        for c in commands:
            if c == 'setup':
                body += b'\x03' + bytes([colours[3] << 4 | colours[2], colours[1] << 4 | colours[0]])
                body += b'\x04' + bytes([contrast[3] << 4 | contrast[2], contrast[1] << 4 | contrast[0]])
                body += b'\x05' + bytes([x >> 4, (x & 15) << 4 | right >> 8, right & 255,
                                         y >> 4, (y & 15) << 4 | low >> 8, low & 255])
                body += b'\x06' + struct.pack('>HH', 4, 4 + len(top))
            elif c == 'colcon':
                # One band of lines 0 to 10 with one column change, and the end marker.
                body += b'\x07' + struct.pack('>H', 16) + bytes([0, 0, 0x10, 10]) + struct.pack('>HHH', 0, 0x1234, 0xFFFF) + b'\x0f\xff\xff\xff'
            else:
                body += {'forced': b'\x00', 'start': b'\x01', 'stop': b'\x02'}[c]
        bodies.append((delay, bytes(body) + b'\xff'))
    controls_at = 4 + len(top) + len(bottom)
    starts, at = [], controls_at
    for _, body in bodies:
        starts.append(at)
        at += 4 + len(body)
    controls = b''.join(struct.pack('>HH', delay, starts[min(k + 1, len(starts) - 1)]) + body
                        for k, (delay, body) in enumerate(bodies))
    return struct.pack('>HH', at, controls_at) + top + bottom + controls

def ps_packet(pts, payload):
    """An MPEG-2 program stream pack and a private stream 1 PES packet, substream 0x20."""
    scr = max(0, pts - 9000)
    pack = b'\x00\x00\x01\xba' + bytes([0x44 | (scr >> 27) & 0x38 | (scr >> 28) & 3, (scr >> 20) & 255,
                                        (scr >> 12) & 0xF8 | 4 | (scr >> 13) & 3, (scr >> 5) & 255,
                                        (scr << 3) & 0xF8 | 4, 1, 0x01, 0x89, 0xC3, 0xF8])
    stamp = bytes([0x21 | (pts >> 29) & 0x0E, (pts >> 22) & 255, (pts >> 14) & 0xFE | 1, (pts >> 7) & 255, (pts << 1) & 0xFE | 1])
    body = bytes([0x81, 0x80, 5]) + stamp + b'\x20' + payload
    return pack + b'\x00\x00\x01\xbd' + struct.pack('>H', len(body)) + body

def picture(width, height, step):
    return [[0 if y == 0 or y == height - 1 else (x // step + y // 2) % 4 for x in range(width)] for y in range(height)]

palette = [0x000000, 0xffffff, 0x202020, 0xe03030, 0x30e030, 0x3030e0, 0x808080, 0xf0f000,
           0x00f0f0, 0xf000f0, 0x406080, 0x806040, 0x123456, 0x654321, 0xaaaaaa, 0x555555]
units = [
    # Shown at once, stopped after 130 units (1.479 s).
    (1000, unit(picture(100, 20, 3), 40, 400, [(0, ['setup', 'start']), (130, ['stop'])])),
    # Set up at once, a forced start after 44 units, stopped at 200; other colours and contrasts.
    (3000, unit(picture(300, 30, 4), 200, 380, [(0, ['setup']), (44, ['forced']), (200, ['stop'])],
                colours=(0, 3, 6, 9), contrast=(0, 8, 15, 4))),
    # Runs to the lines' ends, colour changes (passed over), stopped after 50 units.
    (6000, unit(picture(64, 16, 5), 10, 10, [(0, ['setup', 'colcon', 'start']), (50, ['stop'])],
                colours=(1, 7, 14, 15), contrast=(3, 15, 9, 15), to_end=True)),
    # Started after 10 units and stopped after 90.
    (8000, unit(picture(130, 12, 6), 500, 450, [(10, ['setup', 'start']), (90, ['stop'])])),
    # Never stopped: shown until the next picture or the track's end.
    (10000, unit(picture(80, 10, 3), 300, 500, [(0, ['setup', 'start'])])),
]
folder = sys.argv[1]
sub = bytearray()
index = ['# VobSub index file, v7 (do not modify this line!)', 'size: 720x576',
         'palette: ' + ', '.join('%06x' % c for c in palette), '', 'id: en, index: 0']
for ms, data in units:
    index.append('timestamp: %02d:%02d:%02d:%03d, filepos: %09x'
                 % (ms // 3600000, ms // 60000 % 60, ms // 1000 % 60, ms % 1000, len(sub)))
    sub += ps_packet(ms * 90, data)
with open(folder + '/vobsub.sub', 'wb') as f:
    f.write(sub)
with open(folder + '/vobsub.idx', 'w') as f:
    f.write('\n'.join(index) + '\n')
