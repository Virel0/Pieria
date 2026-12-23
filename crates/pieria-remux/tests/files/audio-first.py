#!/usr/bin/env python3
"""Rewrites an MP4 file that ffmpeg wrote, a video track then an audio track, so that each
chunk holds SECONDS of a track and each audio chunk is stored before the video chunk of the same
time, as muxers that write by the chunk may store them. ffmpeg stores samples by decode time.

    audio-first.py IN.mp4 OUT.mp4 SECONDS

Standard library only.
"""

import struct
import sys

CONTAINERS = (b"moov", b"trak", b"mdia", b"minf", b"stbl")


def atoms(data):
    at = 0
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at:at + 8])
        yield kind, data[at + 8:at + size]
        at += size


def atom(kind, body):
    return struct.pack(">I4s", len(body) + 8, kind) + body


def find(body, *path):
    for kind in path:
        body = next(b for k, b in atoms(body) if k == kind)
    return body


def words(body):
    return struct.unpack(f">{len(body) // 4}I", body)


def chunks(data, trak, seconds):
    """The track's samples in new chunks: (chunk number, sample count, bytes) of each."""
    table = find(trak, b"mdia", b"minf", b"stbl")
    scale = words(find(trak, b"mdia", b"mdhd"))[3]
    size, count, *sizes = words(find(table, b"stsz"))[1:]
    sizes = sizes or [size] * count
    runs = words(find(table, b"stsc"))[2:]
    runs = list(zip(runs[::3], runs[1::3]))
    durations = words(find(table, b"stts"))[2:]
    times = [d for n, d in zip(durations[::2], durations[1::2]) for _ in range(n)]
    found, sample, time = {}, 0, 0
    for i, at in enumerate(words(find(table, b"stco"))[2:]):
        for _ in range([n for first, n in runs if first <= i + 1][-1]):
            found.setdefault(int(time / scale / seconds), []).append(data[at:at + sizes[sample]])
            at, time, sample = at + sizes[sample], time + times[sample], sample + 1
    return [(n, len(s), b"".join(s)) for n, s in sorted(found.items())]


def rewrite(body, tables):
    out = b""
    for kind, inner in atoms(body):
        if kind == b"trak":
            inner = rewrite(inner, [tables.pop(0)])
        elif kind in CONTAINERS:
            inner = rewrite(inner, tables)
        elif kind in (b"stsc", b"stco"):
            inner = tables[0][kind]
        out += atom(kind, inner)
    return out


def main(source, target, seconds):
    data = open(source, "rb").read()
    top = list(atoms(data))
    out = b"".join(atom(k, b) for k, b in top if k == b"ftyp")
    moov = next(b for k, b in top if k == b"moov")
    traks = [chunks(data, b, float(seconds)) for k, b in atoms(moov) if k == b"trak"]
    order = sorted((n, -t, len(b), b) for t, trak in enumerate(traks) for n, _, b in trak)
    media, offsets = b"", [[], []]
    for _, t, _, b in order:
        offsets[-t].append(len(out) + 8 + len(media))
        media += b
    tables = [{
        b"stsc": struct.pack(">II", 0, len(trak)) + b"".join(
            struct.pack(">III", i + 1, n, 1) for i, (_, n, _) in enumerate(trak)),
        b"stco": struct.pack(f">II{len(at)}I", 0, len(at), *at),
    } for trak, at in zip(traks, offsets)]
    with open(target, "wb") as f:
        f.write(out + atom(b"mdat", media) + atom(b"moov", rewrite(moov, tables)))


main(*sys.argv[1:])
