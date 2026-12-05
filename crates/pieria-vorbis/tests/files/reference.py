"""Writes reference.txt: each Vorbis file's decode by another decoder, sampled, which the tests
compare with theirs. ffmpeg's decode of the first Vorbis stream for the files libvorbis encoded;
for the one ffmpeg's own encoder made, libvorbis's own decoder (oggdec, 16-bit only), as
ffmpeg's decoder departs from Vorbis I there (docs/observations/vorbis-decoding.md). With
arguments PATH=LABEL, the files given instead, each under its label and decoded by oggdec: the
links of a chained file, which ffmpeg won't decode past a change of rate or channels, and whose
single audio page ffmpeg trims differently from libvorbis.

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


def vorbis_stream(path):
    """The index and channel count of the file's first Vorbis stream."""
    out = subprocess.run(["ffprobe", "-v", "error", "-show_entries",
                          "stream=index,codec_name,channels", "-of", "csv=p=0", path],
                         capture_output=True, check=True, text=True).stdout
    for line in out.splitlines():
        index, codec, channels = line.split(",")[:3]
        if codec == "vorbis":
            return int(index), int(channels)
    raise SystemExit(f"no Vorbis stream in {path}")


def ffmpeg(path, index):
    out = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-map", f"0:{index}", "-f",
                          "f32le", "-"], capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def oggdec(path):
    with tempfile.TemporaryDirectory() as tmp:
        # An Ogg file as it is; Matroska's packets copied into Ogg by ffmpeg.
        ogg = path if path.endswith(".ogg") else os.path.join(tmp, "copy.ogg")
        raw = os.path.join(tmp, "out.raw")
        if ogg != path:
            subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-c", "copy", ogg], check=True)
        subprocess.run(["oggdec", "-Q", "-R", "-b", "16", "-o", raw, ogg], check=True)
        pcm = array.array("h")
        with open(raw, "rb") as f:
            pcm.frombytes(f.read())
    if sys.byteorder != "little":
        pcm.byteswap()
    return array.array("f", (s / 32768 for s in pcm))


def main():
    if len(sys.argv) > 1:
        files = [arg.split("=", 1) for arg in sys.argv[1:]]
    else:
        names = sorted(os.listdir("."))
        files = [(name, name) for name in names
                 if name.endswith(".mka") or name.endswith(".ogg") and name != "chained.ogg"]
    for path, name in files:
        index, n = vorbis_stream(path)
        if name.startswith("ffmpeg-native") or len(sys.argv) > 1:
            decoder, samples, order = "oggdec", oggdec(path), list(range(n))
        else:
            order = FFMPEG_51 if n == 6 else list(range(n))
            decoder, samples = "ffmpeg", ffmpeg(path, index)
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
