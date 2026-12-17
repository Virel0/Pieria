"""Writes lbr-edges-reference.txt: ffmpeg's decode of lbr-edges.dtshd, the DTS-HD LBR stream of
first time samples chunks under quantizers that tell subbands apart and cut at the edges of
what ffmpeg reads, which the crate's LBR writer makes (its tests). ffmpeg decodes it to the
embedded stereo downmix, both channels the same, which this checks.

One line per 512-sample block of the left channel: the block, its RMS, then its samples 0, 128,
256 and 384:

    BLOCK RMS SAMPLE SAMPLE SAMPLE SAMPLE

Standard library only.
"""

import array
import math
import subprocess
import sys

NAME = "lbr-edges.dtshd"
BLOCK = 512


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
    left, right = samples[0::2], samples[1::2]
    assert left == right, "the channels differ"
    for b in range(len(left) // BLOCK):
        block = left[b * BLOCK:(b + 1) * BLOCK]
        rms = math.sqrt(sum(s * s for s in block) / BLOCK)
        picks = [block[k] for k in range(0, BLOCK, 128)]
        print(" ".join([str(b), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
