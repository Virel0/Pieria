#!/bin/sh
# Makes the MPEG-4 Part 2 files the tests decode, and what ffmpeg's decoder makes of each: a
# per-frame checksum list (`-f framecrc`, Adler-32 of each frame's planes). The encodes come from
# ffmpeg's own mpeg4 encoder and from Xvid through it, fed testsrc2, a few frames at tiny sizes; the
# rest from the crate's test writer (`src/synth.rs`). ffmpeg decodes the encodes with its
# floating-point inverse DCT (`-idct faani`), the closest to an exact transform, and with `-flags
# +bitexact`, without which it leaves out what weighted blocks do against drift; and the test writer's
# streams with its default, as their DC-only blocks give every exact transform the same samples. Run
# it from this folder, with an ffmpeg that has libxvid for `xvid.m4v`; the files are committed, so
# this is only needed to change them.
set -eu

quiet='-nostdin -hide_banner -loglevel error -y'

# $1 name, $2 size, $3 frames, then options for the encoder.
encode() {
  name=$1 size=$2 frames=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=25" -frames:v "$frames" -c:v mpeg4 "$@" \
    -f m4v "$name.m4v"
}

# $1 name, then options for the decoder.
crc() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -threads 1 "$@" -f m4v -i "$name.m4v" -fps_mode passthrough -f framecrc - |
    grep -v '^#' > "$name.crc"
}

encode simple 64x48 9 -g 6 -q:v 4 -mbd rd -flags +mv4+aic
encode advanced 64x48 9 -g 6 -q:v 3 -bf 2 -mbd rd -flags +mv4+aic+qpel
encode packets 64x48 9 -g 6 -q:v 4 -ps 60 -mbd rd -flags +mv4+aic
encode partitioned 64x48 9 -g 6 -q:v 4 -ps 60 -data_partitioning 1 -mbd rd -flags +mv4+aic
encode interlaced 64x64 9 -g 6 -q:v 4 -bf 2 -vf setfield=tff -flags +ildct+ilme+aic -alternate_scan 1
encode weighted 64x48 9 -g 6 -q:v 2 -bf 2 -mpeg_quant 1
encode matrices 64x48 9 -g 6 -q:v 3 -mpeg_quant 1 -intra_matrix "$(seq 8 71 | paste -sd , -)" \
  -inter_matrix "$(seq 80 -1 17 | paste -sd , -)"
encode uneven 50x38 9 -g 6 -q:v 4 -bf 2 -flags +mv4
if ffmpeg -hide_banner -encoders 2> /dev/null | grep -q libxvid; then
  encode xvid 64x48 12 -g 12 -q:v 4 -bf 2 -c:v libxvid -gmc 1 -flags +mv4+qpel+aic
fi
for name in simple advanced packets partitioned interlaced weighted matrices uneven xvid; do
  crc "$name" -idct faani -flags +bitexact
done

(cd ../.. && cargo test --release --lib -- --ignored write_synthetic_streams)
for name in half half-b half-fields half-fields-b quarter quarter-b quarter-fields \
  quarter-fields-b global-0 global-1 global-2 global-3; do
  crc "$name"
done
# Their DC terms can lie half way between two samples, where this transform rounds up as Pieria does.
for name in apart apart-b apart-fields-b; do
  crc "$name" -idct int
done
