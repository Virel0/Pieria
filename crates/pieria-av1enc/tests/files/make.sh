#!/bin/sh
# Records what a black-box AV1 decoder makes of the encoder's streams, for tests/decode.rs.
# Encodes test pictures pieria-quality keeps (raw testsrc2 video, made by its make.sh) at a few
# quantizers with the av1_encode example, as plain OBU streams; decodes each with ffmpeg's
# libdav1d decoder, which must print nothing; and writes a line per stream to decoded.txt:
#   PICTURE WIDTH HEIGHT BITS QUANTIZER STREAM_CRC DECODED_CRC
# with the CRC-32 (ISO 3309, as zlib computes it) of the stream and of the decoded frames, in
# hex. The test encodes the same pictures and checks both: a stream that changed has to come
# through here again. Run from this folder; needs cargo, ffmpeg with libdav1d and python3.
set -eu
q='-nostdin -hide_banner -loglevel warning -y'
pictures=../../../pieria-quality/tests/files
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cargo build --quiet --release --example av1_encode
encode=../../../../target/release/examples/av1_encode
crc() { python3 -c 'import sys, zlib; print("%08x" % zlib.crc32(open(sys.argv[1], "rb").read()))' "$1"; }
: > decoded.txt
while read -r picture width height bits quantizer; do
  format=yuv420p
  [ "$bits" = 10 ] && format=yuv420p10le
  "$encode" "$pictures/$picture" "$width" "$height" "$bits" "$quantizer" "$tmp/s.obu"
  out=$(ffmpeg $q -f obu -c:v libdav1d -i "$tmp/s.obu" -f rawvideo -pix_fmt "$format" "$tmp/d.yuv" 2>&1)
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
LIST
