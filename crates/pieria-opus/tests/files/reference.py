"""Writes reference.txt: ffmpeg's libopus decode of each Opus file in the folder given, sampled.

One line per channel of each file, in Opus's channel order (RFC 7845, 5.1.1), as the decoder
hands them out after the header's pre-skip:

    FILE CHANNEL LENGTH RMS SAMPLE...

LENGTH is ffmpeg's sample count per channel, which also trims the padding at the end. RMS is
over the whole channel; the samples are 24 taken evenly from first to last. Standard library
only.
"""

import array
import math
import os
import subprocess
import sys

POINTS = 24
# Where ffmpeg puts each channel of Opus's Vorbis order (RFC 7845, 5.1.1.2), by channel count:
# ffmpeg orders channels by its own numbering, front left, right, centre, LFE, then the rest.
FFMPEG_ORDER = {3: [0, 2, 1], 5: [0, 2, 1, 3, 4], 6: [0, 2, 1, 4, 5, 3],
                7: [0, 2, 1, 5, 6, 4, 3], 8: [0, 2, 1, 6, 7, 4, 5, 3]}


def decode(path):
    """ffmpeg's libopus decode of the file, interleaved floats, and its channel count."""
    probe = subprocess.run(
        ["ffprobe", "-v", "error", "-show_entries", "stream=channels", "-of", "csv=p=0", path],
        check=True, capture_output=True, text=True)
    channels = int(probe.stdout.split()[0])
    out = subprocess.run(
        ["ffmpeg", "-v", "error", "-c:a", "libopus", "-i", path, "-f", "f32le", "-"],
        check=True, capture_output=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    return samples, channels


def main():
    folder = sys.argv[1]
    for name in sorted(os.listdir(folder)):
        if not name.endswith((".mkv", ".mp4")):
            continue
        samples, channels = decode(os.path.join(folder, name))
        length = len(samples) // channels
        order = FFMPEG_ORDER.get(channels, list(range(channels)))
        for c in range(channels):
            ch = samples[order[c]::channels]
            rms = math.sqrt(sum(x * x for x in ch) / len(ch))
            picks = [ch[i * (length - 1) // (POINTS - 1)] for i in range(POINTS)]
            print(name, c, length, f"{rms:.9g}", " ".join(f"{x:.9g}" for x in picks))


main()
