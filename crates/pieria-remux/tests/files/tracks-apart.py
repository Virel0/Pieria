#!/usr/bin/env python3
"""Rewrites a fragmented MP4 file that ffmpeg wrote with a movie fragment per track
(`separate_moof`) and each fragment's data counted from its own `moof` (`default_base_moof`), so
that every track's fragments come one after another, the first track's all before the second's,
rather than interleaved by time. The fragment random access atom (`mfra`), whose offsets the move
would make wrong, is left out.

    tracks-apart.py IN.mp4 OUT.mp4 [last-first]

With last-first, the last track's fragments come first.

Standard library only.
"""

import struct
import sys


def atoms(data, at, end):
    while at < end:
        size, kind = struct.unpack(">I4s", data[at:at + 8])
        yield kind, data[at:at + size]
        at += size


def track_of(moof):
    for kind, body in atoms(moof, 8, len(moof)):
        if kind == b"traf":
            for inner, tfhd in atoms(body, 8, len(body)):
                if inner == b"tfhd":
                    return struct.unpack(">I", tfhd[12:16])[0]
    raise ValueError("a movie fragment without a track fragment header")


def main(source, target, order=None):
    data = open(source, "rb").read()
    head, fragments = [], []
    pending = None
    for kind, atom in atoms(data, 0, len(data)):
        if kind == b"moof":
            pending = atom
        elif kind == b"mdat" and pending is not None:
            fragments.append((track_of(pending), pending + atom))
            pending = None
        elif kind != b"mfra":
            head.append(atom)
    # Sorted by track alone: each track's fragments keep their order.
    fragments.sort(key=lambda f: f[0], reverse=order == "last-first")
    with open(target, "wb") as out:
        out.write(b"".join(head) + b"".join(f[1] for f in fragments))


main(*sys.argv[1:])
