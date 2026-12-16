"""Writes extensions-reference.txt: ffmpeg's decode of each stream with the core's extensions
(the ext-* files the crate's frame writer makes), sampled as reference.py samples the others;
with the argument `xbr`, xbr-reference.txt, the same for the streams with XBR, and with `x96`,
x96-reference.txt, for the stream with XBR over X96.

One line per channel, in the decoder's channel order (the core's by location: left, centre,
right, surrounds, LFE; then the extension's), as the decoder hands them out:

    FILE CHANNEL RMS SAMPLE...

Standard library only.
"""

import array
import math
import subprocess
import sys

# Each file and, for each of the decoder's channels, ffmpeg's: 6.1 is FL FR FC LFE BC SL SR,
# 7.1 FL FR FC LFE BL BR SL SR, 5.1(side) FL FR FC LFE SL SR.
FILES = {
    "ext-xch.dts": [0, 2, 1, 5, 6, 3, 4],
    "ext-xxch.dts": [0, 2, 1, 6, 7, 3, 4, 5],
    "ext-x96.dts": [0, 2, 1, 4, 5, 3],
    "ext-hra.dtshd": [0, 2, 1, 6, 7, 3, 4, 5],
}
XBR = {
    "ext-xbr.dtshd": [0, 2, 1, 4, 5, 3],
    "ext-xbr-sets.dtshd": [0, 2, 1, 6, 7, 3, 4, 5],
    "ext-xbr-damaged.dtshd": [0, 2, 1, 6, 7, 3, 4, 5],
    "ext-xch-xxch-xbr.dtshd": [0, 2, 1, 6, 7, 3, 4, 5],
}
X96 = {
    "ext-x96-xbr.dtshd": [0, 2, 1, 6, 7, 3, 4, 5],
}
POINTS = 24


def decode(path):
    command = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "dts", "-i", path,
               "-f", "f32le", "-"]
    out = subprocess.run(command, capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def main():
    files = {"xbr": XBR, "x96": X96}.get(" ".join(sys.argv[1:]), FILES)
    for name, order in files.items():
        n = len(order)
        samples = decode(name)
        length = len(samples) // n
        for i, j in enumerate(order):
            channel = samples[j::n]
            rms = math.sqrt(sum(s * s for s in channel) / length)
            picks = [channel[k * (length - 1) // (POINTS - 1)] for k in range(POINTS)]
            print(" ".join([name, str(i), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
