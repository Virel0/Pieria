"""Writes lbr-reference.txt: ffmpeg's decode of lbr-tonal.dtshd, the DTS-HD LBR stream the
crate's LBR writer makes (its tests), which ffmpeg decodes to the embedded stereo downmix, less
its decode of the same frames with their frame chunks' data zeroed. ffmpeg adds a floor of noise
for the residual part, the same with tones or without, which Pieria doesn't decode yet; taking it
away leaves the tonal part alone, so that even the quietest tone can be compared.

One line per channel and 256-sample block: the channel (0 left, 1 right), the block, its RMS,
then its samples 0, 64, 128 and 192:

    CHANNEL BLOCK RMS SAMPLE SAMPLE SAMPLE SAMPLE

Standard library only.
"""

import array
import math
import subprocess
import sys

NAME = "lbr-tonal.dtshd"
BLOCK = 256


def decode(data):
    command = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "dts", "-i", "-",
               "-f", "f32le", "-"]
    out = subprocess.run(command, input=data, capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def silenced(data):
    """The stream with each frame chunk's data zeroed: each frame is a substream (its header's
    size fields MSB first after the sync word and 8 user bits) whose one asset is an LBR header
    of 16 bytes, or 5 for a sync-only one, then a standard frame chunk."""
    out = bytearray(data)
    at = 0
    while at < len(out):
        bits = int.from_bytes(out[at + 4:at + 12], "big")
        assert (bits >> 53) & 1 == 0, "a long header"
        header = ((bits >> 45) & 0xFF) + 1
        size = ((bits >> 29) & 0xFFFF) + 1
        asset = at + header
        lbr = asset + (16 if out[asset + 4] == 2 else 5)
        length = int.from_bytes(out[lbr + 1:lbr + 3], "big")
        body = lbr + 3 + (2 if out[lbr] & 0x7F == 0x04 else 0)
        out[body:lbr + 3 + length] = bytes(lbr + 3 + length - body)
        at += size
    return bytes(out)


def main():
    data = open(NAME, "rb").read()
    full = decode(data)
    floor = decode(silenced(data))
    samples = array.array("d", (a - b for a, b in zip(full, floor)))
    for c in range(2):
        channel = samples[c::2]
        for b in range(len(channel) // BLOCK):
            block = channel[b * BLOCK:(b + 1) * BLOCK]
            rms = math.sqrt(sum(s * s for s in block) / BLOCK)
            picks = [block[k] for k in range(0, BLOCK, 64)]
            print(" ".join([str(c), str(b), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
