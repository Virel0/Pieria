"""Prints the reference the file tests check against: for each test file, ffmpeg's float
decode (`-c:a mp3float`, without gapless trimming): its channels, samples per channel, each
channel's RMS, and 48 samples spread over each channel. Standard library only.

    python3 reference.py > reference.txt
"""

import array
import glob
import math
import os
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))


def decode(path):
    probe = subprocess.run(["ffprobe", "-v", "quiet", "-show_entries", "stream=channels",
                            "-of", "csv=p=0", path], stdout=subprocess.PIPE, check=True)
    channels = int(probe.stdout.split()[0])
    run = subprocess.run(["ffmpeg", "-v", "quiet", "-flags2", "+skip_manual", "-c:a",
                          "mp3float", "-i", path, "-f", "f32le", "-"], stdout=subprocess.PIPE,
                         check=True)
    pcm = array.array("f")
    pcm.frombytes(run.stdout)
    return [pcm[c::channels] for c in range(channels)]


def main():
    for path in sorted(glob.glob(os.path.join(HERE, "*.mp3"))):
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
