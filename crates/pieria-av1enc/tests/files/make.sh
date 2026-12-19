#!/bin/sh
# Records what a black-box AV1 decoder makes of the encoder's streams, for tests/decode.rs
# (single pictures as key frames) and tests/sequences.rs (sequences of key and inter frames).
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
#
# The sequences go to sequences.txt, a line each, so that every one changes from frame to
# frame (pieria-quality's other 64 × 36 pictures repeat one frame, so they aren't used here):
#   PICTURE WIDTH HEIGHT BITS QUANTIZER KEY_INTERVAL FRAMES STREAM_CRC DECODED_CRC
# coding every frame of a test picture file, or FRAMES frames of a moving pattern made by
# `moving` below, which tests/sequences.rs repeats in integers alone: `pan` moves a pattern
# of triangle waves 2.375 samples left and 1.625 down a frame, `zoom` magnifies it about the
# centre by 1 + f / 64 at frame f, and `noise` is the hash noise above with
# 668265263f added to h.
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
# moving KIND WIDTH HEIGHT BITS FRAMES OUT: per frame f and plane p (s = 1 for luma, 2 for
# chroma), positions in sixteenths of a luma sample X = 16sx, Y = 16sy, then for pan
# X += 38f, Y -= 26f, for zoom X = (64X + 8wf) / (64 + f), Y = (64Y + 8hf) / (64 + f);
# the sample is 20 + T(X, 640, 90) + T(Y + X / 3, 448, 70) + T(X - 2Y + 448p, 1024, 60),
# with T(t, P, A) = |2 (t mod P) - P| · A / P, divisions rounding down and mod of the
# divisor's sign; times 4 plus (x + y) mod 4 at 10 bits.
moving() {
  python3 - "$@" <<'PY'
import sys
kind = sys.argv[1]
w, h, bits, frames, out = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]), sys.argv[6]
def tri(t, period, amp):
    return abs(2 * (t % period) - period) * amp // period
