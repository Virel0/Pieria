"""Builds the DVB subtitle test streams (ETSI EN 300 743) in MPEG transport streams (ITU-T
H.222.0), so that every pixel code form, CLUT form and page state appears. make.sh runs it."""
import struct
import zlib

# MPEG-TS: one program, one PES stream.

def crc32_mpeg2(data):
    crc = 0xFFFFFFFF
    for b in data:
        crc ^= b << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04C11DB7) & 0xFFFFFFFF if crc & 0x80000000 else (crc << 1) & 0xFFFFFFFF
    return crc

def section(table_id, body):
    sec = bytes([table_id]) + struct.pack('>HHBBB', 0xB000 | (len(body) + 9), 1, 0xC1, 0, 0) + body
    return sec + struct.pack('>I', crc32_mpeg2(sec))

def packets(pid, payload, counter, pcr=None):
    out, first = [], True
    while payload or first:
        head = bytearray(struct.pack('>BHB', 0x47, (0x4000 if first else 0) | pid, 0x10 | (counter[pid] & 15)))
        counter[pid] += 1
        adapt = b''
        if first and pcr is not None:
            adapt = bytes([7, 0x10]) + struct.pack('>IH', (pcr >> 1) & 0xFFFFFFFF, ((pcr & 1) << 15) | 0x7E00)
        room = 184 - len(adapt)
        chunk, payload = payload[:room], payload[room:]
        pad = room - len(chunk)
        if adapt:
            adapt = bytes([adapt[0] + pad]) + adapt[1:] + b'\xff' * pad
        elif pad == 1:
            adapt = b'\x00'
        elif pad:
            adapt = bytes([pad - 1, 0]) + b'\xff' * (pad - 2)
        if adapt:
            head[3] |= 0x20
        out.append(bytes(head) + adapt + chunk)
        first = False
    return b''.join(out)

def pes(pts, data):
    p = pts
    stamp = bytes([0x21 | ((p >> 29) & 0x0E), (p >> 22) & 0xFF, ((p >> 14) & 0xFE) | 1, (p >> 7) & 0xFF, ((p << 1) & 0xFE) | 1])
    body = bytes([0x84, 0x80, 5]) + stamp + data
    return b'\x00\x00\x01\xbd' + struct.pack('>H', len(body)) + body

def transport_stream(descriptor, units, pid=0x100):
    counter = {0: 0, 0x1000: 0, pid: 0}
    pat = section(0, struct.pack('>HH', 1, 0xF000))
    es = struct.pack('>BHH', 0x06, 0xE000 | pid, 0xF000 | len(descriptor)) + descriptor
    pmt = section(2, struct.pack('>HH', 0xE000 | pid, 0xF000) + es)
    out = bytearray()
    for i, (ms, data) in enumerate(units):
        if i % 4 == 0:
            out += packets(0, b'\x00' + pat, counter) + packets(0x1000, b'\x00' + pmt, counter)
        out += packets(pid, pes(ms * 90, data), counter, pcr=max(0, ms - 100) * 90)
    return bytes(out)

# Pixel code strings, each code form in turn.

class Bits:
    def __init__(self):
        self.bits = []
    def put(self, value, n):
        self.bits += [(value >> (n - 1 - i)) & 1 for i in range(n)]
    def bytes(self):
        while len(self.bits) % 8:
            self.bits.append(0)
        return bytes(int(''.join(map(str, self.bits[i:i + 8])), 2) for i in range(0, len(self.bits), 8))

def runs(row):
    out, i = [], 0
    while i < len(row):
        n = 1
        while i + n < len(row) and row[i + n] == row[i]:
            n += 1
        out.append((row[i], n))
        i += n
    return out

