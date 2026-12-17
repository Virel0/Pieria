"""Writes lbr-noise-reference.txt and lbr-noise-floor.f32: ffmpeg's decode of lbr-noise.dtshd, the DTS-HD LBR stream of
grid 1 chunks the crate's LBR writer makes (its tests), which ffmpeg decodes to the embedded
stereo downmix with noise in the subbands grid 1 scales. Unlike lbr-reference.txt nothing is
taken away: ffmpeg's floor of noise in the subbands Pieria doesn't decode yet, at most 2.4e-8,
stays in, and the test allows for it.

lbr-noise-floor.f32 holds ffmpeg's first 1,024 left samples of frame 9, where every band is at
level 0, as 32-bit floats, little-endian: too quiet for the sampled comparison, so the test
projects Pieria's output onto them.

lbr-noise-reference.txt has one line per channel and 256-sample block: the channel (0 left, 1 right), the block, its RMS,
then its samples 0, 64, 128 and 192:

    CHANNEL BLOCK RMS SAMPLE SAMPLE SAMPLE SAMPLE

Standard library only.
"""

import array
import math
import subprocess
import sys

NAME = "lbr-noise.dtshd"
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


def main():
    samples = decode(open(NAME, "rb").read())
    floor = array.array("f", samples[0::2][9 * 4096:9 * 4096 + 1024])
    if sys.byteorder != "little":
        floor.byteswap()
    with open("lbr-noise-floor.f32", "wb") as out:
        floor.tofile(out)
    for c in range(2):
        channel = samples[c::2]
        for b in range(len(channel) // BLOCK):
            block = channel[b * BLOCK:(b + 1) * BLOCK]
            rms = math.sqrt(sum(s * s for s in block) / BLOCK)
            picks = [block[k] for k in range(0, BLOCK, 64)]
            print(" ".join([str(c), str(b), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
