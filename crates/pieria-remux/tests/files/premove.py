#!/usr/bin/env python3
"""Rewrites a Matroska file (RFC 9559) that ffmpeg wrote so that, in each cluster starting at a
video keyframe, the first N audio blocks after the keyframe whose times are before the
keyframe's come before it, as a muxer that orders blocks by their times (mkvmerge) stores them.
The seek head, cues and CRC-32 elements are left out, and cues for the video's keyframes are
written before the clusters.

    premove.py IN.mkv OUT.mkv VIDEO_TRACK AUDIO_TRACK N

Standard library only. Track numbers must be below 127.
"""

import struct
import sys

SEGMENT, CLUSTER, SIMPLE_BLOCK, BLOCK_GROUP, BLOCK = 0x18538067, 0x1F43B675, 0xA3, 0xA0, 0xA1
TIMESTAMP, CUES, SEEK_HEAD, CRC, VOID = 0xE7, 0x1C53BB6B, 0x114D9B74, 0xBF, 0xEC


def vint(data, at, marker):
    width = 1
    while not data[at] & (0x80 >> (width - 1)):
        width += 1
    value = int.from_bytes(data[at:at + width], "big")
    return (value if marker else value & ((1 << (7 * width)) - 1)), width


def children(data, at, end):
    while at < end:
        tag, a = vint(data, at, True)
        size, b = vint(data, at + a, False)
        body = at + a + b
        yield tag, data[at:body + size], data[body:body + size]
        at = body + size


def size(n):
    for width in range(1, 9):
        if n < (1 << (7 * width)) - 1:
            return ((1 << (7 * width)) | n).to_bytes(width, "big")
    raise ValueError(n)


def element(tag, body):
    return tag.to_bytes((tag.bit_length() + 7) // 8, "big") + size(len(body)) + body


def uint(tag, value):
    return element(tag, value.to_bytes(max(1, (value.bit_length() + 7) // 8), "big"))


def block_of(tag, inner):
    """(track, relative time, keyframe) of a SimpleBlock or BlockGroup."""
    if tag == BLOCK_GROUP:
        inner = next(b for t, _, b in children(inner, 0, len(inner)) if t == BLOCK)
        key = True
    else:
        key = bool(inner[3] & 0x80)
    return inner[0] & 0x7F, struct.unpack(">h", inner[1:3])[0], key


def main():
    source, out, video, audio, n = sys.argv[1:6]
    video, audio, n = int(video), int(audio), int(n)
    data = open(source, "rb").read()
    top = list(children(data, 0, len(data)))
    written, cues = b"", []
    for tag, whole, body in top:
        if tag != SEGMENT:
            continue
        for t, w, b in children(body, 0, len(body)):
            if t in (CUES, SEEK_HEAD, CRC, VOID):
                continue
            if t != CLUSTER:
                written += w
                continue
            parts = [(ct, cw, cb) for ct, cw, cb in children(b, 0, len(b)) if ct != CRC]
            cluster_time = next(int.from_bytes(cb, "big") for ct, _, cb in parts if ct == TIMESTAMP)
            blocks = [i for i, (ct, _, _) in enumerate(parts) if ct in (SIMPLE_BLOCK, BLOCK_GROUP)]
            key = next((i for i in blocks if block_of(parts[i][0], parts[i][2])[0] == video
                        and block_of(parts[i][0], parts[i][2])[2]), None)
            if key is not None:
                key_time = block_of(parts[key][0], parts[key][2])[1]
                moved = []
                for i in blocks:
                    if i <= key or len(moved) == n:
                        continue
                    track, rel, _ = block_of(parts[i][0], parts[i][2])
                    if track == audio and rel < key_time:
                        moved.append(i)
                order = list(range(len(parts)))
                for i in moved:
                    order.remove(i)
                at = order.index(key)
                order[at:at] = moved
                parts = [parts[i] for i in order]
                cues.append((cluster_time + key_time, len(written)))
            written += element(CLUSTER, b"".join(w for _, w, _ in parts))
    # Cues before the clusters, where a reader walking the segment meets them: each keyframe
    # cluster's position, relative to the segment's data start, in 8 bytes, so their size is
    # known before the positions are.
    def cue_element(shift):
        return element(CUES, b"".join(
            element(0xBB, uint(0xB3, time) + element(0xB7, uint(0xF7, video) + element(
                0xF1, (pos + shift).to_bytes(8, "big"))))
            for time, pos in cues))
    first = written.index(CLUSTER.to_bytes(4, "big"))
    shift = len(cue_element(0))
    written = written[:first] + cue_element(shift) + written[first:]
    with open(out, "wb") as f:
        for tag, whole, _ in top:
            f.write(element(SEGMENT, written) if tag == SEGMENT else whole)


if __name__ == "__main__":
    main()
