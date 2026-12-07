#!/usr/bin/env python3
"""Rewrites a Matroska file (RFC 9559) that ffmpeg wrote, lacing one track's frames, as a muxer
that laces audio does and ffmpeg's own muxer doesn't: in each cluster, that track's SimpleBlocks
are taken LACE at a time into one SimpleBlock in Xiph lacing, at the first one's place and time.
With BLOCK_DURATION_MS, the file's last such block goes into a BlockGroup whose BlockDuration
says how long its frames last. The seek head, cues and CRC-32 elements are left out, as their
positions and sums no longer hold.

    relace.py IN.mkv OUT.mkv TRACK LACE [BLOCK_DURATION_MS]

Standard library only. The track's number must be below 127.
"""

import sys

SEGMENT, CLUSTER, SIMPLE_BLOCK = 0x18538067, 0x1F43B675, 0xA3
LEFT_OUT = {0x114D9B74, 0x1C53BB6B, 0xBF}


def vint(data, at, marker):
    """An EBML number at `at`: its value (with its length marker if `marker`) and width."""
    width = 1
    while not data[at] & (0x80 >> (width - 1)):
        width += 1
    value = int.from_bytes(data[at:at + width], "big")
    return (value if marker else value & ((1 << (7 * width)) - 1)), width


def children(data, at, end):
    """The elements between `at` and `end`: (ID, the whole element, its body)."""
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


def laced(head, frames):
    """A block of `frames` in Xiph lacing, with the first block's track, time and flags."""
    if len(frames) == 1:
        return head + frames[0]
    lacing = bytes([len(frames) - 1])
    for frame in frames[:-1]:
        lacing += b"\xff" * (len(frame) // 255) + bytes([len(frame) % 255])
    return head[:3] + bytes([head[3] | 0x02]) + lacing + b"".join(frames)


def cluster(body, track, lace):
    """A cluster's body with `track`'s blocks laced; and the place of its last laced block."""
    parts, groups = [], []
    for tag, whole, inner in children(body, 0, len(body)):
        if tag in LEFT_OUT:
            continue
        if tag == SIMPLE_BLOCK and inner[0] == 0x80 | track and not inner[3] & 0x06:
            if not groups or len(groups[-1][1]) == lace:
                groups.append((inner[:4], []))
                parts.append(len(groups) - 1)
            groups[-1][1].append(inner[4:])
            continue
        parts.append(whole)
    return parts, groups


def main():
    source, out, track, lace = sys.argv[1:5]
    track, lace = int(track), int(lace)
    duration = int(sys.argv[5]) if len(sys.argv) > 5 else None
    data = open(source, "rb").read()
    top = list(children(data, 0, len(data)))
    clusters, segment = [], []
    for tag, whole, body in top:
        if tag != SEGMENT:
            continue
        for inner_tag, inner_whole, inner_body in children(body, 0, len(body)):
            if inner_tag == CLUSTER:
                clusters.append(cluster(inner_body, track, lace))
                segment.append(len(clusters) - 1)
            elif inner_tag not in LEFT_OUT:
                segment.append(inner_whole)
    last = max((i for i, (_, groups) in enumerate(clusters) if groups), default=None)
    written = b""
    for part in segment:
        if isinstance(part, bytes):
            written += part
            continue
        parts, groups = clusters[part]
        body = b""
        for p in parts:
            if isinstance(p, bytes):
                body += p
                continue
            head, frames = groups[p]
            block = laced(head, frames)
            if duration is not None and part == last and p == len(groups) - 1:
                block = block[:3] + bytes([block[3] & 0x7F]) + block[4:]
                body += element(0xA0, element(0xA1, block) + element(0x9B, bytes([duration])))
            else:
                body += element(SIMPLE_BLOCK, block)
        written += element(CLUSTER, body)
    with open(out, "wb") as f:
        for tag, whole, _ in top:
            f.write(element(SEGMENT, written) if tag == SEGMENT else whole)


if __name__ == "__main__":
    main()