def two_bit(b, row):
    for c, n in runs(row):
        while n:
            if c != 0 and n < 3:
                b.put(c, 2); n -= 1
            elif c == 0 and n == 1:
                b.put(0, 2); b.put(0, 1); b.put(1, 1); n -= 1
            elif c == 0 and n == 2:
                b.put(0, 2); b.put(0, 2); b.put(1, 2); n -= 2
            elif n <= 10:
                b.put(0, 2); b.put(1, 1); b.put(n - 3, 3); b.put(c, 2); n = 0
            elif n < 12:
                b.put(0, 2); b.put(1, 1); b.put(7, 3); b.put(c, 2); n -= 10
            elif n <= 27:
                b.put(0, 2); b.put(0, 2); b.put(2, 2); b.put(n - 12, 4); b.put(c, 2); n = 0
            else:
                k = min(n, 284)
                b.put(0, 2); b.put(0, 2); b.put(3, 2); b.put(k - 29, 8); b.put(c, 2); n -= k
    b.put(0, 2); b.put(0, 2); b.put(0, 2)

def four_bit(b, row):
    for c, n in runs(row):
        while n:
            if c != 0 and n < 4:
                b.put(c, 4); n -= 1
            elif c == 0 and n <= 2:
                b.put(0, 4); b.put(1, 1); b.put(1, 1); b.put(n - 1, 2); n = 0
            elif c == 0 and n <= 9:
                b.put(0, 4); b.put(0, 1); b.put(n - 2, 3); n = 0
            elif n <= 7:
                b.put(0, 4); b.put(1, 1); b.put(0, 1); b.put(n - 4, 2); b.put(c, 4); n = 0
            elif n == 8:
                b.put(0, 4); b.put(1, 1); b.put(0, 1); b.put(3, 2); b.put(c, 4); n -= 7
            elif n <= 24:
                b.put(0, 4); b.put(1, 1); b.put(1, 1); b.put(2, 2); b.put(n - 9, 4); b.put(c, 4); n = 0
            else:
                k = min(n, 280)
                b.put(0, 4); b.put(1, 1); b.put(1, 1); b.put(3, 2); b.put(k - 25, 8); b.put(c, 4); n -= k
    b.put(0, 4); b.put(0, 1); b.put(0, 3)

def eight_bit(b, row):
    for c, n in runs(row):
        while n:
            if c != 0 and n < 3:
                b.put(c, 8); n -= 1
            elif c == 0:
                k = min(n, 127); b.put(0, 8); b.put(0, 1); b.put(k, 7); n -= k
            else:
                k = min(n, 127)
                if k < 3:
                    b.put(c, 8); n -= 1
                else:
                    b.put(0, 8); b.put(1, 1); b.put(k, 7); b.put(c, 8); n -= k
    b.put(0, 8); b.put(0, 1); b.put(0, 7)

def field(rows, depths, maps=()):
    out = bytearray()
    for kind, data in maps:
        out += bytes([kind]) + data
    for row, depth in zip(rows, depths):
        b = Bits()
        {2: two_bit, 4: four_bit, 8: eight_bit}[depth](b, row)
        out += bytes([{2: 0x10, 4: 0x11, 8: 0x12}[depth]]) + b.bytes() + b'\xf0'
    return bytes(out)

def fields(rows, depths, maps=()):
    return field(rows[0::2], depths[0::2], maps), field(rows[1::2], depths[1::2], maps)

def picture(width, height, f):
    return [[f(x, y) for x in range(width)] for y in range(height)]

# Segments.

def seg(kind, body, page=1):
    return bytes([0x0F, kind]) + struct.pack('>HH', page, len(body)) + body

def dds(width, height, window=None, version=0):
    body = bytes([(version << 4) | (0x08 if window else 0)]) + struct.pack('>HH', width - 1, height - 1)
    return body + (struct.pack('>HHHH', *window) if window else b'')

def pcs(time_out, version, state, regions):
    return bytes([time_out, (version << 4) | (state << 2) | 3]) + b''.join(
        struct.pack('>BBHH', rid, 0xFF, x, y) for rid, x, y in regions)

def rcs(rid, version, fill, width, height, depth, clut, background, objects):
    level = {2: 1, 4: 2, 8: 3}[depth]
    code = {8: (background, 0, 0), 4: (0, background, 0), 2: (0, 0, background)}[depth]
    body = struct.pack('>BBHHBBBB', rid, (version << 4) | (8 if fill else 0) | 7, width, height,
                       (level << 5) | (level << 2) | 3, clut, code[0], (code[1] << 4) | (code[2] << 2) | 3)
    return body + b''.join(struct.pack('>HHH', oid, x, 0xF000 | y) for oid, x, y in objects)

