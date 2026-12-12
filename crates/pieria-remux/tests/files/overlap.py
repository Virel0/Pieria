#!/usr/bin/env python3
"""Rewrites an MP4 file of one track, its movie atom after its media data, so that each sample
is a chunk of its own, every chunk at the first one's place, and every sample as long as the
media data: samples that overlap, each holding all of it, so that copying them would write the
file's media data once per sample.

    overlap.py IN.mp4 OUT.mp4

Standard library only.
"""

import struct
import sys

CONTAINERS = {b"moov", b"trak", b"mdia", b"minf", b"stbl"}


def parse(data):
    out, at = [], 0
    while at + 8 <= len(data):
        size, kind = struct.unpack(">I4s", data[at:at + 8])
        out.append([kind, data[at + 8:at + size]])
        at += size
    return out


def build(atoms):
    return b"".join(struct.pack(">I4s", 8 + len(body), kind) + body for kind, body in atoms)


def rewrite(atoms, media_at, media_len):
    for atom in atoms:
        if atom[0] in CONTAINERS:
            atom[1] = build(rewrite(parse(atom[1]), media_at, media_len))
    sizes = [a for a in atoms if a[0] == b"stsz"]
    if sizes:
        count = struct.unpack(">I", sizes[0][1][8:12])[0]
        sizes[0][1] = sizes[0][1][:4] + struct.pack(">II", media_len, count)
        for atom in atoms:
            if atom[0] == b"stsc":
                atom[1] = b"\0\0\0\0" + struct.pack(">IIII", 1, 1, 1, 1)
            if atom[0] == b"stco":
                offsets = struct.pack(">I", media_at) * count
                atom[1] = b"\0\0\0\0" + struct.pack(">I", count) + offsets
    return atoms


def main(source, target):
    top = parse(open(source, "rb").read())
    at, media_at, media_len = 0, 0, 0
    for kind, body in top:
        if kind == b"mdat":
            media_at, media_len = at + 8, len(body)
        at += 8 + len(body)
    if top[-1][0] != b"moov":
        raise ValueError("the movie atom isn't last")
    moov = build(rewrite(parse(top[-1][1]), media_at, media_len))
    with open(target, "wb") as out:
        out.write(build(top[:-1]) + struct.pack(">I4s", 8 + len(moov), b"moov") + moov)


main(sys.argv[1], sys.argv[2])
