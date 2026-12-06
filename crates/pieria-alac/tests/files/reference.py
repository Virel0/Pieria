"""Checks every test file against its source and two decoders, and prints the reference the file
tests check against. For each file: ffmpeg's decode (`-f s32le`), Apple's (`afconvert -d LEI32`,
which can't read Matroska), and the source the encoder was given, read through ffmpeg. The
decoders must agree sample for sample, channels matched one to one (ffmpeg reorders
multichannel audio, Apple keeps the stream's order), and their audio must start with the
source's, channels matched likewise; anything after it must be silence. The line printed: the
file's name, channels, bit depth, samples per channel, and the FNV-1a 64 hash of the decoded
samples in the stream's order, interleaved, each a 32-bit little-endian integer shifted up to
32 bits (Apple's output, or ffmpeg's where Apple can't read the file). Standard library only.

    python3 reference.py > reference.txt
"""

import array
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

SOURCES = {
    "ff-mono16.m4a": "sine.wav",
    "ff-stereo24.m4a": "chirp24.wav",
    "ff-escaped.m4a": "noise.wav",
    "ff-surround.m4a": "surround.wav",
    "ff.mka": "chirp16.wav",
    "at-stereo16.m4a": "chirp16.wav",
    "af-clicks.m4a": "clicks.wav",
    "af-stereo20.m4a": "chirp20.wav",
    "af-stereo24.m4a": "chirp24.wav",
    "af-stereo32.m4a": "chirp32.wav",
    "af-surround.m4a": "surround.wav",
    "ff-wide.m4a": "wide.wav",
    "af-frames352.m4a": "chirp16.wav",
}


def run(args):
    return subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          check=True).stdout


def probe(path, entry):
    return run(["ffprobe", "-v", "quiet", "-select_streams", "a:0", "-show_entries",
                "stream=" + entry, "-of", "csv=p=0", path]).split()[0].decode()


def planar(raw, channels):
    pcm = array.array("i")
    pcm.frombytes(raw[:len(raw) // 4 * 4])
    return [pcm[c::channels] for c in range(channels)]


def ffmpeg(path, channels):
    return planar(run(["ffmpeg", "-v", "quiet", "-i", path, "-f", "s32le", "-"]), channels)


def apple(path, channels):
    out = path + ".apple.wav"
    run(["afconvert", "-f", "WAVE", "-d", "LEI32", path, out])
    data = open(out, "rb").read()
    os.remove(out)
    return planar(data[data.find(b"data") + 8:], channels)


def match(a, b, what):
    """For each channel of `a`, the channel of `b` it starts with; fails unless one to one."""
    pairs = []
    for x in a:
        found = [j for j, y in enumerate(b) if list(x[:len(y)]) == list(y[:len(x)])]
        if not found:
            sys.exit("%s: a channel matches none" % what)
        pairs.append(found[0])
    if sorted(pairs) != list(range(len(b))):
        sys.exit("%s: channels don't match one to one" % what)
    return pairs


def fnv(channels):
    h = 0xCBF29CE484222325
    for frame in zip(*channels):
        for s in frame:
            for byte in (s & 0xFFFFFFFF).to_bytes(4, "little"):
                h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def main():
    for name, source in SOURCES.items():
        path = os.path.join(HERE, name)
        n = int(probe(path, "channels"))
        depth = int(probe(path, "bits_per_raw_sample"))
        ours = ffmpeg(path, n)
        theirs = ours
        if not name.endswith(".mka"):
            theirs = apple(path, n)
            if len(theirs[0]) != len(ours[0]):
                sys.exit("%s: the decoders differ in length" % name)
            match(theirs, ours, name)
        if source:
            original = ffmpeg(os.path.join(HERE, source), n)
            match(theirs, original, name + " against its source")
            if any(any(c[len(original[0]):]) for c in theirs):
                sys.exit("%s: audio past the source's end" % name)
        print(name, n, depth, len(theirs[0]), "%016x" % fnv(theirs))


if __name__ == "__main__":
    main()
