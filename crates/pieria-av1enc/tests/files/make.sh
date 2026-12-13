#!/bin/sh
# Records what a black-box AV1 decoder makes of the encoder's streams, for tests/decode.rs.
# Encodes test pictures pieria-quality keeps (raw testsrc2 video, made by its make.sh) at a few
# quantizers with the av1_encode example, as plain OBU streams; decodes each with dav1d, which
# must print nothing; and writes a line per stream to decoded.txt:
#   PICTURE WIDTH HEIGHT BITS QUANTIZER STREAM_CRC DECODED_CRC
# with the CRC-32 (ISO 3309, as zlib computes it) of the stream and of the decoded frames, in
# hex. A picture named `synthetic` is one frame made by the formula below, which
# tests/decode.rs's `synthetic` repeats, for sizes the test pictures don't cover: one sample,
# several superblocks each way, and 64 superblocks across, the widest one tile holds. One
# named `noise` is full-scale noise from a hash, so fine that the frame must be coded again
# coarser to stay within its level's least compression ratio. The test
# encodes the same pictures and checks both: a stream that changed has to come through here
# again. Run from this folder; needs cargo, dav1d and python3. ffmpeg's libdav1d decoder gives
# the same frames, but its raw video writer warns about the bit rate of tiny frames.
set -eu
pictures=../../../pieria-quality/tests/files
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cargo build --quiet --release --example av1_encode
encode=../../../../target/release/examples/av1_encode
crc() { python3 -c 'import sys, zlib; print("%08x" % zlib.crc32(open(sys.argv[1], "rb").read()))' "$1"; }
# synthetic KIND WIDTH HEIGHT BITS OUT: per plane p, sample (x, y) is, for `synthetic`,
# (3x^2 + 5y^2 + 7xy + 91p + (13x xor 29y)) mod 251, times 4 plus (x + y) mod 4 at 10 bits;
# for `noise`, h = (2654435761x + 2246822519y + 3266489917p) mod 2^32, then h xor (h >> 15),
# masked to the bit depth.
synthetic() {
  python3 - "$@" <<'PY'
import sys
kind = sys.argv[1]
w, h, bits, out = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
data = bytearray()
for p, (pw, ph) in enumerate([(w, h), ((w + 1) // 2, (h + 1) // 2), ((w + 1) // 2, (h + 1) // 2)]):
    for y in range(ph):
        for x in range(pw):
            if kind == "noise":
                n = (2654435761 * x + 2246822519 * y + 3266489917 * p) & 0xFFFFFFFF
                v = (n ^ (n >> 15)) & ((1 << bits) - 1)
            else:
                v = (3 * x * x + 5 * y * y + 7 * x * y + 91 * p + ((13 * x) ^ (29 * y))) % 251
                if bits == 10:
                    v = v * 4 + (x + y) % 4
            data += v.to_bytes(2, "little") if bits == 10 else bytes([v])
open(out, "wb").write(data)
PY
}
: > decoded.txt
while read -r picture width height bits quantizer; do
  source="$pictures/$picture"
  if [ "$picture" = synthetic ] || [ "$picture" = noise ]; then
    synthetic "$picture" "$width" "$height" "$bits" "$tmp/p.yuv"
    source="$tmp/p.yuv"
  fi
  "$encode" "$source" "$width" "$height" "$bits" "$quantizer" "$tmp/s.obu"
  out=$(dav1d -q -i "$tmp/s.obu" -o "$tmp/d.yuv" 2>&1)
  if [ -n "$out" ]; then
    echo "$picture at $quantizer: the decoder said: $out" >&2
    exit 1
  fi
  echo "$picture $width $height $bits $quantizer $(crc "$tmp/s.obu") $(crc "$tmp/d.yuv")" >> decoded.txt
done <<'LIST'
source8.yuv 64 36 8 1
source8.yuv 64 36 8 60
source8.yuv 64 36 8 140
source8.yuv 64 36 8 255
noise8.yuv 64 36 8 30
odd8.yuv 45 31 8 90
odd-noise8.yuv 45 31 8 200
source10.yuv 64 36 10 1
source10.yuv 64 36 10 100
blur10.yuv 64 36 10 220
synthetic 1 1 8 100
synthetic 129 67 8 60
synthetic 200 130 10 160
synthetic 200 130 10 255
synthetic 4096 72 8 180
noise 64 48 10 1
LIST
