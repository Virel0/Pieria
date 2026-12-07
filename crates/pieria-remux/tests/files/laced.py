#!/usr/bin/env python3
"""Writes a Matroska file (RFC 9559) of the AAC frames of an ADTS file, as a muxer that laces
audio does, which ffmpeg's own muxer doesn't: SimpleBlocks of LACE frames each, in Xiph lacing,
with the last frames in a BlockGroup whose BlockDuration says how long they last.

    laced.py IN.aac OUT.mkv RATE LACE LAST BLOCK_DURATION_MS

Standard library only. The ADTS file must be AAC LC, mono, at RATE (44100 or 48000).
"""

import struct
import sys


def frames_of(adts):
    """The raw frames of an ADTS stream, without their 7-byte headers."""
    frames, at = [], 0
    while at < len(adts):
        length = ((adts[at + 3] & 3) << 11) | (adts[at + 4] << 3) | (adts[at + 5] >> 5)
        frames.append(adts[at + 7:at + length])
        at += length
    return frames


def size(n):
    """An EBML element size."""
    for width in range(1, 9):
        if n < (1 << (7 * width)) - 1:
            return ((1 << (7 * width)) | n).to_bytes(width, "big")
    raise ValueError(n)


def element(tag, body):
    return bytes.fromhex(tag) + size(len(body)) + body


def uint(tag, value):
    return element(tag, value.to_bytes(max(1, (value.bit_length() + 7) // 8), "big"))


def laced(frames):
    """Frames in Xiph lacing: their count less one, each size but the last, then the frames."""
    head = bytes([len(frames) - 1])
    for frame in frames[:-1]:
        n = len(frame)
        head += b"\xff" * (n // 255) + bytes([n % 255])
    return head + b"".join(frames)


def rounded_ms(k, rate):
    """The k-th frame's time in milliseconds, rounded to the nearest."""
    return (k * 1024 * 1000 + rate // 2) // rate


def block(ms, frames):
    """A block's body on track 1, `ms` after the cluster's time, a keyframe."""
    flags = 0x80 | (0x02 if len(frames) > 1 else 0)
    body = laced(frames) if len(frames) > 1 else frames[0]
    return b"\x81" + struct.pack(">h", ms) + bytes([flags]) + body


def main():
    source, out, rate, lace, last, duration = sys.argv[1:7]
    rate, lace, last, duration = int(rate), int(lace), int(last), int(duration)
    frames = frames_of(open(source, "rb").read())
    config = {48000: "1188", 44100: "1208"}[rate]
    default_ns = 1024 * 1_000_000_000 // rate
    ebml = element("1a45dfa3", uint("4286", 1) + uint("42f7", 1) + uint("42f2", 4)
                   + uint("42f3", 8) + element("4282", b"matroska") + uint("4287", 4)
                   + uint("4285", 2))
    info = element("1549a966", uint("2ad7b1", 1_000_000) + element("4d80", b"laced.py")
                   + element("5741", b"laced.py"))
    audio = element("e1", element("b5", struct.pack(">d", float(rate))) + uint("9f", 1))
    track = element("ae", uint("d7", 1) + uint("73c5", 1) + uint("83", 2)
                    + element("86", b"A_AAC") + element("63a2", bytes.fromhex(config))
                    + uint("23e383", default_ns) + audio)
    blocks = b""
    plain = frames[:len(frames) - last]
    for k in range(0, len(plain), lace):
        blocks += element("a3", block(rounded_ms(k, rate), plain[k:k + lace]))
    ms = rounded_ms(len(plain), rate)
    group = element("a1", block(ms, frames[len(plain):])) + uint("9b", duration)
    blocks += element("a0", group)
    cluster = element("1f43b675", uint("e7", 0) + blocks)
    segment = element("18538067", info + element("1654ae6b", track) + cluster)
    with open(out, "wb") as f:
        f.write(ebml + segment)


if __name__ == "__main__":
    main()
