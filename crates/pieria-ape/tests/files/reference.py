"""Checks the maker's decode of every test file, and ffmpeg's of those it decodes, against the
source it was made from, byte for byte, and prints the reference the file tests check against:
the file's name, channels, sample type (bits of integers, or "float"), samples per channel, and
the FNV-1a 64 hash of the samples, interleaved, each as 4 little-endian bytes: integers shifted
up to 32 bits (ffmpeg's `-f s32le`), floats as they are (`-f f32le`). Run by make.sh.

    python3 reference.py /path/to/mac > reference.txt
"""
import glob
import subprocess
import sys


def run(args):
    return subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout


def decode(path, kind):
    return run(["ffmpeg", "-v", "quiet", "-i", path, "-f",
                "f32le" if kind == "float" else "s32le", "-"])


def fnv(data):
    h = 0xCBF29CE484222325
    for byte in data:
        h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def main():
    for path in sorted(glob.glob("*.ape")):
        source = path[:-4] + ".wav"
        said = run(["ffprobe", "-v", "quiet", "-show_entries", "stream=channels,sample_fmt,"
                    "bits_per_sample", "-of", "default=nk=1:nw=1", source]).split()
        kind = "float" if said[0] == b"flt" else said[2].decode()
        channels = int(said[1])
        original = decode(source, kind)
        run([sys.argv[1], path, "decoded.wav", "-d"])
        if decode("decoded.wav", kind) != original:
            sys.exit(f"{path}: the maker's decode differs from the source")
        theirs = channels <= 2 and kind not in ("32", "float") and path != "wrapped.ape"
        if theirs and decode(path, kind) != original:
            sys.exit(f"{path}: ffmpeg's decode differs from the source")
        print(path, channels, kind, len(original) // 4 // channels, f"{fnv(original):016x}")


if __name__ == "__main__":
    main()
