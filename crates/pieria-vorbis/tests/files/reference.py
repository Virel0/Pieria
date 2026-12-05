"""Writes reference.txt: each Vorbis file's decode by another decoder, sampled, which the tests
compare with theirs. ffmpeg's decode for the files libvorbis encoded; for the one ffmpeg's own
encoder made, libvorbis's own decoder (oggdec, 16-bit only), as ffmpeg's decoder departs from
Vorbis I there (docs/observations/vorbis-decoding.md).

One line per channel, in Vorbis's channel order:

    FILE DECODER CHANNEL LENGTH RMS SAMPLE...

LENGTH is how many samples per channel the decoder gave, RMS is over them, and the samples are 48
taken evenly from first to last. Run it from this folder. Standard library only.
"""

import array
import math
import os
import subprocess
import sys
import tempfile

POINTS = 48
# ffmpeg's order of Vorbis's 5.1 (front left, centre, front right, rear left, rear right, LFE):
# front left, front right, centre, LFE, rear left, rear right.
FFMPEG_51 = [0, 2, 1, 5, 3, 4]


def channels(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "a:0", "-show_entries",
                          "stream=channels", "-of", "csv=p=0", path],
                         capture_output=True, check=True, text=True).stdout
    return int(out)


def ffmpeg(path):
    out = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def oggdec(path):
    with tempfile.TemporaryDirectory() as tmp:
        ogg = os.path.join(tmp, "copy.ogg")
        raw = os.path.join(tmp, "out.raw")
        subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-c", "copy", ogg], check=True)
        subprocess.run(["oggdec", "-Q", "-R", "-b", "16", "-o", raw, ogg], check=True)
        pcm = array.array("h")
        with open(raw, "rb") as f:
            pcm.frombytes(f.read())
    if sys.byteorder != "little":
        pcm.byteswap()
    return array.array("f", (s / 32768 for s in pcm))


def main():
    for name in sorted(os.listdir(".")):
        if not name.endswith(".mka"):
            continue
        n = channels(name)
        if name.startswith("ffmpeg-native"):
            decoder, samples, order = "oggdec", oggdec(name), list(range(n))
        else:
            decoder, samples, order = "ffmpeg", ffmpeg(name), FFMPEG_51 if n == 6 else list(range(n))
        length = len(samples) // n
        lines = {}
        for j, i in enumerate(order):
            channel = samples[j::n]
            rms = math.sqrt(sum(s * s for s in channel) / length)
            picks = [channel[k * (length - 1) // (POINTS - 1)] for k in range(POINTS)]
            lines[i] = " ".join([name, decoder, str(i), str(length), f"{rms:.9g}"] +
                                [f"{s:.9g}" for s in picks])
        for i in range(n):
            print(lines[i])


main()
