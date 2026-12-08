"""Writes reference.txt: each AAC file decoded by both black-box decoders, sampled, which the tests
compare with Pieria's decode: ffmpeg's own (`aac`, 32-bit floats, its channels in the order the
frames code them) and Apple's AudioToolbox through ffmpeg (`aac_at`, 16-bit), its channels put
in that same order. AudioToolbox doesn't decode channel configuration 4 or 7350 Hz, so those
files have ffmpeg's lines alone.

One line per decoder and channel:

    FILE DECODER CHANNEL LENGTH RMS SAMPLE...

LENGTH is how many samples per channel the decoder gave, RMS is over them, and the samples are 48
taken evenly from first to last. Run it from this folder. Standard library only.
"""

import array
import math
import os
import subprocess
import sys

POINTS = 48
CHANNELS = {1: 1, 2: 2, 3: 3, 4: 4, 5: 5, 6: 6, 7: 8}
# Where AudioToolbox puts each coded channel, by configuration (docs/observations/aac-decoding.md).
APPLE = {1: [0], 2: [0, 1], 3: [2, 0, 1], 5: [2, 0, 1, 3, 4], 6: [2, 0, 1, 4, 5, 3],
         7: list(range(8))}


def decode(path, decoder):
    order = ["-channel_order", "coded"] if decoder == "aac" else []
    out = subprocess.run(["ffmpeg", "-v", "error", *order, "-c:a", decoder, "-f", "aac", "-i",
                          path, "-f", "f32le", "-"], capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def main():
    lines = []
    for name in sorted(n for n in os.listdir(".") if n.endswith(".aac")):
        data = open(name, "rb").read()
        configuration = (data[2] & 1) << 2 | data[3] >> 6
        rate_index = data[2] >> 2 & 15
        n = CHANNELS[configuration]
        for decoder in ("aac", "aac_at"):
            if decoder == "aac_at" and (configuration not in APPLE or rate_index == 12):
                continue
            samples = decode(name, decoder)
            length = len(samples) // n
            for coded in range(n):
                at = APPLE[configuration][coded] if decoder == "aac_at" else coded
                channel = samples[at::n]
                rms = math.sqrt(sum(s * s for s in channel) / length)
                points = [channel[i * (length - 1) // (POINTS - 1)] for i in range(POINTS)]
                lines.append(" ".join([name, decoder, str(coded), str(length), "%.9g" % rms]
                                      + ["%.9g" % s for s in points]))
    with open("reference.txt", "w") as f:
        f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
