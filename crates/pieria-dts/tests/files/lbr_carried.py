"""Writes lbr-carried-reference.txt: ffmpeg's decode of lbr-carried.dtshd, the DTS-HD LBR stream
that probes how long error carried on through the LPC filter lasts, from the crate's LBR writer
(its tests), which ffmpeg decodes to the embedded stereo downmix. Where its filters diverge,
ffmpeg's output is NaN, written as nan.

One line per channel and 256-sample block: the channel (0 left, 1 right), the block, its RMS,
then its samples 0, 32, 64 and so on to 224:

    CHANNEL BLOCK RMS SAMPLE ... SAMPLE

Standard library only.
"""

import array
import math
import subprocess
import sys

NAME = "lbr-carried.dtshd"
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
            picks = [block[k] for k in range(0, BLOCK, 32)]
            print(" ".join([str(c), str(b), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
