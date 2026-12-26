"""Rewrites a transport stream of field-coded MPEG-2 video with each picture in a PES packet of its
own, the second field of each frame timed half a frame after the first, or not timed at all:
split_fields.py IN OUT timed|untimed"""
import sys

def stamp(kind, t):
    return bytes([kind << 4 | t >> 29 & 14 | 1, t >> 22 & 255, t >> 14 & 254 | 1, t >> 7 & 255, t << 1 & 254 | 1])

data = open(sys.argv[1], "rb").read()
timed = sys.argv[3] == "timed"
packets = [data[i : i + 188] for i in range(0, len(data), 188)]
out, pes, counter = [], None, 0

def flush():
    """Writes the PES packet gathered as one for each picture in it."""
    global pes, counter
    if pes is None:
        return
    body = pes[9 + pes[8] :]
    flags = pes[7] >> 6
    times = [pes[9 + 5 * i : 14 + 5 * i] for i in range(2 if flags == 3 else 1)]
    pts, dts = [((t[0] & 14) << 29 | t[1] << 22 | (t[2] & 254) << 14 | t[3] << 7 | t[4] >> 1) for t in (times * 2)[:2]]
    second = body.find(b"\0\0\1\0", body.find(b"\0\0\1\0") + 4)
    parts = [(body, 0)] if second < 0 else [(body[:second], 0), (body[second:], 1800)]
    for part, later in parts:
        if later and not timed:
            header = b"\x80\x00\x00"
        else:
            header = b"\x80\xc0\x0a" + stamp(3, pts + later) + stamp(1, dts + later)
        left = b"\0\0\1\xe0\0\0" + header + part
        first = True
        while left:
            take = left[:184]
            left = left[184:]
            stuffing = 184 - len(take)
            field = b"" if not stuffing else bytes([stuffing - 1]) + (b"\0" + b"\xff" * (stuffing - 2) if stuffing > 1 else b"")
            out.append(bytes([0x47, 0x40 * first | 1, 0, (0x30 if stuffing else 0x10) | counter]) + field + take)
            counter = (counter + 1) % 16
            first = False
    pes = None

for p in packets:
    if (p[1] & 31) << 8 | p[2] != 0x100:
        out.append(p)
        continue
    at = 4 + (1 + p[4] if p[3] & 0x20 else 0)
    if p[1] & 0x40:
        flush()
        pes = b""
    pes += p[at:]
flush()
open(sys.argv[2], "wb").write(b"".join(out))
