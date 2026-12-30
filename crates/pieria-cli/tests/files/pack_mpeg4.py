"""Packs an AVI file's MPEG-4 Part 2 frames as DivX does, which ffmpeg writes no more: a reference
frame and the first B-frame after it in one chunk, and a picture left out (vop_coded 0) in the chunk
of the last B-frame before the next reference, so the file keeps as many chunks.

pack_mpeg4.py IN.avi OUT.avi TICKS [empty]: TICKS a second is the stream's clock, and with `empty`, a
chunk of no bytes stands for the picture left out. The user data after the first headers becomes
DivX's, whose last letter says the frames are packed."""

import struct
import sys

VOP = b"\0\0\1\xb6"
USER = b"\0\0\1\xb2"
I, P, B = range(3)


def left_out(ticks):
    """A P picture on the same second, at its time 0, not coded, filled up to a whole byte."""
    bits = f"{P:02b}" + "01" + "0" * (ticks - 1).bit_length() + "1" + "0" + "0"
    bits += "1" * (-len(bits) % 8)
    return VOP + int(bits, 2).to_bytes(len(bits) // 8, "big")


def kind(frame):
    return frame[frame.index(VOP) + 4] >> 6


def packed(frames, stand_in):
    out, at = [], 0
    while at < len(frames):
        end = at + 1
        while end < len(frames) and kind(frames[end]) == B:
            end += 1
        if end == at + 1:
            out.append(frames[at])
        else:
            out += [frames[at] + frames[at + 1], *frames[at + 2 : end], stand_in]
        at = end
    return out


data = open(sys.argv[1], "rb").read()
stand_in = b"" if sys.argv[4:] == ["empty"] else left_out(int(sys.argv[3]))
movi, idx1 = data.index(b"movi"), data.index(b"idx1")
chunks, at = [], movi + 4
while at + 8 <= idx1:
    name, size = data[at : at + 4], struct.unpack_from("<I", data, at + 4)[0]
    chunks.append((name, data[at + 8 : at + 8 + size]))
    at += 8 + size + size % 2
frames = packed([body for name, body in chunks if name == b"00dc"], stand_in)
user = frames[0].index(USER)
rest = frames[0].index(b"\0\0\1", user + 4)
frames[0] = frames[0][:user] + USER + b"DivX503b1393p" + frames[0][rest:]
video = iter(frames)
body, index = b"movi", b""
for name, chunk in chunks:
    if name == b"00dc":
        chunk = next(video)
    key = name != b"00dc" or (VOP in chunk and kind(chunk) == I)
    index += name + struct.pack("<III", 0x10 if key else 0, len(body), len(chunk))
    body += name + struct.pack("<I", len(chunk)) + chunk + bytes(len(chunk) % 2)
new = data[: movi - 4] + struct.pack("<I", len(body)) + body
new += b"idx1" + struct.pack("<I", len(index)) + index
with open(sys.argv[2], "wb") as out:
    out.write(new[:4] + struct.pack("<I", len(new) - 8) + new[8:])
