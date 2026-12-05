#!/bin/sh
# Makes the zlib and deflate test streams in this folder, with Python's zlib module run as a
# black box: a few KB of made-up text compressed at several levels and with each of zlib's
# strategies, so stored, fixed-code and dynamic-code blocks all appear; the same text as a bare
# deflate stream; and a megabyte of zeros, which compresses to about a kilobyte. Run it from this
# folder; the files are committed, so this is only needed to change them.
set -eu

python3 -I - <<'PY'
import zlib

# Made-up text from a fixed linear congruential generator, so every run gives the same bytes.
words = ("frame track block cluster cue segment codec header stream sample "
         "subtitle chapter tag attachment timestamp duration keyframe lacing").split()
state = 12345
lines = []
for _ in range(160):
    line = []
    for _ in range(8):
        state = (state * 1103515245 + 12345) % 2**31
        line.append(words[state % len(words)])
    lines.append(" ".join(line))
text = ("\n".join(lines) + "\n").encode()
open("text.txt", "wb").write(text)

for level in (0, 1, 6, 9):
    open(f"text-{level}.zz", "wb").write(zlib.compress(text, level))
for name, strategy in (("fixed", zlib.Z_FIXED), ("huffman", zlib.Z_HUFFMAN_ONLY),
                       ("rle", zlib.Z_RLE)):
    c = zlib.compressobj(9, zlib.DEFLATED, 15, 9, strategy)
    open(f"text-{name}.zz", "wb").write(c.compress(text) + c.flush())
c = zlib.compressobj(6, zlib.DEFLATED, -15)
open("text.deflate", "wb").write(c.compress(text) + c.flush())
open("zeros.zz", "wb").write(zlib.compress(bytes(1 << 20), 9))
PY
