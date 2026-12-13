#!/usr/bin/env python3
"""Appends to a fragmented MP4 file movie fragments for one track, each holding a single track
run of COUNT samples that are empty (size 0) and last 1,024 ticks each, after the track's last
decode time: a few dozen bytes saying COUNT samples.

    empty-samples.py IN.mp4 OUT.mp4 TRACK FRAGMENTS COUNT

Standard library only.
"""

import struct
import sys


def atom(kind, body):
    return struct.pack(">I4s", 8 + len(body), kind) + body


def full(kind, version, flags, body):
    return atom(kind, struct.pack(">I", (version << 24) | flags) + body)


def fragment(sequence, track, decode_time, count):
    tfhd = full(b"tfhd", 0, 0x20000 | 0x10 | 0x8, struct.pack(">III", track, 1024, 0))
    tfdt = full(b"tfdt", 1, 0, struct.pack(">Q", decode_time))
    # The data offset is filled in once the fragment's size is known: its media data's start.
    def moof(offset):
        trun = full(b"trun", 0, 0x1, struct.pack(">Ii", count, offset))
        traf = atom(b"traf", tfhd + tfdt + trun)
        return atom(b"moof", full(b"mfhd", 0, 0, struct.pack(">I", sequence)) + traf)

    size = len(moof(0))
    return moof(size + 8) + atom(b"mdat", b"")


def main(source, target, track, fragments, count):
    data = open(source, "rb").read()
    out = data
    # Far past the file's own samples, so the empty ones come after them.
    decode_time = 1 << 32
    for n in range(fragments):
        out += fragment(1000 + n, track, decode_time, count)
        decode_time += 1024 * count
    open(target, "wb").write(out)


main(sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]))
