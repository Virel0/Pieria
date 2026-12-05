"""Writes reference.txt: ffmpeg's decode of each AC-3 file in the folder given, sampled.

For each file and decoding choice, one line per channel, in the stream's own channel order
(AC-3's, LFE last), as the decoder hands them out:

    FILE CHOICE CHANNEL RMS SAMPLE...

CHOICE is `default` (ffmpeg's defaults: dynamic range applied), `drc0` (-drc_scale 0),
`drc0.5`, or `heavy` (-heavy_compr 1). RMS is over the whole channel; the samples are 24 taken
evenly from first to last. Standard library only.
"""

import array
import math
import os
import subprocess
import sys

# ffmpeg orders channels by its own numbering; AC-3 by table 4.3, LFE last.
FFMPEG_ORDER = {"L": 0, "R": 1, "C": 2, "LFE": 3, "S": 8, "LS": 9, "RS": 10}
MODES = {0: ["L", "R"], 1: ["C"], 2: ["L", "R"], 3: ["L", "C", "R"], 4: ["L", "R", "S"],
         5: ["L", "C", "R", "S"], 6: ["L", "R", "LS", "RS"], 7: ["L", "C", "R", "LS", "RS"]}
CHOICES = {"default": [], "drc0": ["-drc_scale", "0"], "drc0.5": ["-drc_scale", "0.5"],
           "heavy": ["-heavy_compr", "1"]}
POINTS = 24


def channels(path):
    """The channels of the file's first frame, in AC-3's order."""
    with open(path, "rb") as f:
        head = f.read(8)
    acmod = head[6] >> 5
    bits = int.from_bytes(head[6:8], "big")
    at = 3 + 2 * ((acmod & 1 and acmod != 1) + bool(acmod & 4) + (acmod == 2))
    lfe = (bits >> (15 - at)) & 1
    return MODES[acmod] + (["LFE"] if lfe else [])


def decode(path, options):
    # The format is named: a short edited file can look like another to ffmpeg's probe.
    command = ["ffmpeg", "-hide_banner", "-loglevel", "error", *options, "-f", "ac3", "-i", path,
               "-f", "f32le", "-"]
    out = subprocess.run(command, capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def main():
    folder = sys.argv[1]
    for name in sorted(os.listdir(folder)):
        names = channels(os.path.join(folder, name))
        n = len(names)
        # ffmpeg's channel j is AC-3's channel order[j].
        order = sorted(range(n), key=lambda i: FFMPEG_ORDER[names[i]])
        choices = ["default", "drc0"]
        if name == "dynrng.ac3":
            choices.append("drc0.5")
        if name == "compr.ac3":
            choices.append("heavy")
        for choice in choices:
            samples = decode(os.path.join(folder, name), CHOICES[choice])
            length = len(samples) // n
            lines = {}
            for j, i in enumerate(order):
                channel = samples[j::n]
                rms = math.sqrt(sum(s * s for s in channel) / length)
                picks = [channel[k * (length - 1) // (POINTS - 1)] for k in range(POINTS)]
                lines[i] = " ".join([name, choice, str(i), f"{rms:.9g}"] +
                                    [f"{s:.9g}" for s in picks])
            for i in range(n):
                print(lines[i])


main()
