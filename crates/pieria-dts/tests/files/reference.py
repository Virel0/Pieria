"""Writes reference.txt: ffmpeg's decode of each raw DTS file in the folder given, sampled.

One line per channel, in the decoder's channel order (by location: left, centre, right,
surrounds, then LFE), as the decoder hands them out:

    FILE CHANNEL RMS SAMPLE...

RMS is over the whole channel; the samples are 24 taken evenly from first to last. Files ffmpeg
can't decode, and those the decoder refuses (ADPCM), are left out. Standard library only.
"""

import array
import math
import os
import subprocess
import sys

# ffmpeg's channel order for each channel count the encoder takes, against the decoder's: the
# decoder's channel i is ffmpeg's ORDER[n][i].
ORDER = {1: [0], 2: [0, 1], 4: [0, 1, 2, 3], 5: [0, 2, 1, 3, 4], 6: [0, 2, 1, 4, 5, 3]}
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


def channels(path):
    probe = ["ffprobe", "-v", "error", "-f", "dts", "-show_entries", "stream=channels",
             "-of", "csv=p=0", path]
    return int(subprocess.run(probe, capture_output=True, check=True, text=True).stdout)


def main():
    folder = sys.argv[1]
    for name in sorted(os.listdir(folder)):
        if not name.endswith(".dts") or name.startswith("adpcm"):
            continue
        path = os.path.join(folder, name)
        n = channels(path)
        samples = decode(path)
        length = len(samples) // n
        for i, j in enumerate(ORDER[n]):
            channel = samples[j::n]
            rms = math.sqrt(sum(s * s for s in channel) / length)
            picks = [channel[k * (length - 1) // (POINTS - 1)] for k in range(POINTS)]
            print(" ".join([name, str(i), f"{rms:.9g}"] + [f"{s:.9g}" for s in picks]))


main()
