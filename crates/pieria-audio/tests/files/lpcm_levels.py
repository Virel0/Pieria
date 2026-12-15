"""Copies a Blu-ray transport stream from ffmpeg's muxer with every LPCM sample of its audio
packet ID (0x1100) rewritten, so that stored channel k holds (k + 1) / 16 of full scale: each
stored channel then shows its place whatever ffmpeg's encoder put there. Each PES packet's data
is its 4-byte LPCM header, then samples of WIDTH bytes, big-endian, one of each of CHANNELS
channels at a time (`docs/observations/pcm-in-containers.md`). Standard library only.

    python3 lpcm_levels.py IN OUT WIDTH CHANNELS
"""

import sys

PACKET = 192
AUDIO_PID = 0x1100


def main():
    src, dst, width, channels = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
    data = bytearray(open(src, "rb").read())
    full = 1 << (8 * width - 1)
    levels = [(full * (k + 1) // 16).to_bytes(width, "big", signed=True) for k in range(channels)]
    # Where the next payload byte falls in its PES packet's samples; negative in the headers.
    at = None
    for start in range(0, len(data) - PACKET + 1, PACKET):
        ts = start + 4
        if data[ts] != 0x47:
            continue
        pid = ((data[ts + 1] & 0x1F) << 8) | data[ts + 2]
        control = (data[ts + 3] >> 4) & 3
        if pid != AUDIO_PID or not control & 1:
            continue
        payload = ts + 4 + (1 + data[ts + 4] if control & 2 else 0)
        if data[ts + 1] & 0x40:
            # A PES packet starts: its 9-byte header and the bytes its length field counts,
            # then the LPCM header.
            at = -(9 + data[payload + 8] + 4)
        if at is None:
            continue
        for i in range(payload, ts + 188):
            if at >= 0:
                data[i] = levels[(at // width) % channels][at % width]
            at += 1
    open(dst, "wb").write(data)


main()
