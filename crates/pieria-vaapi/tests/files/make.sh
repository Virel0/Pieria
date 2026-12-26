#!/bin/sh
# Makes the streams the VA-API decoder's GPU tests use beside the GPU crate's
# (../../../pieria-gpu/tests/files), encoded by libx264 and libx265 through ffmpeg as a black box
# from ffmpeg's testsrc2, as Annex B byte streams with SEI units dropped. Each is 176x144 or near
# it: drivers refuse smaller pictures. Run it from this folder; the files are committed, so this
# is only needed to change them. NAME.crc holds the CRC-32 of each picture ffmpeg's decoder puts
# out, as NV12, in output order.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
source='testsrc2=size=176x144:rate=24'
lists=$(mktemp -d)
# Scaling matrices that count up in raster order, each from its own start and by two across a
# row, so a list put in any other order decodes differently.
for name in INTRA4X4_LUMA INTRA4X4_CHROMAU INTRA4X4_CHROMAV INTER4X4_LUMA INTER4X4_CHROMAU \
  INTER4X4_CHROMAV INTRA8X8_LUMA INTER8X8_LUMA; do
  n=4
  case $name in *8X8*) n=8 ;; esac
  echo "$name ="
  awk -v n=$n -v s=${#name} 'BEGIN { for (r = 0; r < n; r++) { line = ""
    for (c = 0; c < n; c++) line = line (c ? "," : "") (s + r * n + c * 2); print line } }'
done > "$lists/cqm.txt"

h264() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet "$@" -c:v libx264 -bsf:v filter_units=remove_types=6 -f h264 "$name.h264"
}
# High with those matrices, 8x8 transforms and B-frames.
h264 h264-cqm-176x144 -f lavfi -i "$source" -frames:v 8 -bf 2 \
  -x264-params "cqmfile=$lists/cqm.txt:8x8dct=1"
# Main with CAVLC, three slices a picture and B-frames.
h264 h264-cavlc-176x144 -f lavfi -i "$source" -frames:v 8 -profile:v main -coder 0 -bf 2 \
  -x264-params slices=3
# Constrained Baseline cropped to 174x142 from 176x144.
h264 h264-baseline-174x142 -f lavfi -i "testsrc2=size=174x142:rate=24" -frames:v 6 \
  -profile:v baseline
# Five references with explicit weights on a fade in, then pictures 4 to 6 dropped, leaving a
# gap in frame_num that the decoder fills from the last reference before it.
h264 refs -f lavfi -i "$source" -frames:v 12 -vf fade=in:0:12 -bf 0 -x264-params ref=5:weightp=2
# shellcheck disable=SC2086
ffmpeg $quiet -i refs.h264 -c copy -bsf:v "noise=drop='between(n\,4\,6)'" h264-gaps-176x144.h264
rm refs.h264 && rm -r "$lists"

# Main cropped to 174x142 by the conformance window, with B-frames.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=174x142:rate=24" -frames:v 8 -c:v libx265 \
  -x265-params info=0:log-level=error:bframes=2 -bsf:v 'filter_units=remove_types=39|40' \
  -f hevc hevc-crop-174x142.h265

# Main in coding blocks of 8 samples, 17 of them high: half a row of H.264's macroblocks.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=176x136:rate=24" -frames:v 8 -c:v libx265 \
  -x265-params info=0:log-level=error:bframes=2 -bsf:v 'filter_units=remove_types=39|40' \
  -f hevc hevc-rows-176x136.h265

# Wavefronts, with every slice segment header given an extension of four zero bytes by
# header-extension.py, so each header holds an emulation prevention byte: VA-API counts a
# header's bytes after those are taken out, and only a stream with one tells the two counts apart.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 4 -c:v libx265 \
  -x265-params info=0:log-level=error:bframes=0:keyint=4:wpp=1:ctu=16 \
  -bsf:v 'filter_units=remove_types=39|40' -f hevc plain.h265
ffmpeg -hide_banner -i plain.h265 -c copy -bsf:v trace_headers -f null - 2> plain.trace
python3 header-extension.py plain.h265 hevc-escape-176x144.h265 plain.trace
rm plain.h265 plain.trace

for name in h264-cqm-176x144 h264-cavlc-176x144 h264-baseline-174x142 h264-gaps-176x144; do
  ffmpeg -hide_banner -loglevel error -i "$name.h264" -fps_mode passthrough -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
for name in hevc-crop-174x142 hevc-escape-176x144 hevc-rows-176x136; do
  ffmpeg -hide_banner -loglevel error -i "$name.h265" -fps_mode passthrough -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
