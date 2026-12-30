"""Names an ffmpeg-made Matroska file's MPEG-4 Part 2 track as files made from AVI name theirs:
V_MS/VFW/FOURCC, its private data a BITMAPINFOHEADER before the headers, its frames' timestamps in
decoding order. The 40 bytes that adds come
out of the Void before the segment's Info, so what comes after the Tracks stays where it was.

vfw_mpeg4.py IN.mkv OUT.mkv WIDTH HEIGHT"""

import struct
import sys
import zlib

SEEK_HEAD, INFO, TRACKS = b"\x11\x4d\x9b\x74", b"\x15\x49\xa9\x66", b"\x16\x54\xae\x6b"


def vint(data, at):
    """The element size at `at`, and where what it measures starts."""
    length = 9 - data[at].bit_length()
    return int.from_bytes(data[at : at + length], "big") & (1 << 7 * length) - 1, at + length


def in_decoding_order(data, at):
    """`data` with the timestamps of the blocks from the clusters at `at` on, sorted."""
    out, times, base = bytearray(data), [], 0
    while data[at : at + 4] == b"\x1f\x43\xb6\x75":
        size, at = vint(data, at + 4)
        end = at + size
        while at < end:
            name = data[at]
            size, body = vint(data, at + 1)
            if name == 0xE7:
                base = int.from_bytes(data[body : body + size], "big")
            elif name == 0xA3:
                when = body + 1
                times.append((base + int.from_bytes(data[when : when + 2], "big", signed=True), base, when))
            at = body + size
    for time, (_, base, when) in zip(sorted(t[0] for t in times), times):
        out[when : when + 2] = (time - base).to_bytes(2, "big", signed=True)
    return bytes(out)


def with_crc(body):
    """A master element's content that starts with a CRC-32 of the rest, with the right one."""
    assert body[:2] == b"\xbf\x84"
    return body[:2] + struct.pack("<I", zlib.crc32(body[6:])) + body[6:]


data = open(sys.argv[1], "rb").read()
width, height = int(sys.argv[3]), int(sys.argv[4])
seek_head = data.index(SEEK_HEAD)
seek_end = seek_head + 5 + (data[seek_head + 4] & 0x7F)
assert data[seek_end : seek_end + 2] == b"\xec\x01"
void = int.from_bytes(data[seek_end + 2 : seek_end + 9], "big")
info = seek_end + 9 + void
tracks = data.index(TRACKS, info)
size = int.from_bytes(data[tracks + 4 : tracks + 6], "big") & 0x3FFF
end = tracks + 6 + size

seeks = data[seek_head + 5 : seek_end]
for name in (INFO, TRACKS):
    at = seeks.index(name) + len(name) + 3
    seeks = seeks[:at] + bytes([seeks[at] - 40]) + seeks[at + 1 :]

body = data[tracks + 6 : end].replace(b"V_MPEG4/ISO/ASP", b"V_MS/VFW/FOURCC")
entry = body.index(b"\xae\x01") + 2
grown = int.from_bytes(body[entry : entry + 7], "big") + 40
body = body[:entry] + grown.to_bytes(7, "big") + body[entry + 7 :]
private = body.index(b"\x63\xa2") + 2
bitmap = struct.pack(
    "<IiiHH4sIiiII",
    *(40 + (body[private] & 0x7F), width, height, 1, 24, b"XVID", width * height * 3, 0, 0, 0, 0),
)
body = body[:private] + bytes([body[private] + 40]) + bitmap + body[private + 1 :]

out = data[: seek_head + 5] + with_crc(seeks)
out += b"\xec\x01" + (void - 40).to_bytes(7, "big") + bytes(void - 40) + data[info:tracks]
out += TRACKS + (0x4000 | size + 40).to_bytes(2, "big") + with_crc(body) + data[end:]
assert len(out) == len(data)
out = in_decoding_order(out, out.index(b"\x1f\x43\xb6\x75", end))
with open(sys.argv[2], "wb") as f:
    f.write(out)
