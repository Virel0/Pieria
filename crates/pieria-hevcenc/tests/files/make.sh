#!/bin/sh
# Records what ffmpeg's H.265 decoder, as a black box, makes of the encoder's streams, for
# tests/decode.rs. Encodes moving pictures made by the formulas below with the hevc_encode
# example, decodes each stream with ffmpeg, which must print nothing, and writes a line per
# stream to decoded.txt:
#   PICTURE WIDTH HEIGHT BITS QUANTISER KEY_INTERVAL BETWEEN FRAMES STREAM_CRC DECODED_CRC
# at a frame a second, QUANTISER, KEY_INTERVAL, BETWEEN and BITS being the example's, and the
# CRCs the CRC-32 (ISO 3309, as zlib computes it) of the stream and of the decoded frames as
# nv12, or as p010le at 10 bits, in hex. The test makes the same pictures and checks both: a
# stream that changed has to come through here again. Run from this folder; needs cargo, ffmpeg
# and python3.
#
# Per frame f and plane p (s = 1 for luma, 2 for chroma), positions are in sixteenths of a luma
# sample, X = 16sx and Y = 16sy; for `pan` X += 38f and Y -= 26f, for `fast` X += 400f and
# Y -= 300f, and for `still` neither moves. The sample is 20 + T(X, 640, 90) + T(Y + X / 3,
# 448, 70) + T(X - 2Y + 448p, 1024, 60), at most 255, with T(t, P, A) = |2 (t mod P) - P| * A /
# P, divisions rounding down. For `noise` it is h xor (h >> 15), its lowest 8 bits, of h =
# (2654435761x + 2246822519y + 3266489917p + 668265263f) mod 2^32. `parts` is `pan` whose 24 x
# 24 luma squares move apart: in every other one, checkered, it is X -= 52f and Y += 32f.
# `cuts` is `pan`, and in every other five frames 255 less `parts`. At 10 bits a sample v
# becomes 4v + (v mod 4), in the high bits of two bytes, the low byte first.
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cargo build --quiet --release --example hevc_encode
encode=../../../../target/release/examples/hevc_encode
[ -z "${CARGO_TARGET_DIR:-}" ] || encode=$CARGO_TARGET_DIR/release/examples/hevc_encode
crc() { python3 -c 'import sys, zlib; print("%08x" % zlib.crc32(open(sys.argv[1], "rb").read()))' "$1"; }
moving() {
  python3 - "$@" <<'PY'
import sys
kind = sys.argv[1]
w, h, bits, frames, out = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]), sys.argv[6]
def tri(t, period, amp):
    return abs(2 * (t % period) - period) * amp // period
def sample(f, p, s, x, y, kind=kind):
    if kind == "noise":
        n = (2654435761 * x + 2246822519 * y + 3266489917 * p + 668265263 * f) & 0xFFFFFFFF
        return (n ^ (n >> 15)) & 255
    if kind == "cuts" and f // 5 % 2:
        return 255 - sample(f, p, s, x, y, "parts")
    X, Y = 16 * s * x, 16 * s * y
    if kind == "still":
        pass
    elif kind == "parts" and (s * x // 24 + s * y // 24) % 2:
        X, Y = X - 52 * f, Y + 32 * f
    elif kind == "fast":
        X, Y = X + 400 * f, Y - 300 * f
    else:
        X, Y = X + 38 * f, Y - 26 * f
    v = 20 + tri(X, 640, 90) + tri(Y + X // 3, 448, 70) + tri(X - 2 * Y + 448 * p, 1024, 60)
    return min(v, 255)
def put(v):
    if bits == 8:
        return bytes([v])
    return (((v << 2 | v & 3) << 6) & 0xFFFF).to_bytes(2, "little")
data = bytearray()
for f in range(frames):
    for y in range(h):
        for x in range(w):
            data += put(sample(f, 0, 1, x, y))
    for y in range(h // 2):
        for x in range(w // 2):
            data += put(sample(f, 1, 2, x, y)) + put(sample(f, 2, 2, x, y))
open(out, "wb").write(data)
PY
}
: > "$tmp/decoded.txt"
while read -r picture width height bits quantiser interval between frames; do
  moving "$picture" "$width" "$height" "$bits" "$frames" "$tmp/p.raw"
  "$encode" "$tmp/p.raw" "$width" "$height" 1 "$quantiser" "$tmp/s.hevc" 1 "$interval" \
    "$between" "$bits"
  format=nv12
  [ "$bits" = 8 ] || format=p010le
  out=$(ffmpeg -nostdin -hide_banner -loglevel warning -y -r 25 -i "$tmp/s.hevc" \
    -pix_fmt "$format" -f rawvideo "$tmp/d.raw" 2>&1)
  if [ -n "$out" ]; then
    echo "$picture $width $height at $quantiser: the decoder said: $out" >&2
    exit 1
  fi
  echo "$picture $width $height $bits $quantiser $interval $between $frames" \
    "$(crc "$tmp/s.hevc") $(crc "$tmp/d.raw")" >> "$tmp/decoded.txt"
done <<'LIST'
pan 64 48 8 28 0 0 6
pan 130 98 8 22 4 0 9
pan 16 16 8 12 1 0 3
pan 18 16 8 30 0 3 6
pan 336 16 8 34 0 2 5
pan 18 200 8 26 0 1 5
parts 144 112 8 20 0 0 6
parts 144 112 8 32 3 3 9
parts 96 64 10 27 0 3 9
parts 66 38 10 35 4 2 8
fast 176 144 8 30 0 3 6
fast 96 80 10 24 0 1 5
still 64 64 8 30 0 3 9
still 72 40 10 40 0 0 4
cuts 96 64 8 26 0 3 12
cuts 96 64 10 33 6 2 12
noise 64 48 8 0 2 0 4
noise 64 48 8 51 0 3 5
noise 48 32 10 0 0 1 3
noise 32 48 10 51 0 2 4
pan 64 48 8 51 0 3 6
pan 64 48 10 1 0 3 5
parts 208 136 8 29 0 3 7
parts 136 208 10 31 5 3 7
pan 258 34 8 23 0 2 6
LIST
mv "$tmp/decoded.txt" decoded.txt
