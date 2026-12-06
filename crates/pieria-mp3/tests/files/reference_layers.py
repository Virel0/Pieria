"""Prints the reference the layers I and II file tests check against, as reference.py does for
MP3: for each .mp1 and .mp2 test file, ffmpeg's float decode (`-c:a mp1float` or `mp2float`):
its channels, samples per channel, each channel's RMS, and 48 samples spread over each
channel. Standard library only.

    python3 reference_layers.py > reference-layers.txt
"""

import array
import glob
import math
import os
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))


def decode(path):
    probe = subprocess.run(["ffprobe", "-v", "quiet", "-f", "mp3", "-show_entries", "stream=channels",
                            "-of", "csv=p=0", path], stdout=subprocess.PIPE, check=True)
    channels = int(probe.stdout.split()[0])
    codec = "mp1float" if path.endswith(".mp1") else "mp2float"
    run = subprocess.run(["ffmpeg", "-v", "quiet", "-f", "mp3", "-c:a", codec, "-i", path,
                          "-f", "f32le", "-"], stdout=subprocess.PIPE, check=True)
    pcm = array.array("f")
    pcm.frombytes(run.stdout)
    return [pcm[c::channels] for c in range(channels)]


def main():
    paths = glob.glob(os.path.join(HERE, "*.mp1")) + glob.glob(os.path.join(HERE, "*.mp2"))
    for path in sorted(paths):
        channels = decode(path)
        n = len(channels[0])
        fields = [os.path.basename(path), str(len(channels)), str(n)]
        for samples in channels:
            rms = math.sqrt(sum(v * v for v in samples) / max(1, n))
            points = [samples[(i * 7919) % n] for i in range(48)]
            fields.append("%.7e" % rms)
            fields.append(",".join("%.7e" % v for v in points))
        print(" ".join(fields))


if __name__ == "__main__":
    main()