def cds(clut, version, entries):
    body = bytes([clut, (version << 4) | 0xF])
    for entry, tables, full, y, cr, cb, t in entries:
        flags = sum({2: 0x80, 4: 0x40, 8: 0x20}[d] for d in tables) | 0x1E | int(full)
        if full:
            body += bytes([entry, flags, y, cr, cb, t])
        else:
            packed = (y >> 2) << 10 | (cr >> 4) << 6 | (cb >> 4) << 2 | t >> 6
            body += bytes([entry, flags]) + struct.pack('>H', packed)
    return body

def ods(oid, top, bottom, keep_one=False):
    body = struct.pack('>HBHH', oid, 1 | (2 if keep_one else 0), len(top), len(bottom)) + top + bottom
    return body + (b'\x00' if (len(top) + len(bottom)) % 2 == 0 else b'')

def ods_progressive(oid, rows):
    # Each row after PNG's "sub" filter (type 1), compressed with zlib.
    raw = b''.join(b'\x01' + bytes((r[i] - (r[i - 1] if i else 0)) & 255 for i in range(len(r))) for r in rows)
    data = zlib.compress(raw)
    return struct.pack('>HBHHH', oid, 0x09, len(rows[0]), len(rows), len(data)) + data

def display_set(segments, page=1):
    return b'\x20\x00' + b''.join(seg(k, b, page) for k, b in segments) + seg(0x80, b'', page) + b'\xff'

def descriptor(language, kind, page):
    return bytes([0x59, 8]) + language + bytes([kind]) + struct.pack('>HH', page, page)

