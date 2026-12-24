#!/usr/bin/env python3
"""Rewrites a Matroska file (RFC 9559) that ffmpeg wrote, a video track then an audio track, as a
muxer that orders blocks by the time they're shown stores it: audio shown before a picture comes
before it, and each video keyframe starts a cluster. The audio heard between a keyframe's decode
time and the time it's shown then ends the cluster before. ffmpeg orders blocks by decode time.

    show-order.py IN.mkv OUT.mkv

Standard library only.
"""

import struct
import sys

from premove import (BLOCK, BLOCK_GROUP, CLUSTER, CRC, CUES, SEEK_HEAD, SEGMENT, SIMPLE_BLOCK,
                     TIMESTAMP, VOID, block_of, children, element, uint)


def retimed(tag, body, time):
    """A block or its group with `time` as its time in its cluster."""
    if tag == BLOCK_GROUP:
        return element(tag, b"".join(retimed(t, b, time) if t == BLOCK else w
                                     for t, w, b in children(body, 0, len(body))))
    return element(tag, body[:1] + struct.pack(">h", time) + body[3:])


def cues_for(points, shift):
    return element(CUES, b"".join(
        element(0xBB, uint(0xB3, time) + element(0xB7, uint(0xF7, 1) + element(
            0xF1, (at + shift).to_bytes(8, "big"))))
        for time, at in points))


def main(source, target):
    data = open(source, "rb").read()
    top = list(children(data, 0, len(data)))
    segment = next(body for tag, _, body in top if tag == SEGMENT)
    head, blocks = b"", []
    for tag, whole, body in children(segment, 0, len(segment)):
        if tag == CLUSTER:
            parts = list(children(body, 0, len(body)))
            base = next(int.from_bytes(b, "big") for t, _, b in parts if t == TIMESTAMP)
            for t, _, b in parts:
                if t in (SIMPLE_BLOCK, BLOCK_GROUP):
                    track, time, _ = block_of(t, b)
                    key = track == 1 and t == SIMPLE_BLOCK and bool(b[3] & 0x80)
                    blocks.append((track, base + time, key, t, b))
        elif tag not in (CUES, SEEK_HEAD, CRC, VOID):
            head += whole
    # Video stays in decode order, so a picture goes where the latest one so far is shown.
    order, latest = [], 0
    for i, (track, time, *_) in enumerate(blocks):
        latest = max(latest, time) if track == 1 else latest
        order.append((latest if track == 1 else time, track == 1, i))
    clusters = []
    for _, _, i in sorted(order):
        if not clusters or blocks[i][2]:
            clusters.append([])
        clusters[-1].append(blocks[i])
    media, points = b"", []
    for cluster in clusters:
        points += [(time, len(media)) for _, time, key, *_ in cluster if key]
        base = max(0, min(time for _, time, *_ in cluster))
        media += element(CLUSTER, uint(TIMESTAMP, base) + b"".join(
            retimed(t, b, time - base) for _, time, _, t, b in cluster))
    cues = cues_for(points, len(head) + len(cues_for(points, 0)))
    with open(target, "wb") as f:
        for tag, whole, _ in top:
            f.write(element(SEGMENT, head + cues + media) if tag == SEGMENT else whole)


main(*sys.argv[1:])
