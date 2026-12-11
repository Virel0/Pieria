"""Puts `pgs.sup`'s display sets into a Blu-ray transport stream, `pgs.m2ts` (ITU-T H.222.0
with a 4-byte prefix before each packet): one PES packet a display set, stream type 0x90, and
the program's registration descriptor naming HDMV, as Blu-ray discs have it. make.sh runs it."""
import struct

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

def packets(pid, payload, counter):
    out, first = [], True
    while payload or first:
        head = bytearray(struct.pack('>BHB', 0x47, (0x4000 if first else 0) | pid, 0x10 | (counter[pid] & 15)))
        counter[pid] += 1
        chunk, payload = payload[:184], payload[184:]
        pad = 184 - len(chunk)
        adapt = b'' if not pad else b'\x00' if pad == 1 else bytes([pad - 1, 0]) + b'\xff' * (pad - 2)
        if adapt:
            head[3] |= 0x20
        out.append(bytes(head) + adapt + chunk)
        first = False
    return out

def pes(pts, data):
    stamp = bytes([0x21 | (pts >> 29) & 0x0E, (pts >> 22) & 255, (pts >> 14) & 0xFE | 1, (pts >> 7) & 255, (pts << 1) & 0xFE | 1])
    body = bytes([0x84, 0x80, 5]) + stamp + data
    return b'\x00\x00\x01\xbd' + struct.pack('>H', len(body)) + body

sup = open('pgs.sup', 'rb').read()
sets, current, i = [], None, 0
while i < len(sup):
    pts, kind, size = struct.unpack('>I', sup[i + 2:i + 6])[0], sup[i + 10], struct.unpack('>H', sup[i + 11:i + 13])[0]
    if current is None:
        current = [pts, bytearray()]
    current[1] += sup[i + 10:i + 13 + size]
    i += 13 + size
    if kind == 0x80:
        sets.append(current)
        current = None
pid, counter = 0x1200, {0: 0, 0x100: 0, 0x1200: 0}
pat = section(0, struct.pack('>HH', 1, 0xE100))
hdmv = bytes([0x05, 4]) + b'HDMV'
pmt = section(2, struct.pack('>HH', 0xE000 | pid, 0xF000 | len(hdmv)) + hdmv + struct.pack('>BHH', 0x90, 0xE000 | pid, 0xF000))
out = packets(0, b'\x00' + pat, counter) + packets(0x100, b'\x00' + pmt, counter)
for pts, data in sets:
    out += packets(pid, pes(pts, bytes(data)), counter)
with open('pgs.m2ts', 'wb') as f:
    f.write(b''.join((k * 300).to_bytes(4, 'big') + p for k, p in enumerate(out)))
