#!/bin/sh
# Records what ffmpeg's H.264 decoder, as a black box, makes of the encoder's streams, for
# tests/decode.rs. Encodes moving pictures made by the formulas below with the h264_encode
# example, decodes each stream with ffmpeg, which must print nothing, and writes a line per
# stream to decoded.txt:
#   PICTURE WIDTH HEIGHT QP KEY_INTERVAL FRAMES STREAM_CRC DECODED_CRC
# with the CRC-32 (ISO 3309, as zlib computes it) of the stream and of the decoded frames as
# nv12, in hex. The test makes the same pictures and checks both: a stream that changed has to
# come through here again. Run from this folder; needs cargo, ffmpeg and python3.
#
# Per frame f and plane p (s = 1 for luma, 2 for chroma), positions are in sixteenths of a luma
# sample, X = 16sx and Y = 16sy; for `pan` X += 38f and Y -= 26f; for `zoom` X = (64X + 8wf) /
# (64 + f) and Y = (64Y + 8hf) / (64 + f). The sample is 20 + T(X, 640, 90) + T(Y + X / 3, 448,
# 70) + T(X - 2Y + 448p, 1024, 60), with T(t, P, A) = |2 (t mod P) - P| * A / P, divisions
# rounding down. For `noise` it is h xor (h >> 15), its lowest 8 bits, of h = (2654435761x +
# 2246822519y + 3266489917p + 668265263f) mod 2^32. `parts` is `pan` whose 24 x 24 luma squares
# move apart: in every other one, checkered, it is X -= 52f and Y += 32f.
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cargo build --quiet --release --example h264_encode
encode=../../../../target/release/examples/h264_encode
[ -z "${CARGO_TARGET_DIR:-}" ] || encode=$CARGO_TARGET_DIR/release/examples/h264_encode
crc() { python3 -c 'import sys, zlib; print("%08x" % zlib.crc32(open(sys.argv[1], "rb").read()))' "$1"; }
moving() {
  python3 - "$@" <<'PY'
import sys
kind = sys.argv[1]
w, h, frames, out = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
def tri(t, period, amp):
    return abs(2 * (t % period) - period) * amp // period
def sample(f, p, s, x, y):
    if kind == "noise":
        n = (2654435761 * x + 2246822519 * y + 3266489917 * p + 668265263 * f) & 0xFFFFFFFF
        return (n ^ (n >> 15)) & 255
    X, Y = 16 * s * x, 16 * s * y
    if kind == "zoom":
        X, Y = (64 * X + 8 * w * f) // (64 + f), (64 * Y + 8 * h * f) // (64 + f)
    elif kind == "parts" and (s * x // 24 + s * y // 24) % 2:
        X, Y = X - 52 * f, Y + 32 * f
    else:
        X, Y = X + 38 * f, Y - 26 * f
    return 20 + tri(X, 640, 90) + tri(Y + X // 3, 448, 70) + tri(X - 2 * Y + 448 * p, 1024, 60)
data = bytearray()
for f in range(frames):
    data += bytes(sample(f, 0, 1, x, y) for y in range(h) for x in range(w))
    data += bytes(sample(f, p, 2, x, y) for y in range(h // 2) for x in range(w // 2) for p in (1, 2))
open(out, "wb").write(data)
PY
}
: > "$tmp/decoded.txt"
while read -r picture width height qp interval frames; do
  moving "$picture" "$width" "$height" "$frames" "$tmp/p.nv12"
  "$encode" "$tmp/p.nv12" "$width" "$height" 25 "$qp" "$tmp/s.h264" 1 "$interval"
  out=$(ffmpeg -nostdin -hide_banner -loglevel warning -y -i "$tmp/s.h264" -pix_fmt nv12 \
    -f rawvideo "$tmp/d.nv12" 2>&1)
  if [ -n "$out" ]; then
    echo "$picture $width $height at $qp: the decoder said: $out" >&2
    exit 1
  fi
  echo "$picture $width $height $qp $interval $frames $(crc "$tmp/s.h264") $(crc "$tmp/d.nv12")" \
    >> "$tmp/decoded.txt"
done <<'LIST'
pan 64 48 28 0 6
pan 130 98 22 4 10
pan 2 2 30 0 3
pan 16 16 12 1 3
pan 4096 16 34 0 3
pan 18 400 26 0 4
parts 144 112 20 0 6
parts 144 112 32 3 7
zoom 176 144 16 0 5
zoom 176 144 37 0 8
zoom 98 66 51 2 5
noise 64 48 0 2 4
noise 80 64 9 0 3
noise 96 80 18 0 3
noise 80 64 45 0 4
LIST
mv "$tmp/decoded.txt" decoded.txt
