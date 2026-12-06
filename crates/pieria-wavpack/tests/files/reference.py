"""Checks ffmpeg's decode of every test file against the source it was encoded from, sample for
sample (floats bit for bit), and prints the reference the file tests check against: the file's
name, channels, sample type (bits of integers, or "float"), samples per channel, and the FNV-1a
64 hash of the decoded samples, interleaved, each as 4 little-endian bytes: integers shifted up
to 32 bits (ffmpeg's `-f s32le`), floats as they are (`-f f32le`). Standard library only.

    python3 reference.py > reference.txt
"""

import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# Each file, its source, and its samples' type.
SOURCES = {
    "mono8.wv": ("mono8.wav", "8"),
    "stereo16-0.wv": ("chirp16.wav", "16"),
    "stereo16-3.wv": ("chirp16.wav", "16"),
    "stereo16-8.wv": ("chirp16.wav", "16"),
    # ffmpeg's encoder takes 24-bit audio as 32-bit samples with 8 zero bits.
    "stereo24.wv": ("chirp24.wav", "32"),
    "stereo32.wv": ("chirp32.wav", "32"),
    "float.wv": ("float.wav", "float"),
    "float-special.wv": ("special.wav", "float"),
    "float-whole.wv": ("whole.wav", "float"),
    "clicks.wv": ("clicks.wav", "16"),
    "surround.wv": ("surround.wav", "16"),
    "wide.wv": ("wide.wav", "16"),
    "false-stereo.wv": ("dual.wav", "16"),
    "odd-rate.wv": ("odd.wav", "16"),
    "stereo16.mka": ("chirp16.wav", "16"),
    "surround.mka": ("surround.wav", "16"),
}


def run(args):
    return subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          check=True).stdout


def decode(path, kind):
    return run(["ffmpeg", "-v", "quiet", "-i", path, "-f",
                "f32le" if kind == "float" else "s32le", "-"])


def fnv(data):
    h = 0xCBF29CE484222325
    for byte in data:
        h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def main():
    for name, (source, kind) in SOURCES.items():
        path = os.path.join(HERE, name)
        ours = decode(path, kind)
        original = decode(os.path.join(HERE, source), kind)
        if ours != original:
            sys.exit("%s: ffmpeg's decode differs from the source" % name)
        channels = int(run(["ffprobe", "-v", "quiet", "-show_entries", "stream=channels",
                            "-of", "csv=p=0", path]).split()[0])
        print(name, channels, kind, len(ours) // 4 // channels, "%016x" % fnv(ours))


if __name__ == "__main__":
    main()