# dvb.ts: what ffmpeg's decoder also does, on a 720 x 576 display without a display definition.
o0 = picture(160, 20, lambda x, y: (x // 10 + y) % 16 if y % 4 else (x // 7) % 4)
o1 = picture(256, 24, lambda x, y: x if y < 12 else ((x // 8) % 4 if y < 18 else (x // 16) % 16))
o2 = picture(120, 16, lambda x, y: (x // 5 + y) % 4)
o3 = picture(60, 10, lambda x, y: 1 + (x // 6) % 15)
o5 = picture(160, 10, lambda x, y: x // 10)
o6 = picture(40, 10, lambda x, y: x // 10)
clut0 = [(1, [4], True, 235, 128, 128, 0), (2, [4], True, 16, 128, 128, 0), (3, [4], False, 81, 240, 90, 64),
         (4, [4], False, 145, 54, 34, 128), (5, [4], True, 41, 110, 240, 200), (6, [4], True, 0, 0, 0, 0),
         (7, [4], True, 170, 165, 166, 30), (15, [4], True, 120, 100, 200, 0)]
clut2 = [(1, [2], True, 200, 140, 100, 0), (2, [2], False, 60, 128, 128, 0), (3, [2], True, 30, 200, 60, 100)]
units = [
    # A mode change: a 4-bit region on its own CLUT with 2-bit lines through a redefined map
    # table; an 8-bit region showing all 256 default entries, and 2- and 4-bit lines through the
    # default maps; a 2-bit region. Each with five seconds' time-out.
    (1000, display_set([
        (0x10, pcs(5, 0, 2, [(0, 40, 400), (1, 300, 450), (2, 500, 520)])),
        (0x11, rcs(0, 0, True, 200, 30, 4, 0, 3, [(0, 10, 4)])),
        (0x11, rcs(1, 0, False, 280, 24, 8, 1, 0, [(1, 0, 0)])),
        (0x11, rcs(2, 0, True, 130, 20, 2, 2, 2, [(2, 4, 2)])),
        (0x12, cds(0, 0, clut0)), (0x12, cds(2, 0, clut2)), (0x12, cds(1, 0, [(0, [8], True, 0, 0, 0, 0)])),
        (0x13, ods(0, *fields(o0, [2 if y % 4 == 0 else 4 for y in range(20)], [(0x20, bytes([0x1F, 0x5A]))]))),
        (0x13, ods(1, *fields(o1, [8] * 12 + [2] * 6 + [4] * 6))),
        (0x13, ods(2, *fields(o2, [2] * 16))),
    ])),
    # A page update: the 8-bit region alone, moved, and a CLUT entry changed.
    (2500, display_set([(0x10, pcs(5, 1, 0, [(1, 100, 300)])), (0x12, cds(0, 1, [(1, [4], True, 90, 200, 50, 0)]))])),
    # The first region again, a new object drawn over it from a top field alone.
    (3500, display_set([
        (0x10, pcs(5, 2, 0, [(0, 40, 400)])),
        (0x11, rcs(0, 1, False, 200, 30, 4, 0, 3, [(3, 120, 15)])),
        (0x13, ods(3, field(o3[0::2], [4] * 5), b'')),
    ])),
    # An acquisition point showing nothing.
    (5000, display_set([(0x10, pcs(5, 3, 1, []))])),
    # A new epoch with a two-second time-out: the default 4- and 2-bit CLUTs' entries.
    (7000, display_set([
        (0x10, pcs(2, 0, 2, [(4, 50, 100), (5, 50, 200)])),
        (0x11, rcs(4, 0, False, 160, 10, 4, 3, 0, [(5, 0, 0)])),
        (0x11, rcs(5, 0, False, 40, 10, 2, 3, 0, [(6, 0, 0)])),
        (0x12, cds(3, 0, [(0, [2, 4], True, 0, 0, 0, 0)])),
        (0x13, ods(5, *fields(o5, [4] * 10))), (0x13, ods(6, *fields(o6, [2] * 10))),
    ])),
    # A clear page without a time-out.
    (12000, display_set([(0x10, pcs(0, 1, 0, []))])),
]
with open('dvb.ts', 'wb') as f:
    f.write(transport_stream(descriptor(b'eng', 0x10, 1), units))

# dvb-hd.ts: an HD display with a window, redefined 2-to-8 and 4-to-8 map tables, a filled
# region without objects, the non-modifying colour, 4- and 8-bit lines in a 2-bit region,
# and a progressive object; ffmpeg does only the first two of those.
o7 = picture(200, 12, lambda x, y: (x // 10) % 4 if y < 6 else (x // 4) % 16)
o8 = picture(90, 8, lambda x, y: (x * 3 + y * 11) % 256)
o9 = picture(120, 16, lambda x, y: (x // 5) % 4 if y < 6 else ((x * 7) % 16 if y < 11 else (x * 37) % 256))
clut9 = [(e, [8], True, 40 + (e * 3) % 190, 100 + e % 50, 140 - e % 40, (e * 7) % 200) for e in range(1, 256, 3)]
units = [
    (1000, display_set([
        (0x14, dds(1920, 1080, (600, 1319, 400, 975))),
        (0x10, pcs(10, 0, 2, [(7, 20, 30), (8, 20, 100), (9, 20, 150), (10, 20, 200)])),
        (0x11, rcs(7, 0, True, 220, 14, 8, 9, 0x10, [(9, 5, 1)])),
        (0x11, rcs(8, 0, True, 100, 10, 8, 9, 0x20, [])),
        (0x11, rcs(9, 0, False, 90, 8, 8, 9, 0, [(10, 0, 0)])),
        (0x11, rcs(10, 0, True, 130, 20, 2, 2, 2, [(11, 4, 2)])),
        (0x12, cds(9, 0, clut9)), (0x12, cds(2, 0, clut2)),
        (0x13, ods(9, *fields(o7, [2] * 6 + [4] * 6, [(0x21, bytes([0x10, 0x20, 0x30, 0x40])),
                                                      (0x22, bytes(range(100, 116)))]))),
        (0x13, ods_progressive(10, o8)),
        (0x13, ods(11, *fields(o9, [2] * 6 + [4] * 5 + [8] * 5), keep_one=True)),
    ], page=3)),
    (4000, display_set([(0x14, dds(1920, 1080, version=1)), (0x10, pcs(10, 1, 0, [(7, 20, 30)]))], page=3)),
]
with open('dvb-hd.ts', 'wb') as f:
    f.write(transport_stream(descriptor(b'deu', 0x14, 3), units))
