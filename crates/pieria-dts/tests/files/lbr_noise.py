"""Writes lbr-noise-reference.txt: ffmpeg's decode of lbr-noise.dtshd, the DTS-HD LBR stream of
grid 1 chunks the crate's LBR writer makes (its tests), which ffmpeg decodes to the embedded
stereo downmix with noise in the subbands grid 1 scales. Unlike lbr-reference.txt nothing is
taken away: ffmpeg's floor of noise in the subbands Pieria doesn't decode yet, at most 2.4e-8,
stays in, and the test allows for it.

One line per channel and 256-sample block: the channel (0 left, 1 right), the block, its RMS,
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
    for c in range(2):
        channel = samples[c::2]
        for b in range(len(channel) // BLOCK):
            block = channel[b * BLOCK:(b + 1) * BLOCK]
            rms = math.sqrt(sum(s * s for s in block) / BLOCK)
            picks = [block[k] for k in range(0, BLOCK, 64)]
            print(" ".join([str(c), str(b), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