data = bytearray()
for f in range(frames):
    for p, (pw, ph, s) in enumerate([(w, h, 1), ((w + 1) // 2, (h + 1) // 2, 2), ((w + 1) // 2, (h + 1) // 2, 2)]):
        for y in range(ph):
            for x in range(pw):
                if kind == "noise":
                    n = (2654435761 * x + 2246822519 * y + 3266489917 * p + 668265263 * f) & 0xFFFFFFFF
                    v = (n ^ (n >> 15)) & ((1 << bits) - 1)
                else:
                    X, Y = 16 * s * x, 16 * s * y
                    if kind == "pan":
                        X, Y = X + 38 * f, Y - 26 * f
                    else:
                        X, Y = (64 * X + 8 * w * f) // (64 + f), (64 * Y + 8 * h * f) // (64 + f)
                    v = 20 + tri(X, 640, 90) + tri(Y + X // 3, 448, 70) + tri(X - 2 * Y + 448 * p, 1024, 60)
                    if bits == 10:
                        v = v * 4 + (x + y) % 4
                data += v.to_bytes(2, "little") if bits > 8 else bytes([v])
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
: > sequences.txt
# sequence TOOLS PICTURE WIDTH HEIGHT BITS QUANTIZER KEY_INTERVAL FRAMES: encodes and decodes
# one sequence and prints its line, without TOOLS when that is `none`. TOOLS may end in
# @BITS, a target of BITS a second at 25 frames a second. The frames are split into tiles as
# the environment's TILES says (the av1_encode example's TILES), or are one tile, and searched
# at the environment's PRESET, or preset 0.
sequence() {
  tools=$1 picture=$2 width=$3 height=$4 bits=$5 quantizer=$6 interval=$7 frames=$8
  case $tools in
    *@*) filters=${tools%@*} rate=${tools#*@} ;;
    *) filters=$tools rate=- ;;
  esac
  source="$pictures/$picture"
  if [ "$picture" = pan ] || [ "$picture" = zoom ] || [ "$picture" = noise ]; then
    moving "$picture" "$width" "$height" "$bits" "$frames" "$tmp/p.yuv"
    source="$tmp/p.yuv"
  fi
  "$encode" "$source" "$width" "$height" "$bits" "$quantizer" "$tmp/s.obu" - "$interval" \
    "$filters" "$rate" "${TILES:--}" 1 "${PRESET:-0}"
  out=$(dav1d -q -i "$tmp/s.obu" -o "$tmp/d.yuv" 2>&1)
  if [ -n "$out" ]; then
    echo "$picture at $quantizer with $tools: the decoder said: $out" >&2
    exit 1
  fi
  prefix=""
  if [ "$tools" != none ]; then
    prefix="$tools "
  fi
  echo "$prefix$picture $width $height $bits $quantizer $interval $frames $(crc "$tmp/s.obu") $(crc "$tmp/d.yuv")"
}
sequences=$(cat <<'LIST'
odd8.yuv 45 31 8 90 10 3
noise8.yuv 64 36 8 30 10 3
zoom 64 36 8 60 10 3
pan 64 36 10 100 2 3
zoom 45 31 10 220 10 3
pan 128 96 8 100 10 6
pan 200 130 10 40 3 4
pan 1 1 8 100 10 3
pan 1024 72 8 180 10 2
zoom 129 67 8 160 10 5
zoom 96 64 10 255 10 4
noise 64 48 10 1 10 3
LIST
)
echo "$sequences" | while read -r line; do
  # shellcheck disable=SC2086 # the fields of the line, split on purpose
  sequence none $line >> sequences.txt
done
# The same sequences with in-loop filters go to filtered.txt, a line per sequence and set of
# filters: the av1_encode example's TOOLS, then the fields of sequences.txt.
: > filtered.txt
for tools in deblock cdef deblock,cdef restoration all; do
  echo "$sequences" | while read -r line; do
    # shellcheck disable=SC2086 # the fields of the line, split on purpose
    sequence "$tools" $line >> filtered.txt
  done
done
# Sequences sized to a target bit rate, each frame at its own quantizer.
rated=$(cat <<'LIST'
pan 128 96 8 220 20 12
zoom 96 64 10 160 5 8
noise 64 48 8 40 4 6
LIST
)
for tools in none@60000 all@60000 all@400000; do
  echo "$rated" | while read -r line; do
    # shellcheck disable=SC2086 # the fields of the line, split on purpose
    sequence "$tools" $line >> filtered.txt
  done
done
# Sequences split into tiles go to tiles.txt, a line each: the av1_encode example's TILES and
# TOOLS, then the fields of sequences.txt. Uniform and non-uniform spacing, one row and one
# column of tiles, several tile groups, CDFs carried from frame to frame, and a frame wider
# than one tile holds (4160 samples, two columns at least).
: > tiles.txt
tiled=$(cat <<'LIST'
u:1:1 all pan 200 130 8 100 10 4
u:2:0 none zoom 200 130 10 160 3 5
u:0:2:g2 deblock,cdef pan 128 96 8 100 10 6
s:1,3:1,2 all zoom 200 130 8 60 10 3
s:2,1,1:3:carry all pan 200 130 10 40 3 4
u:7:7:g99:carry all zoom 129 67 8 160 10 5
s:1,1:1,1:g3:carry restoration pan 65 70 8 120 10 3
u:1:1:carry all@60000 pan 128 96 8 220 20 12
- none pan 4160 72 8 180 10 2
u:2:0:carry all noise 260 48 10 1 10 3
LIST
)
echo "$tiled" | while read -r tiles tools line; do
  # shellcheck disable=SC2086 # the fields of the line, split on purpose
  out=$(TILES=$tiles sequence "$tools" $line)
  if [ "$tools" = none ]; then
    out="none $out"
  fi
  echo "$tiles $out" >> tiles.txt
done
# Sequences at the faster presets go to presets.txt, a line each: the preset, the
# av1_encode example's TILES and TOOLS, then the fields of sequences.txt.
: > presets.txt
fast=$(cat <<'LIST'
- all pan 128 96 8 100 10 6
- all zoom 129 67 10 160 3 5
- none noise 64 48 8 40 10 3
u:1:1:carry all@60000 pan 128 96 8 220 20 12
s:2,1,1:3 deblock,cdef zoom 200 130 8 60 10 4
LIST
)
for preset in 1 2 3 4; do
  echo "$fast" | while read -r tiles tools line; do
    # shellcheck disable=SC2086 # the fields of the line, split on purpose
    out=$(PRESET=$preset TILES=$tiles sequence "$tools" $line)
    if [ "$tools" = none ]; then
      out="none $out"
    fi
    echo "$preset $tiles $out" >> presets.txt
  done
done
# The same sequences at preset 5, the fast search, go to fast.txt in the same form, for
# tests/fast.rs.
: > fast.txt
echo "$fast" | while read -r tiles tools line; do
  # shellcheck disable=SC2086 # the fields of the line, split on purpose
  out=$(PRESET=5 TILES=$tiles sequence "$tools" $line)
  if [ "$tools" = none ]; then
    out="none $out"
  fi
  echo "5 $tiles $out" >> fast.txt
done
# Noise four superblock rows tall, for preset 5 alone: its inter frames keep intra blocks in
# every row of superblocks, which the rows after predict from.
echo "- deblock noise 264 200 8 40 10 3" | while read -r tiles tools line; do
  # shellcheck disable=SC2086 # the fields of the line, split on purpose
  echo "5 $tiles $(PRESET=5 TILES=$tiles sequence "$tools" $line)" >> fast.txt
done
