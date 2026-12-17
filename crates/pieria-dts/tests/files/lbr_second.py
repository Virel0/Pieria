"""Writes the reference for one of the DTS-HD LBR streams of second time samples chunks that the
crate's LBR writer makes (its tests): ffmpeg's decode of the stream named on the command line
(lbr-second.dtshd, lbr-second-24.dtshd or lbr-second-32.dtshd), which ffmpeg decodes to the
embedded stereo downmix. Nothing is taken away: one frame of lbr-second.dtshd has no grid 1
chunk, where ffmpeg adds a floor of its own.

One line per channel and 256-sample block: the channel (0 left, 1 right), the block, its RMS,
then its samples 0, 64, 128 and 192:

    CHANNEL BLOCK RMS SAMPLE SAMPLE SAMPLE SAMPLE

Standard library only.
"""

import array
import math
import subprocess
import sys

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
    samples = decode(open(sys.argv[1], "rb").read())
    for c in range(2):
        channel = samples[c::2]
        for b in range(len(channel) // BLOCK):
            block = channel[b * BLOCK:(b + 1) * BLOCK]
            rms = math.sqrt(sum(s * s for s in block) / BLOCK)
            picks = [block[k] for k in range(0, BLOCK, 64)]
            print(" ".join([str(c), str(b), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
