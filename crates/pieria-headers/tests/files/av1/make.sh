#!/bin/sh
# Makes the AV1 streams in this folder with ffmpeg's libsvtav1 encoder run as a black box, a few
# frames of a generated picture each, in the low overhead format (.obu), and records what
# ffmpeg's trace_headers filter prints for their OBU, sequence, frame and tile group headers
# (NAME.trace: bit position, field, bits, value; bits "-" for a value ffmpeg works out), which
# the tests compare with Pieria's reading, and what ffprobe shows of each frame it puts out
# (NAME.frames). Run it from this folder; the files are committed, so this is only needed to
# change them.
set -eu

quiet='-hide_banner -loglevel error -y'
pattern() { printf 'testsrc2=size=%s:rate=24' "$1"; }

encode() {
  name=$1
  size=$2
  frames=$3
  preset=$4
  params=$5
  shift 5
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(pattern "$size")" -frames:v "$frames" "$@" -c:v libsvtav1 \
    -preset "$preset" -svtav1-params "$params" -f obu "$name.obu" 2>&1 | grep -v '^Svt\[' || true
}

# The fields of every OBU from the first packet on (the extradata repeats the sequence header),
# as "position name bits value".
trace() {
  ffmpeg -hide_banner -loglevel trace -i "$1.obu" -c copy -bsf:v trace_headers -f null - 2>&1 |
    sed -n 's/^\[trace_headers @ [0-9a-fx]*\] //p' |
    awk '/^Packet:/ { on = 1; next }
         on && /^(OBU header|Sequence Header|Temporal Delimiter|Frame Header|Tile Group|Redundant Frame Header|Metadata|Padding)$/ { print; next }
         on && $1 ~ /^[0-9]+$/ && $(NF - 1) == "=" { print $1, $2, (NF == 5 ? $3 : "-"), $NF }' \
    > "$1.trace"
}

# Each frame ffprobe puts out, in output order: its packet's (temporal unit's) index, whether
# it is a key frame, its picture type and its size.
frames() {
  ffprobe -v fatal -show_entries packet=pos -of csv=p=0 "$1.obu" > packets.tmp
  ffprobe -v fatal -select_streams v -show_entries frame=pkt_pos,key_frame,pict_type,width,height \
    -of csv=p=0 "$1.obu" |
    awk -F, 'NR == FNR { rank[$1] = NR - 1; next } { print rank[$2], $1, $5, $3 "x" $4 }' \
      packets.tmp - > "$1.frames"
  rm packets.tmp
}

# Random access with hierarchical prediction: inter frames naming seven references, frames
# decoded but not shown and shown later with show_existing_frame, a second key frame with its
# sequence header after 12 frames.
encode access 64x64 24 8 keyint=12
# The same cut at its second key frame, as a random access starts.
key=$(ffprobe -v error -show_entries packet=pos,flags -of csv=p=0 access.obu |
  awk -F, '$2 ~ /K/ { n++ } n == 2 { print $1; exit }')
tail -c +$((key + 1)) access.obu > cut.obu
# Intra-only frames: SVT-AV1's forward key frames.
encode intra 64x64 24 8 keyint=10:irefresh-type=1
# Switch frames, sent in error resilient mode with every slot's order hint and the frame size
# taken from a reference.
encode switch 64x64 16 8 sframe-dist=4:sframe-mode=1
# 10-bit film grain, with a 4:2:0 chroma scaling of its own and luma autoregression.
encode grain 64x64 6 6 film-grain=10:film-grain-denoise=1 -pix_fmt yuv420p10le
# Superres: frames coded at a fraction of their width and upscaled.
encode superres 64x64 8 8 superres-mode=1:superres-denom=12:superres-kf-denom=10
# Segmentation from SVT-AV1's variance-based adaptive quantization.
encode segments 64x64 8 8 aq-mode=1
# Uniformly spaced tiles: 4 columns and 2 rows across 256x128.
encode tiles 256x128 3 8 tile-columns=2:tile-rows=1
# Loop restoration with the self-guided filter, on noise at a high quantizer.
encode restoration 128x128 3 2 crf=50 -vf noise=alls=20:allf=t
# Global motion on a scrolling picture.
encode motion 128x64 8 4 enable-global-motion=1 -vf scroll=h=0.02:v=0.01
# A still picture with the reduced sequence header, then timing information added by ffmpeg's
# av1_metadata filter.
encode still 64x64 1 8 avif=1
ffmpeg $quiet -i access.obu -c copy -bsf:v av1_metadata=tick_rate=24/1:num_ticks_per_picture=1 \
  -f obu timing.obu

for name in access cut intra switch grain superres segments tiles restoration motion still timing; do
  trace "$name"
  frames "$name"
done
